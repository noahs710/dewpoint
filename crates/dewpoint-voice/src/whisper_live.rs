//! Experimental local speech backend. No model dependency: the explicit app
//! owner supplies a bounded, cancellable local decoder. This module never
//! activates a device or dispatches a physical command.
use crate::{parser::parse_command, types::{VoiceCommand, VoicePrefs, VoiceReviewDecision, VoiceStartEvidence}};

/// Hard limits for one capture. Energy segmentation is not a speech-confidence
/// model; physical proposals still need an exact same-utterance wake and command.
const RATE: usize = 16_000;
const FRAME: usize = 320;
const PRE_ROLL: usize = 25; // 500 ms, includes 80 ms onset debounce
const ONSET: usize = 4; // 80 ms consecutive activity
const END_SILENCE: usize = 30; // 600 ms; reset fixed suppression boundary
const MAX_END_SILENCE: usize = 35; // 700 ms

/// Short completed phrases get a faster endpoint; very short wake-sized
/// bursts and long/complex utterances retain time for natural intra-phrase gaps.
/// Noise increases the quiet requirement, never the maximum clip bound.
fn end_silence_frames(voiced: usize, floor: f32) -> usize {
    let base = match voiced {
        0..=17 => 33, // <=340 ms: likely wake or a first word
        18..=59 => 25, // 360 ms–1.18 s: ordinary short phrase
        60..=124 => 30,
        _ => MAX_END_SILENCE,
    };
    (base + usize::from(floor > 0.01) * 3).min(MAX_END_SILENCE)
}

/// Host-side conservative earliest capture estimate; subtract all not-yet
/// consumed PCM, pre-roll, and the measured shared capture buffer. No inference
/// completion timestamp can masquerade as the first audio timestamp.
fn estimate_utterance_start(now: std::time::Instant, remaining_pcm: usize, capture_buffer_frames: usize) -> Option<std::time::Instant> {
    let samples = remaining_pcm.checked_add(PRE_ROLL * FRAME)?.checked_add(capture_buffer_frames)?;
    let seconds = samples as f64 / RATE as f64;
    now.checked_sub(std::time::Duration::from_secs_f64(seconds))
}
const MAX_FRAMES: usize = 8 * RATE / FRAME;
const MAX_PACKET: usize = RATE;

/// Interim captions are display-only and share the same resident local model
/// as completed phrases. Keep short commands on the final-only fast path, and
/// do not speculate with the slowest tier. No change to wake/intent admission.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LocalCaptionMode {
    Responsive,
    LongPhrases,
    FinalOnly,
}
impl LocalCaptionMode {
    /// Minimum captured PCM (including preroll) and additional PCM between
    /// previews. Captions never start during the quiet endpoint.
    fn schedule(self) -> Option<(usize, usize)> {
        match self {
            Self::Responsive => Some((RATE * 5 / 2, RATE * 2)),
            Self::LongPhrases => Some((RATE * 4, RATE * 3)),
            Self::FinalOnly => None,
        }
    }
}
const ENDPOINT_DRAIN: std::time::Duration = std::time::Duration::from_millis(150);

struct CaptionPreview {
    job: Option<std::thread::JoinHandle<Option<String>>>,
    cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
    next: usize,
    mode: LocalCaptionMode,
}
impl CaptionPreview {
    fn new(mode: LocalCaptionMode) -> Self {
        Self { job: None, cancel: Default::default(), next: 0, mode }
    }
    fn update(&mut self, samples:&[i16], decoder:&std::sync::Arc<Decoder>, wake:impl FnOnce()->String)->Option<String>{
        let line = self.collect_finished();
        let Some((minimum, interval)) = self.mode.schedule() else { return line; };
        if self.job.is_none() && samples.len()>=self.next.max(minimum){
            self.next=samples.len()+interval;
            let pcm=samples.to_vec();
            let stop=self.cancel.clone();
            let decode=decoder.clone();
            let hint=wake();
            self.job=std::thread::Builder::new().name("caption-preview".into()).spawn(move||{
                decode(&pcm,RATE as u32,&hint,&||stop.load(std::sync::atomic::Ordering::Acquire)).ok().map(|result|result.text)
            }).ok();
        }
        line
    }
    fn collect_finished(&mut self) -> Option<String> {
        if self.job.as_ref().is_some_and(|job| job.is_finished()) {
            self.job.take()?.join().ok().flatten()
        } else { None }
    }
    /// Capture has already paused. A caption finishing within this short,
    /// cancellable grace consumes its framed reply normally, keeping the
    /// resident model warm for final inference. The text is discarded here.
    /// Do not wait on discontinuities, owner invalidation or arbitrary work.
    fn drain_before_final(&mut self, grace: std::time::Duration, current: impl Fn() -> bool) {
        let start = std::time::Instant::now();
        while self.job.as_ref().is_some_and(|job| !job.is_finished()) && current() {
            let remaining = grace.saturating_sub(start.elapsed());
            if remaining.is_zero() { break; }
            std::thread::sleep(remaining.min(std::time::Duration::from_millis(5)));
        }
        let _ = self.collect_finished();
    }
}
impl Drop for CaptionPreview {
    fn drop(&mut self){
        self.cancel.store(true,std::sync::atomic::Ordering::Release);
        if let Some(job)=self.job.take(){let _=job.join();}
    }
}
pub(crate) type Decoder = dyn Fn(&[i16], u32, &str, &dyn Fn() -> bool) -> Result<crate::types::LocalTranscript, String> + Send + Sync;

#[derive(Debug, PartialEq)]
pub(crate) enum LocalIntent {
    Ui(VoiceCommand),
    PhysicalReview(VoiceCommand),
    ReviewDecision(VoiceReviewDecision),
    WakeOnly,
    NoWake,
    Unsupported,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DirectPunctuation { None, Comma, Period, Exclamation }

struct DirectToken { word: String, punctuation: DirectPunctuation }

fn direct_tokens(text: &str) -> Option<Vec<DirectToken>> {
    let mut tokens = Vec::new();
    for raw in text.split_whitespace() {
        // Allocation-free strictness: no digits, quotes, brackets, hyphens,
        // ellipses, question marks, annotations or non-ASCII dashes can be
        // stripped into a heater command.
        if raw.is_empty() || !raw.is_ascii() { return None; }
        let (word, punctuation) = match raw.as_bytes().last()? {
            b',' => (&raw[..raw.len()-1], DirectPunctuation::Comma),
            b'.' => (&raw[..raw.len()-1], DirectPunctuation::Period),
            b'!' => (&raw[..raw.len()-1], DirectPunctuation::Exclamation),
            _ => (raw, DirectPunctuation::None),
        };
        if word.is_empty() || !word.bytes().all(|b| b.is_ascii_alphabetic()) { return None; }
        tokens.push(DirectToken { word: word.to_ascii_lowercase(), punctuation });
    }
    Some(tokens)
}

/// Exact, bounded direct-start grammar shared by voice evidence and service
/// admission. This is deliberately stricter than the flexible command parser:
/// only one complete ordinary request qualifies. Hesitations, interrogatives,
/// negations, quoted/annotated text, numbers, durations, repeated starts and
/// arbitrary extra words remain review-only proposals.
fn direct_tail_ok(tokens: &[DirectToken], core_start: usize, core_end: usize, allow_verb_comma: bool) -> bool {
    if core_end <= core_start || core_end > tokens.len() { return false; }
    if !tokens[core_start..core_end - 1].iter().enumerate().all(|(i, token)| {
        token.punctuation == DirectPunctuation::None || (i == 0 && allow_verb_comma && token.punctuation == DirectPunctuation::Comma)
    }) {
        return false;
    }
    let last_core = &tokens[core_end - 1];
    let mut i = core_end;
    if i == tokens.len() {
        return matches!(last_core.punctuation, DirectPunctuation::None | DirectPunctuation::Period | DirectPunctuation::Exclamation);
    }
    if !matches!(last_core.punctuation, DirectPunctuation::None | DirectPunctuation::Comma) { return false; }
    if tokens[i].word == "now" {
        if i + 1 == tokens.len() {
            return matches!(tokens[i].punctuation, DirectPunctuation::None | DirectPunctuation::Period | DirectPunctuation::Exclamation);
        }
        if !matches!(tokens[i].punctuation, DirectPunctuation::None | DirectPunctuation::Comma) { return false; }
        i += 1;
    }
    match &tokens[i..] {
        [courtesy] if matches!(courtesy.word.as_str(), "please" | "thanks")
            && matches!(courtesy.punctuation, DirectPunctuation::None | DirectPunctuation::Period | DirectPunctuation::Exclamation) => true,
        [thank, you] if thank.word == "thank" && thank.punctuation == DirectPunctuation::None && you.word == "you"
            && matches!(you.punctuation, DirectPunctuation::None | DirectPunctuation::Period | DirectPunctuation::Exclamation) => true,
        _ => false,
    }
}

pub fn exact_direct_start_phrase(text: &str, wake_word: &str) -> bool {
    const LEADING_ADDRESS: &[&str] = &["hey", "hi", "ok", "okay", "yo", "please"];
    let Some(tokens) = direct_tokens(text) else { return false; };
    let wake = wake_word.split_whitespace().map(str::to_ascii_lowercase).collect::<Vec<_>>();
    let wake_required = !wake_word.trim().is_empty();
    if wake_required && (wake.is_empty() || wake.iter().any(|word| word.is_empty() || !word.bytes().all(|b| b.is_ascii_alphabetic()))) {
        return false;
    }
    let mut i = 0;
    let mut leading = Vec::new();
    while i < tokens.len() && leading.len() < 2 && LEADING_ADDRESS.contains(&tokens[i].word.as_str()) {
        if matches!(tokens[i].punctuation, DirectPunctuation::Period | DirectPunctuation::Exclamation)
            || leading.contains(&tokens[i].word.as_str()) {
            return false;
        }
        leading.push(tokens[i].word.as_str());
        i += 1;
    }
    if wake_required {
        if i.checked_add(wake.len()).is_none_or(|end| end > tokens.len()) { return false; }
        for (offset, expected) in wake.iter().enumerate() {
            let token = &tokens[i + offset];
            if token.word != *expected { return false; }
            let last_wake = offset + 1 == wake.len();
            if !last_wake && token.punctuation != DirectPunctuation::None { return false; }
            if last_wake && !matches!(token.punctuation, DirectPunctuation::None | DirectPunctuation::Comma | DirectPunctuation::Period) {
                return false;
            }
        }
        i += wake.len();
    }
    if i >= tokens.len() { return false; }
    // One courtesy token plus one harmless hesitation after the exact wake.
    // Do not tolerate trailing or embedded hesitation, which may indicate a
    // correction or incomplete request. Never relax unaddressed Direct grammar.
    let (mut courtesy, mut hesitation, mut greeting) = (false, false, false);
    while i < tokens.len() {
        let seen = match tokens[i].word.as_str() {
            "please" | "kindly" => &mut courtesy,
            "um" | "uh" if wake_required => &mut hesitation,
            "hey" | "hi" | "yo" if wake_required => &mut greeting,
            _ => break,
        };
        if *seen || !matches!(tokens[i].punctuation, DirectPunctuation::None | DirectPunctuation::Comma) { return false; }
        *seen = true;
        i += 1;
    }
    // A conventional imperative lead-in after the exact wake, not arbitrary
    // conversational context. Keep punctuation and the rest of the grammar strict.
    if wake_required && tokens.get(i..i+3).is_some_and(|prefix| {
        prefix.iter().zip(["go", "ahead", "and"]).all(|(t, w)| t.word == w && t.punctuation == DirectPunctuation::None)
    }) { i += 3; }
    let body_start = i;
    if body_start >= tokens.len() { return false; }
    // Existing ordinary session request: start/begin [a|the|my] [new|fresh] dab[ session]|sesh|session.
    // Whisper may add a single comma after the imperative verb ("Puffco,
    // Start, dab"). Admit only this location with the exact same-utterance
    // address and a complete existing object grammar. Never strip periods,
    // other punctuation, corrections or arbitrary words.
    let verb_comma = wake_required && tokens[body_start].punctuation == DirectPunctuation::Comma;
    let mut core_end = None;
    if matches!(tokens[body_start].word.as_str(), "start" | "begin")
        && (tokens[body_start].punctuation == DirectPunctuation::None || verb_comma)
    {
        let mut j = body_start + 1;
        let mut prefix_ok = true;
        if j < tokens.len() && matches!(tokens[j].word.as_str(), "a" | "the" | "my") {
            if tokens[j].punctuation == DirectPunctuation::None { j += 1; }
            else { prefix_ok = false; }
        }
        if prefix_ok && j < tokens.len() && matches!(tokens[j].word.as_str(), "new" | "fresh") {
            if tokens[j].punctuation == DirectPunctuation::None { j += 1; }
            else { prefix_ok = false; }
        }
        if prefix_ok && j < tokens.len() {
            let object_end = match tokens[j].word.as_str() {
                "dab" => {
                    let mut end = j + 1;
                    if end < tokens.len() && tokens[end].word == "session" { end += 1; }
                    Some(end)
                }
                "sesh" | "session" => Some(j + 1),
                _ => None,
            };
            if let Some(end) = object_end {
                core_end = Some(end);
            }
        }
    }
    if core_end.is_some_and(|end| direct_tail_ok(&tokens, body_start, end, verb_comma)) { return true; }
    // New device-object and idiomatic forms are address-only. An explicit
    // start + object + up remains a literal if wake was intentionally disabled.
    if addressed_compound_start(&tokens, body_start, hesitation, wake_required)
        .is_some_and(|end| direct_tail_ok(&tokens, body_start, end, false)) { return true; }
    // Explicitly bounded heating synonyms, not open-ended natural language.
    const SHORT_START: &[&[&str]] = &[
        &["start"], &["start", "heating"], &["heat", "up"], &["heat", "it", "up"], &["start", "it", "up"],
    ];
    // Explicit heating variants require the selected address; some are
    // deliberately recognized only here, not by the broad legacy parser.
    const ADDRESSED_HEATING: &[&[&str]] = &[
        &["begin", "heating"], &["begin", "heat"], &["heat", "up", "a", "dab"],
        &["heat", "up", "the", "chamber"], &["heat", "the", "chamber"],
        &["heat", "up", "my", "chamber"], &["heat", "my", "chamber"],
        &["heat", "up", "chamber"], &["start", "the", "chamber", "heating"],
        &["get", "the", "session", "going"], &["get", "this", "session", "going"],
        &["warm", "up", "the", "chamber"], &["warm", "the", "chamber"],
        &["preheat", "the", "chamber"], &["start", "warming", "up"],
        &["fire", "it", "up"], &["fire", "up", "the", "rig"],
        &["heat", "up", "the", "rig"], &["heat", "the", "rig"],
        &["boot", "up", "the", "device"],
    ];
    SHORT_START.iter().chain(ADDRESSED_HEATING.iter().filter(|_| wake_required)).any(|pattern| {
        let end = body_start + pattern.len();
        let allow_comma = verb_comma && matches!(*pattern, ["start" | "begin", "heating" | "heat"]);
        (!hesitation || matches!(*pattern, ["start" | "begin", "heating" | "heat"] | ["heat", "up", "a", "dab"]
            | ["heat", "up", "the" | "my", "chamber"] | ["heat", "the" | "my", "chamber"]))
            && end <= tokens.len()
            && pattern.iter().enumerate().all(|(offset, word)| tokens[body_start + offset].word == *word)
            && direct_tail_ok(&tokens, body_start, end, allow_comma)
    })
}

/// A finite object/particle grammar: not token extraction from arbitrary
/// sentences. All tokens (including punctuation) must match the surrounding
/// raw, explicitly addressed Direct grammar.
fn addressed_compound_start(tokens: &[DirectToken], start: usize, hesitation: bool, addressed: bool) -> Option<usize> {
    let word = |index: usize| tokens.get(index).map(|token| token.word.as_str());
    let first = word(start)?;
    let mut i = start + 1;
    if addressed && matches!(first, "dab" | "sesh") && !hesitation && word(i) == Some("time") {
        return Some(i + 1);
    }
    if first == "start" {
        let particle_before = word(i) == Some("up");
        if particle_before { i += 1; }
        if matches!(word(i), Some("a" | "the" | "my")) { i += 1; }
        if matches!(word(i), Some("new" | "fresh")) { i += 1; }
        match word(i)? {
            "dab" => {
                i += 1;
                if word(i) == Some("session") { i += 1; }
            }
            "session" | "sesh" => i += 1,
            _ => return None,
        }
        if particle_before {
            return Some(i);
        }
        return (word(i) == Some("up")).then_some(i + 1);
    }
    if first != "heat" || !addressed { return None; }
    let particle_before = word(i) == Some("up");
    if particle_before { i += 1; }
    if matches!(word(i), Some("a" | "the" | "my" | "this" | "that")) { i += 1; }
    if !matches!(word(i), Some("chamber" | "rig" | "dab")) { return None; }
    i += 1;
    if !particle_before && word(i) == Some("up") { i += 1; }
    Some(i)
}

/// Deliberately separate from the flexible command parser. Only the exact
/// active wake and a complete bounded ordinary start request can qualify for
/// direct start. Repaired words, extra/embedded/trailing hesitations, repeated starts and
/// numeric/time requests are always manual-review proposals.
pub(crate) fn start_evidence(text: &str, prefs: &VoicePrefs, command: &VoiceCommand) -> VoiceStartEvidence {
    if *command != VoiceCommand::StartSession { return VoiceStartEvidence::ReviewOnly; }
    let direct = if prefs.wake_enabled {
        exact_direct_start_phrase(text, &prefs.wake_word)
    } else {
        // Optional wake: accept the exact start phrase with or without the saved wake.
        exact_direct_start_phrase(text, "") || exact_direct_start_phrase(text, &prefs.wake_word)
    };
    if direct { VoiceStartEvidence::ExactLiteral } else { VoiceStartEvidence::ReviewOnly }
}

/// A short, exact stop imperative only. This never parses other commands,
/// negation, a different wake, or background references such as music.
pub(crate) fn is_stop_followup(text: &str) -> bool {
    direct_tokens(text).is_some_and(|tokens| exact_stop_body(&tokens))
}

fn exact_stop_body(tokens: &[DirectToken]) -> bool {
    let mut start = 0;
    // Accept the exact correction prefix "no, wait" only before a complete
    // Stop imperative. Bare "no stop" and negated/quoted stop remain rejected.
    if tokens.first().is_some_and(|t| t.word == "no" && matches!(t.punctuation, DirectPunctuation::None | DirectPunctuation::Comma))
        && tokens.get(1).is_some_and(|t| t.word == "wait") {
        start = 1;
    }
    if tokens.get(start).is_some_and(|t| t.word == "wait" && matches!(t.punctuation, DirectPunctuation::None | DirectPunctuation::Comma)) {
        start += 1;
    }
    let Some(body) = tokens.get(start..) else { return false; };
    let Some(last) = body.last() else { return false; };
    if !matches!(last.punctuation, DirectPunctuation::None | DirectPunctuation::Period | DirectPunctuation::Exclamation)
        || body[..body.len()-1].iter().any(|t| t.punctuation != DirectPunctuation::None) { return false; }
    let word = |i: usize| body.get(i).map(|t|t.word.as_str());
    let Some(verb) = word(0) else { return false; };
    if body.len() == 1 { return matches!(verb, "stop" | "cancel"); }
    if verb == "stop" && body.len() == 2 && word(1) == Some("heating") { return true; }
    if !matches!(verb, "stop" | "end" | "cancel") { return false; }
    let mut i = 1;
    if matches!(word(i), Some("the" | "my" | "this")) { i += 1; }
    i + 1 == body.len() && matches!(word(i), Some("dab" | "session" | "sesh"))
}

/// Explicit Stop-only rescue for an already active device session. Unlike a
/// general wake bypass, this cannot select a different command. A recognizer
/// may propose it without an exact wake; the owning host must independently
/// verify the same active session and connection across capture and dispatch.
/// Do not accept arbitrary leading dialogue, quoted speech or other objects.
pub(crate) fn active_session_stop_phrase(text: &str, prefs: &VoicePrefs) -> bool {
    let Some(tokens) = direct_tokens(text) else { return false; };
    let mut start = 0;
    let word = |i:usize| tokens.get(i).map(|t|t.word.as_str());
    // Broad enough for natural corrections, urgency, and common hesitations,
    // but not an unrestricted suffix match in conversational background speech.
    while start < 5 && tokens.get(start).is_some_and(|t| {
        matches!(t.punctuation, DirectPunctuation::None | DirectPunctuation::Comma)
            && matches!(t.word.as_str(), "hey" | "hi" | "ok" | "okay" | "yo" | "please" | "um" | "uh" | "wait" | "actually" | "just" | "now" | "and" | "fuck" | "fucking" | "damn")
    }) { start += 1; }
    if word(start) == Some("no") && tokens.get(start).is_some_and(|t| matches!(t.punctuation, DirectPunctuation::None | DirectPunctuation::Comma))
        && word(start + 1) == Some("wait") && tokens.get(start + 1).is_some_and(|t| matches!(t.punctuation, DirectPunctuation::None | DirectPunctuation::Comma)) { start += 2; }
    // Known common decoder variants are Stop-only, never wake aliases. Do not
    // accept an explicitly addressed different device family. Split wake
    // variants are recognized without treating unrelated words as the address.
    let wake = prefs.wake_word.trim().to_ascii_lowercase();
    let saved = wake.split_whitespace().collect::<Vec<_>>();
    let exact = !saved.is_empty() && saved.iter().enumerate().all(|(i,w)| word(start+i)==Some(*w));
    let misheard = if exact { saved.len() } else { match wake.as_str() {
        "puffco" => match (word(start), word(start+1)) {
            (Some("puff" | "pufff" | "pup" | "fuck" | "puf"), Some("co" | "go" | "code" | "coat" | "ko")) => 2,
            (Some("puffcoo" | "puffgo" | "pufco" | "puffcode" | "popco" | "puffko" | "pufko" | "puffcoat" | "pupco"), _) => 1,
            _ => 0,
        },
        "jarvis" => usize::from(matches!(word(start), Some("drivers" | "driver" | "jervis" | "jarvish" | "jarvis"))),
        "carta" => match (word(start), word(start+1)) {
            (Some("car"), Some("ta")) => 2,
            (Some("cartah" | "carter" | "cart"), _) => 1,
            _ => 0,
        },
        _ => 0,
    }};
    if misheard != 0 {
        if !tokens[start..start+misheard].iter().enumerate().all(|(i,t)| t.punctuation == DirectPunctuation::None
            || (i + 1 == misheard && matches!(t.punctuation, DirectPunctuation::Comma | DirectPunctuation::Period))) {return false;}
        start += misheard;
    }
    while start < 7 && tokens.get(start).is_some_and(|t| matches!(t.punctuation, DirectPunctuation::None | DirectPunctuation::Comma)
        && matches!(t.word.as_str(), "wait" | "please" | "uh" | "um" | "just" | "actually" | "fucking")) {start += 1;}
    let Some(body) = tokens.get(start..) else {return false;};
    if body.is_empty() {return false;}
    let verb = body[0].word.as_str();
    if !matches!(verb,"stop" | "cancel" | "end") {return false;}
    let mut end = 1;
    if body.get(end).is_some_and(|t| matches!(t.word.as_str(),"the" | "this" | "that" | "my")) {end += 1;}
    if body.get(end).is_some_and(|t| matches!(t.word.as_str(),"session" | "sesh" | "dab" | "heating" | "heat" | "chamber" | "rig" | "it")) {end += 1;}
    else if end != 1 || verb != "stop" {return false;}
    // A bounded complete request, including an optional polite/urgent tail.
    direct_tail_ok(body,0,end,false)
}

/// Addressed fallback for new exact Stop aliases absent from the general
/// parser. Do not strip punctuation/quotes or change family/wake policy.
fn exact_addressed_stop_phrase(text: &str, wake_word: &str) -> bool {
    let Some(tokens) = direct_tokens(text) else { return false; };
    let wake = wake_word.split_whitespace().collect::<Vec<_>>();
    if wake.is_empty() { return false; }
    let mut pos = 0;
    let mut leading = Vec::new();
    while pos < 2 && tokens.get(pos).is_some_and(|t| matches!(t.word.as_str(), "hey" | "hi" | "ok" | "okay" | "yo" | "please")) {
        let t=&tokens[pos];
        if leading.contains(&t.word.as_str()) || !matches!(t.punctuation, DirectPunctuation::None | DirectPunctuation::Comma) { return false; }
        leading.push(t.word.as_str());
        pos += 1;
    }
    let Some(address) = tokens.get(pos..pos + wake.len()) else { return false; };
    if !address.iter().zip(&wake).enumerate().all(|(i,(t,w))| t.word.eq_ignore_ascii_case(w) &&
        (t.punctuation == DirectPunctuation::None || (i + 1 == wake.len() && matches!(t.punctuation, DirectPunctuation::Comma | DirectPunctuation::Period)))) { return false; }
    exact_stop_body(&tokens[pos + wake.len()..])
}

/// If one utterance contains an exact addressed normal Start immediately
/// followed by a literal Stop, prioritize Stop and never propose Start. A
/// written pause/ellipsis is allowed only at that boundary.
fn addressed_start_then_stop(text: &str, prefs: &VoicePrefs) -> bool {
    let words = text.split_whitespace().collect::<Vec<_>>();
    for suffix_len in (1..=5).rev() {
        if words.len() <= suffix_len || !is_stop_followup(&words[words.len()-suffix_len..].join(" ")) { continue; }
        let mut start = words[..words.len()-suffix_len].to_vec();
        if let Some(last) = start.last_mut() { *last = last.trim_end_matches(|c| c == '.' || c == ','); }
        if start_evidence(&start.join(" "), prefs, &VoiceCommand::StartSession) == VoiceStartEvidence::ExactLiteral {
            return true;
        }
    }
    false
}

fn navigation_wake_len(words: &[String], wake: &str) -> Option<usize> {
    let first = words.first()?.as_str();
    let second = words.get(1).map(String::as_str);
    match (wake, first, second) {
        ("puffco", "puff", Some("co" | "go" | "ko")) | ("carta", "car", Some("ta")) => Some(2),
        ("puffco", "puff-co" | "puffcoo" | "puffgo" | "puffko" | "pufco", _)
        | ("carta", "car-ta" | "cartah", _) => Some(1),
        _ => None,
    }
}

fn local_body_intent(mut body: &[String], prefs: &VoicePrefs, allow_review_decision: bool, raw: &str) -> LocalIntent {
    // A second review decision is a tighter grammar than a proposal. It must
    // contain only two exact command words, never the general alias/filler path.
    if allow_review_decision && body.len() == 2 && body[1] == "start" {
        match body[0].as_str() {
            "confirm" => return LocalIntent::ReviewDecision(VoiceReviewDecision::ConfirmStart),
            "cancel" => return LocalIntent::ReviewDecision(VoiceReviewDecision::CancelStart),
            _ => {}
        }
    }
    // The raw local ASR sometimes transcribes dab as dev. Correct only this
    // exact start phrase, only to a manual start proposal. Never add dev to
    // the shared parser, an executable command, or confirmation.
    if body.len() == 2 && body[0] == "start" && body[1] == "dev" {
        return LocalIntent::PhysicalReview(VoiceCommand::StartSession);
    }
    const ADDRESS: &[&str] = &["hey", "hi", "ok", "okay", "yo", "um", "uh", "please"];
    // Only remove utterance-edge fillers. Never truncate arbitrary background
    // chatter or try to extract a command from a larger sentence.
    while body.first().is_some_and(|s| ADDRESS.contains(&s.as_str())) { body = &body[1..]; }
    while body.last().is_some_and(|s| matches!(s.as_str(), "please" | "kindly" | "thanks" | "um" | "uh")) { body = &body[..body.len()-1]; }
    if body.len() >= 2 && body[body.len()-2] == "thank" && body[body.len()-1] == "you" { body = &body[..body.len()-2]; }
    if body.is_empty() { return LocalIntent::Unsupported; }
    if body[0] != "stop" && body[1..].iter().any(|word| word == "then") {
        return LocalIntent::Unsupported;
    }
    let phrase = body.join(" ");
    let hands_free = crate::HandsFree::parse(&phrase);
    // Recovery words keep their exact meaning even if an old custom alias
    // used the same phrase. Other old safe aliases retain their precedence.
    if matches!(hands_free, Some(crate::HandsFree::Pause | crate::HandsFree::Resume | crate::HandsFree::Cancel)) {
        return LocalIntent::Ui(VoiceCommand::HandsFree(hands_free.expect("matched Some")));
    }
    // Reject an explicit second family and negation/conflicting alternatives,
    // even if a legacy command matcher otherwise happens to accept the words.
    if body.iter().any(|s| matches!(s.as_str(), "puffco" | "puffcoo" | "carta" | "cartah" | "not" | "never" | "don't" | "dont" | "no" | "or" | "instead" | "unless")) {
        return LocalIntent::Unsupported;
    }
    if let Some(target)=prefs.aliases.get(&phrase).filter(|t|VoicePrefs::valid_alias(&phrase,t)){
        if let Some(i)=["slot one","slot two","slot three","slot four"].iter().position(|s|s==target){
            return LocalIntent::Ui(VoiceCommand::ReadStatus(crate::VoiceStatusQuery::SavedSlot(i as u8)))
        }
        if let Some(cmd @ (VoiceCommand::ReadStatus(_)|VoiceCommand::OpenTab(_)|VoiceCommand::OpenHud))=crate::parse_command(target){return LocalIntent::Ui(cmd)}
        return LocalIntent::Unsupported;
    }
    if let Some(command) = crate::conversation::request(&phrase).filter(|_| !contains_quotation(raw)) {
        return LocalIntent::Ui(command);
    }
    if let Some(action) = hands_free {
        return LocalIntent::Ui(VoiceCommand::HandsFree(action));
    }
    let mut command_words = body.iter().map(|s| if s == "sesh" { "session" } else { s.as_str() }).collect::<Vec<_>>();
    // Natural spoken profile selection, without broadening unrelated "switch"
    // commands or interpreting a mention of cannabis as a device operation.
    if matches!(command_words.as_slice(), ["switch", "to", "profile" | "slot" | "preset", _]) {
        command_words[0] = "select";
    }
    let command_text = command_words.join(" ");
    // The legacy parser strips leading normalized brand aliases; do not let
    // a split second wake survive our address/filler trimming.
    if crate::parser::starts_with_builtin_wake(&command_text) { return LocalIntent::Unsupported; }
    match parse_command(&command_text) {
        Some(command) => match command {
            VoiceCommand::OpenTab(_) | VoiceCommand::OpenHud | VoiceCommand::CloseHud
            | VoiceCommand::MoveHud(_) | VoiceCommand::NudgeHud { .. }
            | VoiceCommand::ResetHudPosition | VoiceCommand::ShowScores | VoiceCommand::Mute | VoiceCommand::ReadStatus(_)
            | VoiceCommand::SetTheme(_) | VoiceCommand::NextTheme | VoiceCommand::PreviousTheme
            | VoiceCommand::SetPreference { .. } | VoiceCommand::SetTextSize(_) | VoiceCommand::SetReplyLength(_)
            | VoiceCommand::OpenDevicePicker | VoiceCommand::ShowShortcuts | VoiceCommand::OpenCommandPalette
            | VoiceCommand::CloseDialog | VoiceCommand::ShowDailyChallenge | VoiceCommand::OpenLastSession
            | VoiceCommand::FilterHistory(_)
                => LocalIntent::Ui(command),
            // Every other command (including timed heating, Stop, profile/LED
            // writes and persistent changes) is only a separate review proposal.
            VoiceCommand::Unmute => LocalIntent::Unsupported,
            _ => LocalIntent::PhysicalReview(command),
        },
        None => LocalIntent::Unsupported,
    }
}

pub(crate) fn contains_quotation(text: &str) -> bool {
    // Double quotes always mark quoted text. A single apostrophe inside a word
    // (what's) is ordinary speech; an outer/standalone apostrophe is a quote.
    let mut chars = text.chars().peekable();
    let mut prev = None::<char>;
    while let Some(c) = chars.next() {
        if matches!(c, '"' | '\u{201c}' | '\u{201d}' | '\u{00ab}' | '\u{00bb}')
            || (matches!(c, '\'' | '\u{2018}' | '\u{2019}')
                && !(prev.is_some_and(char::is_alphanumeric) && chars.peek().is_some_and(|next| next.is_alphanumeric()))) {
            return true;
        }
        prev=Some(c);
    }
    false
}

fn setting_raw_ambiguous(text: &str, request: crate::local_settings::SettingRequest, polite_request: bool) -> bool {
    if contains_quotation(text) { return true; }
    if !text.contains('?') || matches!(request, crate::local_settings::SettingRequest::Read(_)) { return false; }
    // A complete explicit polite request may end with a question mark.
    // A bare punctuation-stripped imperative is not enough to infer this.
    !(polite_request && text.trim_end().ends_with('?') && text.chars().filter(|&c| c == '?').count() == 1)
}

/// Preserve explicit numeric signs before the shared parser sees a command.
fn local_words(text: &str) -> Option<Vec<String>> {
    let outer = |c: char| !c.is_alphanumeric() && c != '%';
    let minus = |c: char| matches!(c, '-' | '\u{2212}' | '\u{2013}' | '\u{2014}');
    let mut words = Vec::new();
    let mut parts = text.split_whitespace().peekable();
    while let Some(raw) = parts.next() {
        let leading = &raw[..raw.len() - raw.trim_start_matches(outer).len()];
        let word = raw.trim_matches(outer);
        let signs = leading.chars().filter(|&c| minus(c)).count();
        let begins_number = |word: &str| word.chars().next().is_some_and(|c| c.is_ascii_digit());
        if begins_number(word) && signs > 0 {
            // A single sign adjacent to the number is well-defined. Reject
            // malformed signs (e.g. --5 or -.5) rather than dropping them.
            if signs != 1 || !leading.ends_with(minus) || leading.contains('+') { return None; }
            words.push(format!("-{}", word.to_ascii_lowercase()));
        } else if word.is_empty() && signs > 0
            && parts.peek().is_some_and(|next| begins_number(next.trim_matches(outer))) {
            // Some decoders put a space between the minus and the value.
            if signs != 1 || !leading.ends_with(minus) || leading.contains('+') { return None; }
            words.push("minus".into());
        } else if !word.is_empty() {
            // Retain an explicitly decoded percentage (50% is not raw LED
            // level 50), as before; only sentence-edge punctuation is removed.
            words.push(word.to_ascii_lowercase());
        }
    }
    Some(words)
}

pub(crate) fn local_intent(text: &str, prefs: &VoicePrefs) -> LocalIntent {
    let quotation = contains_quotation(text);
    if !quotation && addressed_start_then_stop(text, prefs) { return LocalIntent::PhysicalReview(VoiceCommand::StopSession); }
    let wake = prefs.wake_word.split_whitespace().map(str::to_ascii_lowercase).collect::<Vec<_>>();
    let Some(words) = local_words(text) else { return LocalIntent::Unsupported; };
    const ADDRESS: &[&str] = &["hey", "hi", "ok", "okay", "yo", "um", "uh", "please"];
    let mut pos = 0;
    while pos < 3 && words.get(pos).is_some_and(|s| ADDRESS.contains(&s.as_str())) { pos += 1; }
    let rest = &words[pos..];
    let body = if !wake.is_empty() && rest.starts_with(&wake) {
        &rest[wake.len()..]
    } else if let Some(n) = navigation_wake_len(rest, &prefs.wake_word) {
        if quotation { return LocalIntent::NoWake; }
        return match local_body_intent(&rest[n..], prefs, false, text) {
            LocalIntent::Ui(command) if crate::conversation::navigation_or_query(&command) => LocalIntent::Ui(command),
            _ => LocalIntent::NoWake,
        };
    } else if prefs.wake_enabled {
        return LocalIntent::NoWake;
    } else {
        rest
    };
    // Do not strip quotes and then fall through into a legacy command,
    // device proposal or exact reviewed-start decision. Contractions remain
    // ordinary speech (contains_quotation distinguishes their apostrophes).
    if quotation { return LocalIntent::Unsupported; }
    if body.is_empty() { return if prefs.wake_enabled { LocalIntent::WakeOnly } else { LocalIntent::Unsupported }; }
    let intent = local_body_intent(body, prefs, pos == 0, text);
    if matches!(intent, LocalIntent::PhysicalReview(VoiceCommand::SetTemp(value) | VoiceCommand::SetTime(value)) if value.is_sign_negative()) {
        return LocalIntent::Unsupported;
    }
    if matches!(intent, LocalIntent::PhysicalReview(VoiceCommand::StopSession)) && direct_tokens(text).is_none() {
        return LocalIntent::Unsupported;
    }
    // The normalized setting parser otherwise loses quotation/question marks.
    // Do not apply a setting change when the user quoted it or asked about it.
    if let LocalIntent::Ui(VoiceCommand::HandsFree(crate::HandsFree::Setting(request))) = &intent {
        let spoken = body.iter().skip_while(|s| ADDRESS.contains(&s.as_str())).map(String::as_str).take(2).collect::<Vec<_>>();
        let polite = matches!(spoken.as_slice(), ["could" | "can" | "would", "you"]);
        if setting_raw_ambiguous(text, *request, polite) { return LocalIntent::Unsupported; }
    }
    // Explicit addressed aliases can be missing from the legacy broad parser.
    // Promote explicit raw literal starts, including the deliberately requested
    // addressed idiom "dab time" which the old parser treated as a time query.
    // Questions and all other parsed intents retain their prior meaning.
    if matches!(intent, LocalIntent::Unsupported | LocalIntent::Ui(VoiceCommand::ReadStatus(crate::VoiceStatusQuery::Session)))
        && ((!wake.is_empty() && exact_direct_start_phrase(text, &prefs.wake_word))
            || (!prefs.wake_enabled && exact_direct_start_phrase(text, "")))
    {
        LocalIntent::PhysicalReview(VoiceCommand::StartSession)
    } else if matches!(intent, LocalIntent::Unsupported) && exact_addressed_stop_phrase(text, &prefs.wake_word) {
        LocalIntent::PhysicalReview(VoiceCommand::StopSession)
    } else { intent }
}

/// A wake-only result permits exactly one subsequent UI command. No explicit
/// (including split or wrong-family) built-in wake may be stripped as a plain
/// command. Review proposals and persistence/device actions always require
/// the exact same-utterance wake, even while an earlier one is armed.
pub fn practice(text:&str,wake:&str)->String{
    let prefs=VoicePrefs{wake_word:wake.into(),..Default::default()};
    match local_intent(text,&prefs){
        LocalIntent::Ui(command)|LocalIntent::PhysicalReview(command)=>{
            if command==VoiceCommand::StartSession && !exact_direct_start_phrase(text,wake){
                return format!("Start unclear. Try: {wake}, start a dab.");
            }
            format!("Recognized {command:?}. Nothing executed.")
        },
        LocalIntent::NoWake=>format!("Missing wake phrase. Say {wake} first."),
        LocalIntent::WakeOnly=>"Wake recognized. Add a command.".into(),
        LocalIntent::ReviewDecision(_)=>"Review response recognized. Nothing executed.".into(),
        _=>format!("Unrecognized. Try: {wake}, battery."),
    }
}
pub(crate) fn local_followup_intent(text: &str, prefs: &VoicePrefs) -> LocalIntent {
    if !prefs.wake_enabled { return local_intent(text, prefs); }
    if crate::parser::starts_with_builtin_wake(text) { return LocalIntent::Unsupported; }
    match local_intent(&format!("{} {text}", prefs.wake_word), prefs) {
        LocalIntent::Ui(VoiceCommand::HandsFree(crate::HandsFree::Setting(
            crate::local_settings::SettingRequest::Set { .. } | crate::local_settings::SettingRequest::Adjust { .. },
        ))) => LocalIntent::Unsupported,
        LocalIntent::Ui(VoiceCommand::SetPreference { .. } | VoiceCommand::SetTextSize(_) | VoiceCommand::SetReplyLength(_)
            | VoiceCommand::SetTheme(_) | VoiceCommand::NextTheme | VoiceCommand::PreviousTheme) => LocalIntent::Unsupported,
        LocalIntent::Ui(command) => LocalIntent::Ui(command),
        _ => LocalIntent::Unsupported,
    }
}

/// RMS of AC energy avoids treating a constant non-zero electrical offset as
/// speech. No samples are altered before the decoder.
fn frame_energy(frame: &[i16]) -> f32 {
    if frame.is_empty() { return 0.0; }
    let count = frame.len() as f64;
    let (sum, squares) = frame.iter().fold((0.0, 0.0), |(sum, squares), &sample| {
        let sample = f64::from(sample);
        (sum + sample, squares + sample * sample)
    });
    ((squares / count - (sum / count).powi(2)).max(0.0).sqrt() / 32768.0) as f32
}
/// Display-only logarithmic level; never change VAD input or decoder PCM.
fn display_level(previous: f32, energy: f32) -> f32 {
    let mapped = ((energy * 32768.0 - 1.0).max(1.0).log10() / 4.52).clamp(0.0, 1.0);
    let level = (previous * 0.92).max(mapped);
    if level < 0.005 { 0.0 } else { level }
}

#[derive(Debug)]
enum Segment {
    Utterance(Vec<i16>),
    /// Never decode a clipped utterance. Wait for a quiet boundary before
    /// accepting another one (including continuous music/noise).
    TooLong,
}
// After discarding an overlong segment, accept an alternative quiet boundary
// only when low/moderate background noise remains stationary for 1.2 seconds.
// Never decode or retain audio from the abandoned segment during calibration.
const FLOOR_CALIBRATION_FRAMES: usize = 60;
#[derive(Default)]
struct StationaryFloor { count: usize, min: f32, max: f32, sum: f32 }
impl StationaryFloor {
    fn feed(&mut self, energy: f32) -> Option<f32> {
        if !(0.003..=0.035).contains(&energy) {
            *self = Self::default();
            return None;
        }
        let min = if self.count == 0 { energy } else { self.min.min(energy) };
        let max = self.max.max(energy);
        if max > min * 1.25 {
            *self = Self { count: 1, min: energy, max: energy, sum: energy };
            return None;
        }
        self.count += 1;
        self.min = min;
        self.max = max;
        self.sum += energy;
        (self.count >= FLOOR_CALIBRATION_FRAMES).then(|| self.sum / self.count as f32)
    }
}

struct Segmenter {
    lead: std::collections::VecDeque<[i16; FRAME]>,
    speech: Vec<i16>,
    floor: f32,
    onset: usize,
    quiet: usize,
    voiced: usize,
    suppress: bool,
    stationary: StationaryFloor,
}
impl Segmenter {
    fn new() -> Self {
        Self { lead: std::collections::VecDeque::with_capacity(PRE_ROLL), speech: Vec::new(),
            floor: 0.0008, onset: 0, quiet: 0, voiced: 0, suppress: false,
            stationary: StationaryFloor::default() }
    }
    fn reset_with_floor(&mut self, floor: f32) {
        *self = Self { floor: floor.clamp(0.0005, 0.035), ..Self::new() };
    }
    fn discard_until_quiet(&mut self) {
        // Keep calibrated noise floor but never retain pre-gap audio or a
        // partial phrase. Wait for a fresh quiet boundary before recognition.
        self.reset_with_floor(self.floor);
        self.suppress = true;
    }
    #[cfg(test)]
    fn feed(&mut self, frame: [i16; FRAME]) -> Option<Segment> {
        let energy = frame_energy(&frame);
        self.feed_with_energy(frame, energy)
    }
    fn feed_with_energy(&mut self, frame: [i16; FRAME], energy: f32) -> Option<Segment> {
        let start_threshold = (self.floor * 3.0).clamp(0.003, 0.07);
        let continuation_threshold = (start_threshold * 0.62).max(0.0013);
        if self.suppress {
            if energy < continuation_threshold { self.quiet += 1; } else { self.quiet = 0; }
            if self.quiet >= END_SILENCE {
                self.reset_with_floor(self.floor);
            } else if let Some(floor) = self.stationary.feed(energy) {
                // A stationary low/moderate noise floor is the new quiet
                // boundary, not a decodable utterance. Preserve no pre-roll.
                self.reset_with_floor(floor);
            }
            return None;
        }
        if self.speech.is_empty() {
            if self.lead.len() == PRE_ROLL { self.lead.pop_front(); }
            self.lead.push_back(frame);
            if energy > start_threshold {
                self.onset += 1;
            } else {
                self.onset = 0;
                // Adapt only while idle and below the trigger. Never amplify
                // audio or raise the floor from an active speech event.
                self.floor = (self.floor * 0.96 + energy * 0.04).clamp(0.0005, 0.035);
            }
            if self.onset >= ONSET {
                self.speech = self.lead.drain(..).flatten().collect();
                self.quiet = 0;
                self.voiced = self.onset;
            }
            return None;
        }
        self.speech.extend_from_slice(&frame);
        if energy < continuation_threshold { self.quiet += 1; }
        else { self.quiet = 0; self.voiced += 1; }
        if self.quiet >= end_silence_frames(self.voiced, self.floor) && self.speech.len() / FRAME <= MAX_FRAMES {
            let samples = std::mem::take(&mut self.speech);
            self.reset_with_floor(self.floor);
            return Some(Segment::Utterance(samples));
        }
        if self.speech.len() / FRAME >= MAX_FRAMES {
            self.speech.clear();
            self.lead.clear();
            self.suppress = true;
            self.quiet = 0;
            return Some(Segment::TooLong);
        }
        None
    }
}

#[cfg(windows)]
pub(crate) struct WhisperLive {
    pub endpoint: String,
    pub decoder: std::sync::Arc<Decoder>,
    pub caption_mode: LocalCaptionMode,
}
#[cfg(windows)]
impl crate::engine::Backend for WhisperLive {
    fn run(&mut self, inner: &std::sync::Arc<crate::engine::Inner>) -> crate::engine::SessionOutcome {
        use crate::capture::RawPacket;
        use crate::engine::SessionOutcome;
        use crate::types::VoiceState;
        use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};
        // Capture and COM belong to this worker. OwnedMicrophoneBackend (not
        // this backend) retains the process-wide capture lease until checked
        // release. Do not call record_owned_pcm here; that would reacquire it.
        struct Com;
        impl Drop for Com {
            fn drop(&mut self) { unsafe { CoUninitialize() }; }
        }
        if let Err(error) = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.ok() {
            return SessionOutcome::Failed { state: VoiceState::Error, detail: format!("Cannot initialize local voice capture: {error}") };
        }
        let _com = Com;
        let epoch = inner.local_epoch();
        let changed = || {
            if inner.is_stopped() { SessionOutcome::Stopped }
            else if inner.is_muted() { SessionOutcome::Muted }
            else { SessionOutcome::Ended }
        };
        if !inner.local_current(epoch) { return changed(); }
        let capture = match crate::capture::Capture::open(&self.endpoint) {
            Ok(capture) => capture,
            Err(error) => return SessionOutcome::Failed { state: VoiceState::NoMic, detail: format!("Cannot open the selected local voice microphone: {error}") },
        };
        if !inner.local_current(epoch) { return changed(); }
        let detail = if inner.prefs().wake_enabled {
            "Say the exact wake and command together, or say the wake alone then one app command within the selected time. Physical actions require the same utterance and manual review. Capture pauses during local decoding."
        } else {
            "Wake phrase is optional. Say a command directly, for example mute, stop or open settings. Physical actions require manual review. Capture pauses during local decoding."
        };
        inner.set_listening("Local Whisper (experimental)", detail);
        let capture_buffer_frames = capture.buffer_frames().ok().map(|v| v as usize).unwrap_or(MAX_PACKET);
        let mut onset = None;
        let mut segmenter = Segmenter::new();
        let mut preview=CaptionPreview::new(self.caption_mode);
        let mut pending = Vec::with_capacity(MAX_PACKET + FRAME);
        let mut packet = Vec::with_capacity(MAX_PACKET);
        let mut last_packet = std::time::Instant::now();
        let mut last_signal = last_packet;
        let mut last_warning = last_packet;
        let mut meter = 0.0;
        while inner.local_current(epoch) {
            packet.clear();
            match capture.pump_command_raw(&mut packet, MAX_PACKET) {
                Ok(RawPacket::Empty) => {
                    if last_packet.elapsed() >= std::time::Duration::from_secs(2) {
                        return SessionOutcome::Failed { state: VoiceState::NoMic, detail: "No audio from the selected microphone for two seconds.".into() };
                    }
                    std::thread::sleep(std::time::Duration::from_millis(5));
                    continue;
                }
                Ok(RawPacket::Samples) => { last_packet = std::time::Instant::now(); }
                Ok(RawPacket::Discontinuity) => {
                    last_packet = std::time::Instant::now();
                    pending.clear();
                    packet.clear();
                    onset = None;
                    segmenter.discard_until_quiet();
                    preview = CaptionPreview::new(self.caption_mode);
                    inner.local_discard(epoch, "Microphone audio or timing gap; waiting for a fresh phrase.");
                    continue;
                }
                Err(_) => return SessionOutcome::Failed { state: VoiceState::Error, detail: "Local microphone read failed. Check the selected input.".into() },
            }
            if packet.len() >= MAX_PACKET {
                inner.local_discard(epoch, "Microphone packet exceeded the local utterance bound; audio discarded.");
                return SessionOutcome::Ended;
            }
            pending.extend_from_slice(&packet);
            let mut utterance = None;
            let mut consumed = 0;
            for bytes in pending.chunks_exact(FRAME) {
                if !inner.local_current(epoch) { return changed(); }
                let frame: [i16; FRAME] = bytes.try_into().expect("fixed frame");
                consumed += FRAME;
                let energy = frame_energy(&frame);
                meter = display_level(meter, energy);
                inner.on_level(meter);
                if energy > 2.0 / 32768.0 { last_signal = std::time::Instant::now(); }
                let was_active = !segmenter.speech.is_empty();
                match segmenter.feed_with_energy(frame, energy) {
                    Some(Segment::Utterance(samples)) => { utterance = Some(samples); break; }
                    Some(Segment::TooLong) => {
                        onset = None;
                        preview=CaptionPreview::new(self.caption_mode);
                        inner.local_discard(epoch, "Utterance exceeded 8 seconds; discarded without recognizing a command.");
                    }
                    None if !was_active && !segmenter.speech.is_empty() => {
                        onset = estimate_utterance_start(
                            last_packet, pending.len().saturating_sub(consumed), capture_buffer_frames,
                        ).map(|earliest_audio| crate::engine::SpeechOnset { earliest_audio, detected_at: last_packet });
                    }
                    None => {}
                }
            }
            drop(pending.drain(..consumed));
            if last_warning.elapsed() >= std::time::Duration::from_millis(500) {
                inner.input_warning(capture.warning(last_signal.elapsed() >= std::time::Duration::from_secs(2)));
                last_warning = std::time::Instant::now();
            }
            let Some(samples) = utterance else {
                // Completed previews may be shown during the quiet endpoint,
                // but never start new speculative inference during the silence.
                let partial = if segmenter.quiet == 0 {
                    preview.update(&segmenter.speech, &self.decoder, || inner.prefs().wake_word)
                } else { preview.collect_finished() };
                if let Some(text) = partial { inner.on_local_partial(epoch, &text); }
                continue;
            };
            // An unprovable onset is never passed as a fresh confirmation.
            let Some(started) = onset.take() else {
                preview = CaptionPreview::new(self.caption_mode);
                inner.local_discard(epoch, "Cannot establish utterance capture timing; audio discarded.");
                continue;
            };
            // Stop and reset the stream before inference: no capture/backlog
            // while decoding, and no costly COM endpoint reactivation afterward.
            // Failure is fail-closed rather than recognizing across a gap.
            if capture.pause_and_discard().is_err() {
                inner.local_discard(epoch, "Could not clear microphone audio; phrase discarded.");
                return SessionOutcome::Failed { state: VoiceState::Error, detail: "Could not pause the selected microphone.".into() };
            }
            pending.clear();
            packet.clear();
            // Give an almost-finished display-only request a bounded chance
            // to consume its reply without killing the warm model. Then hard
            // cancel any remaining request before the full utterance decode.
            // Audio cannot accumulate because capture has already paused.
            preview.drain_before_final(ENDPOINT_DRAIN, || inner.local_current(epoch));
            preview = CaptionPreview::new(self.caption_mode);
            inner.on_local_partial(epoch, "");
            inner.on_level(0.0);
            inner.local_notice(epoch, "Transcribing the bounded utterance locally...");
            let cancel = || !inner.local_current(epoch);
            // The selected family/custom wake is a vocabulary hint, not an
            // alternate action route. A changed preference invalidates this
            // entire capture/inference epoch and its eventual result.
            let active_wake = inner.prefs().wake_word;
            if !inner.local_current(epoch) { return changed(); }
            let result = (self.decoder)(&samples, RATE as u32, &active_wake, &cancel);
            if !inner.local_current(epoch) { return changed(); }
            match result {
                Ok(result) => inner.on_local_capture_result(epoch, &result, started),
                Err(error) => {
                    // No raw audio/transcript in a log. Decoder error detail
                    // may be displayed as a local status only.
                    return SessionOutcome::Failed { state: VoiceState::Error,
                        detail: format!("Local transcription failed: {error}") };
                }
            }
            if !inner.local_current(epoch) { return changed(); }
            if let Err(error) = capture.resume_empty() {
                return SessionOutcome::Failed { state: VoiceState::NoMic,
                    detail: format!("Cannot resume the selected local microphone: {error}") };
            }
            // Segmenter was already reset after the finished utterance; retain
            // its calibrated floor for the same selected endpoint and epoch.
            last_packet = std::time::Instant::now();
            last_signal = last_packet;
            last_warning = last_packet;
            meter = 0.0;
        }
        changed()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn caption_preview_is_bounded_and_cancelled_before_final_decode(){
        let mut preview=CaptionPreview::new(LocalCaptionMode::Responsive);
        let (send,recv)=std::sync::mpsc::channel();
        let decoder:std::sync::Arc<Decoder>=std::sync::Arc::new(move|pcm,_,wake,cancel|{
            send.send((pcm.len(),wake.to_string())).unwrap();
            while !cancel(){std::thread::yield_now();}
            Ok("Puffco start".into())
        });
        let audio=vec![0;RATE*5/2];
        assert!(preview.update(&audio[..RATE*2],&decoder,||panic!()).is_none());
        assert!(preview.update(&audio,&decoder,||"puffco".into()).is_none());
        assert_eq!(recv.recv_timeout(std::time::Duration::from_secs(2)).unwrap(),(RATE*5/2,"puffco".into()));
        assert!(preview.update(&audio,&decoder,||panic!()).is_none());
        drop(preview);
        assert!(recv.try_recv().is_err());
    }

    #[test]
    fn short_commands_and_slow_tiers_do_not_submit_speculative_decodes() {
        let decoder: std::sync::Arc<Decoder> = std::sync::Arc::new(|_,_,_,_| panic!("unexpected preview decode"));
        let audio = vec![0; RATE * 8];
        let mut fast = CaptionPreview::new(LocalCaptionMode::Responsive);
        assert!(fast.update(&audio[..RATE*5/2-1], &decoder, || panic!()).is_none());
        let mut balanced = CaptionPreview::new(LocalCaptionMode::LongPhrases);
        assert!(balanced.update(&audio[..RATE*4-1], &decoder, || panic!()).is_none());
        let mut slow = CaptionPreview::new(LocalCaptionMode::FinalOnly);
        assert!(slow.update(&audio, &decoder, || panic!()).is_none());
        assert!(fast.job.is_none() && balanced.job.is_none() && slow.job.is_none());
    }

    #[test]
    fn endpoint_drain_discards_completed_caption_without_cancelling_decoder() {
        use std::sync::{Arc, atomic::{AtomicBool, Ordering}};
        let release = Arc::new(AtomicBool::new(false));
        let saw_cancel = Arc::new(AtomicBool::new(false));
        let (r, c) = (release.clone(), saw_cancel.clone());
        let (send, recv) = std::sync::mpsc::channel();
        let decoder: Arc<Decoder> = Arc::new(move |_,_,_,cancel| {
            send.send(()).unwrap();
            while !r.load(Ordering::Acquire) {
                if cancel() { c.store(true, Ordering::Release); return Err("cancelled".into()); }
                std::thread::yield_now();
            }
            c.store(cancel(), Ordering::Release);
            Ok("Puffco start".into()) // must never become final command evidence
        });
        let audio = vec![0; RATE*5/2];
        let mut preview = CaptionPreview::new(LocalCaptionMode::Responsive);
        assert!(preview.update(&audio,&decoder,||"puffco".into()).is_none());
        recv.recv_timeout(std::time::Duration::from_secs(2)).unwrap();
        preview.drain_before_final(std::time::Duration::from_secs(2), || {
            release.store(true, Ordering::Release);
            true
        });
        assert!(preview.job.is_none());
        assert!(preview.collect_finished().is_none(), "caption text discarded");
        drop(preview);
        assert!(!saw_cancel.load(Ordering::Acquire));
    }

    #[test]
    fn stale_owner_skips_endpoint_wait_and_hard_cancels() {
        use std::sync::{Arc, atomic::{AtomicBool, Ordering}};
        let saw_cancel = Arc::new(AtomicBool::new(false));
        let c = saw_cancel.clone();
        let (send, recv) = std::sync::mpsc::channel();
        let decoder: Arc<Decoder> = Arc::new(move |_,_,_,cancel| {
            send.send(()).unwrap();
            while !cancel() { std::thread::yield_now(); }
            c.store(true, Ordering::Release);
            Err("cancelled".into())
        });
        let mut preview = CaptionPreview::new(LocalCaptionMode::Responsive);
        assert!(preview.update(&vec![0;RATE*5/2], &decoder, ||"puffco".into()).is_none());
        recv.recv_timeout(std::time::Duration::from_secs(2)).unwrap();
        preview.drain_before_final(ENDPOINT_DRAIN, || false);
        assert!(preview.job.is_some(), "owner invalidation cannot wait for inference");
        drop(preview);
        assert!(saw_cancel.load(Ordering::Acquire));
    }

    fn active() -> [i16; FRAME] {
        std::array::from_fn(|i| if i % 2 == 0 { 2000 } else { -2000 })
    }
    #[test]
    fn exact_same_utterance_ui_or_review_only_and_optional_ungated_mode() {
        let mut prefs = VoicePrefs::default();
        prefs.wake_word="puffco".into();
        assert_eq!(local_intent("Puffco, open Appearance.", &prefs), LocalIntent::Ui(VoiceCommand::OpenTab("appearance".into())));
        assert_eq!(local_intent("Puffcoo, open appearance", &prefs), LocalIntent::Ui(VoiceCommand::OpenTab("appearance".into())));
        for phrase in ["Puffcoo", "Puffcoo, start a dab", "Puffcoo, turn captions on", "Puffcoo, confirm start"] {
            assert_eq!(local_intent(phrase, &prefs), LocalIntent::NoWake, "{phrase}");
        }
        for phrase in ["open Appearance", "Puffcoat, open appearance", "Puffco", "Hey Puppy, open settings", "CARTA open settings"] {
            assert!(!matches!(local_intent(phrase, &prefs), LocalIntent::Ui(_)), "{phrase}");
        }
        assert_eq!(local_intent("Puffco, start a dab for 2 minutes.", &prefs), LocalIntent::PhysicalReview(VoiceCommand::StartDabTimed { duration_s: 120 }));
        assert_eq!(local_intent("Puffco, boost.", &prefs), LocalIntent::PhysicalReview(VoiceCommand::Boost));
        assert_eq!(local_intent("Puffco, stop session.", &prefs), LocalIntent::PhysicalReview(VoiceCommand::StopSession));
        assert_eq!(local_intent("Puffco, start session.", &prefs), LocalIntent::PhysicalReview(VoiceCommand::StartSession));
        assert_eq!(local_intent("Puffco, start session or boost.", &prefs), LocalIntent::Unsupported);
        assert_eq!(local_intent("Puffco, fire it up.", &prefs), LocalIntent::PhysicalReview(VoiceCommand::StartSession));
        assert_eq!(start_evidence("Puffco, fire it up.", &prefs, &VoiceCommand::StartSession), VoiceStartEvidence::ExactLiteral);
        assert_eq!(local_intent("Puffco, get the session going.", &prefs), LocalIntent::PhysicalReview(VoiceCommand::StartSession));
        assert_eq!(start_evidence("Puffco, get the session going.", &prefs, &VoiceCommand::StartSession), VoiceStartEvidence::ExactLiteral);
        assert_eq!(local_intent("Puffco, let's get started.", &prefs), LocalIntent::PhysicalReview(VoiceCommand::StartSession));
        assert_eq!(start_evidence("Puffco, let's get started.", &prefs, &VoiceCommand::StartSession), VoiceStartEvidence::ReviewOnly);
        assert_eq!(local_intent("Puffco, open prefs.", &prefs), LocalIntent::Ui(VoiceCommand::OpenTab("settings".into())));
        assert_eq!(local_intent("Puffco, what's my charge left?", &prefs), LocalIntent::Ui(VoiceCommand::ReadStatus(crate::VoiceStatusQuery::Battery)));
        assert_eq!(local_intent("Puffco, don't fire it up.", &prefs), LocalIntent::Unsupported);
        assert_eq!(local_intent("Puffco, switch to nord theme.", &prefs), LocalIntent::Ui(VoiceCommand::SetTheme("nord".into())));
        assert_eq!(local_intent("Puffco, turn on high contrast.", &prefs), LocalIntent::Ui(VoiceCommand::HandsFree(crate::HandsFree::Setting(crate::local_settings::SettingRequest::Set { id: crate::local_settings::SettingId::HighContrast, value:crate::local_settings::SettingValue::Bool(true) }))));
        assert_eq!(local_intent("Puffco, replay last session.", &prefs), LocalIntent::Ui(VoiceCommand::OpenLastSession));
        assert_eq!(local_intent("Puffco, open the device picker.", &prefs), LocalIntent::Ui(VoiceCommand::OpenDevicePicker));
        assert_eq!(local_intent("Puffco, what theme is this?", &prefs), LocalIntent::Ui(VoiceCommand::ReadStatus(crate::VoiceStatusQuery::Theme)));
        assert_eq!(local_intent("Puffco, run show chill vibe.", &prefs), LocalIntent::PhysicalReview(VoiceCommand::RunLedShow(Some("chill vibe".into()))));
        assert_eq!(local_intent("Puffco, turn off animations.", &prefs), LocalIntent::Ui(VoiceCommand::SetPreference { option: crate::AppPreference::ReducedMotion, on: Some(true) }));
        for phrase in ["Okay, hey Puffco, um start sesh please.", "Puffco, start dab start sesh thanks.", "Puffco, could you start a session thank you."] {
            assert_eq!(local_intent(phrase, &prefs), LocalIntent::PhysicalReview(VoiceCommand::StartSession), "{phrase}");
        }
        for phrase in ["We should tell Puffco start sesh", "Puffco don't start sesh", "Puffco start sesh open HUD", "Puffco Carta start sesh", "Puffco, I heard loud music and start sesh"] {
            assert!(!matches!(local_intent(phrase, &prefs), LocalIntent::Ui(_) | LocalIntent::PhysicalReview(_)), "{phrase}");
        }
        assert_eq!(local_intent("Hey, Puffco!", &prefs), LocalIntent::WakeOnly);
        assert_eq!(local_followup_intent("open HUD", &prefs), LocalIntent::Ui(VoiceCommand::OpenHud));
        assert!(matches!(local_intent("Puffco, turn off auto record", &prefs), LocalIntent::Ui(VoiceCommand::HandsFree(crate::HandsFree::Setting(_)))));
        assert_eq!(local_followup_intent("turn off auto record", &prefs), LocalIntent::Unsupported);
        assert_eq!(local_followup_intent("turn off animations", &prefs), LocalIntent::Unsupported);
        assert!(matches!(local_followup_intent("what is the coach pace", &prefs), LocalIntent::Ui(VoiceCommand::HandsFree(crate::HandsFree::Setting(crate::local_settings::SettingRequest::Read(_))))));
        for rejected in ["start sesh", "boost", "stop session", "Carta open HUD", "car ta open HUD", "hi car ta open HUD", "puff co open HUD", "don't open HUD", "open HUD or close HUD", "I heard the music"] {
            assert_eq!(local_followup_intent(rejected, &prefs), LocalIntent::Unsupported, "{rejected}");
        }
        prefs.wake_enabled=false;
        assert_eq!(local_intent("open settings", &prefs), LocalIntent::Ui(VoiceCommand::OpenTab("settings".into())));
        assert_eq!(local_intent("Puffco, open HUD", &prefs), LocalIntent::Ui(VoiceCommand::OpenHud));
        assert_eq!(local_intent("start session", &prefs), LocalIntent::PhysicalReview(VoiceCommand::StartSession));
        assert_eq!(local_intent("confirm start", &prefs), LocalIntent::ReviewDecision(VoiceReviewDecision::ConfirmStart));
        assert_eq!(local_intent("stop", &prefs), LocalIntent::PhysicalReview(VoiceCommand::StopSession));
        assert_eq!(local_intent("", &prefs), LocalIntent::Unsupported);
        assert_eq!(start_evidence("start dab", &prefs, &VoiceCommand::StartSession), VoiceStartEvidence::ExactLiteral);
        assert_eq!(start_evidence("start a dab at 500", &prefs, &VoiceCommand::StartSession), VoiceStartEvidence::ReviewOnly);
        prefs.wake_word="opal assistant".into();
        assert!(matches!(local_intent("Opal assistant, open HUD", &prefs), LocalIntent::Ui(VoiceCommand::OpenHud)));
    }

    #[test]
    fn local_voice_routes_read_only_status_and_preserves_explicit_units() {
        use crate::types::VoiceStatusQuery;
        let mut prefs = VoicePrefs::default(); prefs.wake_word = "puffco".into();
        assert_eq!(local_intent("Puffco, battery status.", &prefs), LocalIntent::Ui(VoiceCommand::ReadStatus(VoiceStatusQuery::Battery)));
        assert_eq!(local_intent("Puffco, set brightness to 50%." , &prefs), LocalIntent::PhysicalReview(VoiceCommand::SetBrightness(128)));
        assert_eq!(local_intent("Puffco, start a dab at five fifty for two minutes.", &prefs), LocalIntent::PhysicalReview(VoiceCommand::StartDabSpecified { temp_f: 550., duration_s: 120 }));
        assert_eq!(local_intent("Puffco, start a dab at five fifty for five minutes.", &prefs), LocalIntent::Unsupported);
        assert_eq!(start_evidence("Puffco start a dab at five fifty for two minutes", &prefs, &VoiceCommand::StartDabSpecified { temp_f: 550., duration_s: 120 }), VoiceStartEvidence::ReviewOnly);
        assert_eq!(local_followup_intent("start a dab at five fifty for two minutes", &prefs), LocalIntent::Unsupported);
    }

    #[test]
    fn literal_quotation_never_becomes_a_live_command_or_review() {
        let mut prefs = VoicePrefs::default();
        for text in [
            r#"Puffco "mood lights""#, r#"Puffco "lights""#,
            r#""Puffco" lights"#, r#""Puffco lights""#,
            r#"Puffco "turn on the lights""#, r#"Puffco "confirm start""#,
            r#"Puffco "cancel start""#, r#"Puffco "never mind""#,
            r#"Puffco "stop""#, r#"Puffco "open settings""#,
            r#"Puffco "start a dab" wait stop"#,
            "Puffco 'turn on the lights'", "Puffco \u{201c}confirm start\u{201d}",
        ] {
            assert_eq!(local_intent(text, &prefs), LocalIntent::Unsupported, "{text}");
        }
        assert_eq!(local_intent(r#"Puff co "open settings""#, &prefs), LocalIntent::NoWake);
        assert_eq!(local_intent("Puffco, what's my battery level?", &prefs),
            LocalIntent::Ui(VoiceCommand::ReadStatus(crate::VoiceStatusQuery::Battery)));
        assert_eq!(local_intent("Puffco, start a dab wait stop", &prefs),
            LocalIntent::PhysicalReview(VoiceCommand::StopSession));
        prefs.wake_enabled = false;
        assert_eq!(local_intent(r#""confirm start""#, &prefs), LocalIntent::Unsupported);
        assert_eq!(local_intent(r#""turn on the lights""#, &prefs), LocalIntent::Unsupported);
    }

    #[test]
    fn local_numbers_preserve_sign_and_reject_negative_absolute_requests() {
        let prefs = VoicePrefs::default();
        for text in [
            "Puffco set temperature to -500",
            "Puffco set temperature to \u{2212}500",
            "Puffco set temperature to - 500",
            "Puffco set temperature to --500",
            "Puffco set temperature to -.5",
            "Puffco set time to -10 seconds",
            "Puffco set brightness to -50%",
            "Puffco start a dab at -500 for 30 seconds",
            "Puffco start a dab for -30 seconds",
        ] {
            assert_eq!(local_intent(text, &prefs), LocalIntent::Unsupported, "{text}");
        }
        for text in ["Puffco add -10 degrees", "Puffco add \u{2212}10 degrees", "Puffco add - 10 degrees", "Puffco add minus ten degrees"] {
            assert_eq!(local_intent(text, &prefs), LocalIntent::PhysicalReview(VoiceCommand::AddTemp(-10.0)), "{text}");
        }
        assert_eq!(local_intent("Puffco add -10 seconds", &prefs), LocalIntent::PhysicalReview(VoiceCommand::AddTime(-10.0)));
        assert_eq!(local_intent("Puffco add 10 degrees", &prefs), LocalIntent::PhysicalReview(VoiceCommand::AddTemp(10.0)));
        assert_eq!(local_intent("Puffco set brightness to 50%", &prefs), LocalIntent::PhysicalReview(VoiceCommand::SetBrightness(128)));
    }

    #[test]
    fn exact_heat_up_a_dab_is_addressed_only_and_never_overrides_stop() {
        let mut prefs = VoicePrefs::default();
        prefs.wake_word = "puffco".into();
        prefs.wake_enabled = true;
        for phrase in ["Puffco heat up a dab", "Puffco, heat up a dab!", "Puffco please heat up a dab now."] {
            assert_eq!(local_intent(phrase, &prefs), LocalIntent::PhysicalReview(VoiceCommand::StartSession), "{phrase}");
            assert_eq!(start_evidence(phrase, &prefs, &VoiceCommand::StartSession), VoiceStartEvidence::ExactLiteral, "{phrase}");
        }
        for phrase in [
            "heat up a dab", "Carta heat up a dab", "Puffcoo heat up a dab",
            "Puffco don't heat up a dab", "Puffco heat up a dab?",
            "Puffco should I heat up a dab", "\"Puffco heat up a dab\"",
            "Puffco heat up a dab or stop", "Puffco heat up a dab wait stop",
            "Puffco heat up a dab for 60 seconds", "Puffco heat up a dab at 500",
        ] {
            assert_eq!(start_evidence(phrase, &prefs, &VoiceCommand::StartSession), VoiceStartEvidence::ReviewOnly, "{phrase}");
        }
        assert_eq!(local_intent("heat up a dab", &prefs), LocalIntent::NoWake);
        assert_eq!(local_intent("Puffco heat up a dab wait stop", &prefs), LocalIntent::PhysicalReview(VoiceCommand::StopSession));
        prefs.wake_enabled = false;
        assert_eq!(start_evidence("heat up a dab", &prefs, &VoiceCommand::StartSession), VoiceStartEvidence::ReviewOnly);
    }

    #[test]
    fn addressed_natural_heating_aliases_are_literal_and_bounded() {
        let mut prefs = VoicePrefs::default();
        prefs.wake_word = "puffco".into();
        for phrase in ["Puffco heat up the chamber", "Puffco, heat the chamber!", "Puffco heat my chamber please.",
            "Puffco, um heat up the chamber.", "Puffco warm up the chamber", "Puffco preheat the chamber",
            "Puffco start warming up", "Puffco fire it up", "Puffco fire up the rig", "Puffco heat up the rig",
            "Puffco boot up the device", "Puffco, go ahead and heat the chamber", "Puffco go ahead and start a dab",
            "Puffco, get the session going.", "Puffco get this session going", "Puffco start the chamber heating", "Puffco heat up chamber"] {
            assert_eq!(local_intent(phrase, &prefs), LocalIntent::PhysicalReview(VoiceCommand::StartSession), "{phrase}");
            assert_eq!(start_evidence(phrase, &prefs, &VoiceCommand::StartSession), VoiceStartEvidence::ExactLiteral, "{phrase}");
        }
        for phrase in ["heat up the chamber", "Carta heat up the chamber", "Puffcoo heat the chamber", "Puffco, don't heat the chamber",
            "Puffco heat up the chamber?", "Puffco should I heat up the chamber", "Puffco, go ahead and heat the chamber or stop",
            "Puffco heat the chamber for 30 seconds", "Puffco heat the chamber at 500", "Puffco heat the chamber then boost",
            "Puffco heat, the chamber", "Puffco said heat the chamber", "Puffco, heat the chamber start the dab",
            "Puffco I get the session going", "Puffco get the session going?", "Puffco do not get this session going",
            "Puffco, get the session going or stop", "Puffco get my computer session going", "Puffco I start the chamber heating",
            "Puffco let's get started", "\"Puffco get the session going\"", "Puffco start the chamber heating at 500",
            "\"Puffco heat the chamber\"", "Puffco go ahead and go ahead and heat the chamber", "Puffco go ahead, and heat the chamber"] {
            assert_eq!(start_evidence(phrase, &prefs, &VoiceCommand::StartSession), VoiceStartEvidence::ReviewOnly, "{phrase}");
        }
        assert_eq!(local_intent("Puffco heat the chamber wait stop", &prefs), LocalIntent::PhysicalReview(VoiceCommand::StopSession));
        assert_eq!(local_followup_intent("heat the chamber", &prefs), LocalIntent::Unsupported);
        prefs.wake_enabled = false;
        assert_eq!(start_evidence("heat the chamber", &prefs, &VoiceCommand::StartSession), VoiceStartEvidence::ReviewOnly);
        prefs.wake_word = "jarvis".into();
        assert_eq!(start_evidence("Jarvis heat up the chamber", &prefs, &VoiceCommand::StartSession), VoiceStartEvidence::ExactLiteral);
        assert_eq!(start_evidence("drivers heat up the chamber", &prefs, &VoiceCommand::StartSession), VoiceStartEvidence::ReviewOnly);
    }

    #[test]
    fn bounded_hud_homophone_is_ui_only() {
        let prefs=VoicePrefs::default();
        assert_eq!(local_intent("Puffco open hood",&prefs),LocalIntent::Ui(VoiceCommand::OpenHud));
        assert_eq!(local_intent("Puffco close the hood",&prefs),LocalIntent::Ui(VoiceCommand::CloseHud));
        assert_eq!(local_intent("Puffco heat the hood",&prefs),LocalIntent::Unsupported);
        assert_eq!(local_intent("Puffco don't open hood",&prefs),LocalIntent::Unsupported);
        assert_eq!(local_intent("open hood",&prefs),LocalIntent::NoWake);
    }

    #[test]
    fn explicit_no_wait_correction_prioritizes_stop_not_start() {
        let prefs=VoicePrefs::default();
        assert_eq!(local_intent("Puffco, heat that chamber up, no wait stop.",&prefs),LocalIntent::PhysicalReview(VoiceCommand::StopSession));
        assert!(is_stop_followup("no, wait stop"));
        assert!(!is_stop_followup("no stop"));
        assert!(!is_stop_followup("no wait don't stop"));
    }

    #[test]
    fn addressed_compound_start_and_stop_accept_complete_natural_phrases() {
        let mut prefs=VoicePrefs::default(); prefs.wake_word="puffco".into();
        for phrase in ["Puffco, hey start up a dab", "Puffco heat that chamber up",
            "Puffco dab time", "Hey, Puffco start a fresh dab up", "Puffco heat up this chamber",
            "Puffco heat the rig up", "Puffco sesh time!", "Puffco, please start up my session now"] {
            assert_eq!(local_intent(phrase,&prefs),LocalIntent::PhysicalReview(VoiceCommand::StartSession),"{phrase}");
            assert_eq!(start_evidence(phrase,&prefs,&VoiceCommand::StartSession),VoiceStartEvidence::ExactLiteral,"{phrase}");
        }
        for phrase in ["hey start up a dab","Carta heat that chamber up","Puffcoo dab time",
            "Puffco is it dab time","Puffco dab time?","Puffco don't start up a dab",
            "Puffco start up the music","Puffco heat that stove up","Puffco start up a dab up",
            "Puffco heat up that chamber up","Puffco heat that chamber up for 60 seconds",
            "Puffco heat, that chamber up","Puffco start this session","Puffco dab time then start",
            "Puffco hey hey start up a dab","Puffco start up a dab or stop",
            "\"Puffco dab time\"","Puffco uh dab time","Puffco, start. up a dab"] {
            assert_eq!(start_evidence(phrase,&prefs,&VoiceCommand::StartSession),VoiceStartEvidence::ReviewOnly,"{phrase}");
        }
        for phrase in ["stop heating","end the session","cancel the dab","wait, end my sesh!","stop this session"] {
            assert!(is_stop_followup(phrase),"{phrase}");
        }
        for phrase in ["stop the music","don't end the session","end the session?","wait. stop heating",
            "end the session tomorrow","wait wait stop","Puffco stop heating","start up a dab","[stop heating]"] {
            assert!(!is_stop_followup(phrase),"{phrase}");
        }
        for phrase in ["Puffco, hey start up a dab wait stop", "Puffco heat that chamber up stop heating",
            "Puffco dab time end the session","Puffco dab time wait, end my sesh!",
            "Puffco cancel the dab","Puffco stop this session"] {
            assert_eq!(local_intent(phrase,&prefs),LocalIntent::PhysicalReview(VoiceCommand::StopSession),"{phrase}");
        }
        prefs.wake_word="opal assistant".into();
        assert_eq!(start_evidence("Opal assistant, heat that chamber up",&prefs,&VoiceCommand::StartSession),VoiceStartEvidence::ExactLiteral);
        assert_eq!(local_intent("Opal assistant dab time",&prefs),LocalIntent::PhysicalReview(VoiceCommand::StartSession));
        assert_eq!(local_intent("drivers dab time",&prefs),LocalIntent::NoWake);
        prefs.wake_enabled=false;
        assert_eq!(start_evidence("dab time",&prefs,&VoiceCommand::StartSession),VoiceStartEvidence::ReviewOnly);
        assert_eq!(start_evidence("heat that chamber up",&prefs,&VoiceCommand::StartSession),VoiceStartEvidence::ReviewOnly);
        assert_eq!(start_evidence("hey start up a dab",&prefs,&VoiceCommand::StartSession),VoiceStartEvidence::ExactLiteral);
        assert_eq!(local_intent("hey start up a dab",&prefs),LocalIntent::PhysicalReview(VoiceCommand::StartSession));
    }

    #[test]
    fn setting_raw_guard_preserves_questions_for_reads_only() {
        use crate::local_settings::{SettingId, SettingRequest, SettingValue};
        let read=SettingRequest::Read(SettingId::Captions);
        let set=SettingRequest::Set{id:SettingId::Captions,value:SettingValue::Bool(true)};
        let adjust=SettingRequest::Adjust{id:SettingId::TextSize,delta:5};
        assert!(!setting_raw_ambiguous("Puffco, are captions on?",read,false));
        assert!(!setting_raw_ambiguous("Puffco, what's the text size?",read,false));
        assert!(!setting_raw_ambiguous("Puffco, turn captions on.",set,false));
        assert!(setting_raw_ambiguous("Puffco, turn captions on?",set,false));
        assert!(setting_raw_ambiguous("Puffco, increase text size?",adjust,false));
        assert!(setting_raw_ambiguous("Puffco, \"turn captions on\"",set,false));
        assert!(setting_raw_ambiguous("Puffco, 'turn captions on'",set,false));
        assert!(setting_raw_ambiguous("Puffco, \u{201c}are captions on?\u{201d}",read,false));
        assert!(!setting_raw_ambiguous("Puffco, could you turn captions on?",set,true));
        assert!(setting_raw_ambiguous("Puffco, could? you turn captions on?",set,true));
        assert!(setting_raw_ambiguous("Puffco, \"could you turn captions on?\"",set,true));
        let mut prefs=VoicePrefs::default(); prefs.wake_word="puffco".into();
        assert_eq!(local_intent("Puffco, can you turn captions on?",&prefs),LocalIntent::Ui(VoiceCommand::HandsFree(crate::HandsFree::Setting(set))));
        assert_eq!(local_intent("Puffco turn captions on?",&prefs),LocalIntent::Unsupported);
        assert_eq!(local_intent("Puffco are captions on?",&prefs),LocalIntent::Ui(VoiceCommand::HandsFree(crate::HandsFree::Setting(read))));
    }

    #[test]
    fn direct_start_evidence_requires_exact_literal_wake_and_start() {
        let mut prefs = VoicePrefs::default(); prefs.wake_word = "puffco".into();
        for exact in [
            "Puffco start dab", "Puffco, start a dab.", "Puffco start session", "Puffco start a session",
            "Puffco start sesh", "Puffco. Start dab!", "Hey Puffco start dab", "Puffco start dab please",
            "Puffco, start the dab.", "Puffco start my session", "Puffco, begin a dab.", "Puffco begin my session.",
            "Puffco, please start a dab.", "Puffco kindly start the session.",
            "Okay, hey Puffco, start a dab please.", "Puffco, start a dab, please.",
            "Puffco, start a dab thanks.", "Puffco, start a dab thank you.",
            "Puffco, start a dab now.", "Puffco, start a new dab session now please.",
            "Puffco start a fresh sesh.", "Puffco, start my new session.",
            "Puffco start", "Puffco, start.", "Puffco start!", "Puffco start now.",
            "Hey Puffco start.", "Puffco, start, please.", "Puffco, please start heating.",
            "Puffco start heating now please.", "Puffco, heat up.", "Puffco, heat it up, thanks.",
            "Puffco start it up now.",
            "Puffco, Start, dab.", "Puffco start, a dab", "Puffco, begin, the session please.",
            "Puffco, start, a fresh sesh now.", "Puffco begin heating.", "Puffco begin heat.",
            "Puffco start, heating.", "Puffco begin, heating.",
            "Okay, hey Puffco, um start sesh please.", "Puffco, um start a dab.",
            "Puffco, uh, please start session.", "Puffco, please, um start a dab now.",
            "Puffco, uh heat up a dab.",
        ] {
            assert_eq!(local_intent(exact, &prefs), LocalIntent::PhysicalReview(VoiceCommand::StartSession), "{exact}");
            assert_eq!(start_evidence(exact, &prefs, &VoiceCommand::StartSession), VoiceStartEvidence::ExactLiteral, "{exact}");
        }
        for uncertain in [
            "Puffco begin", "Puffco heat", "Puffco warm up", "Puffco start it", "Puffco start up",
            "Puffco start heating for 30 seconds", "Puffco start heating at 500 degrees",
            "Puffco start the blue profile", "Puffco starting a dab", "Puffco start heating stop",
            "Puffco start now stop", "Puffco start and stop", "Puffco heat it up and stop.",
            "Puffco start dev", "Puffco stir a dab", "Puffco started dab", "Puffco start dab start sesh", "Puffco start dab for 60 seconds",
            "Puffco start a dab at five fifty", "Puffco start a dab at five fifty for two minutes",
            "Puffco start a dab now at 550", "Puffco start a dab for...", "start dab", "Carta start dab",
            "Puffcoo start dab", "Puffco don't start dab", "Puffco should I start dab", "Puffco can you start a dab",
            "Puffco could you start a dab", "Puffco start dab?", "Puffco [start] dab", "[Puffco] start dab",
            "Puffco start dab...", "Puffco start dab.?", "Puffco start-dab", "Puffco start. dab",
            "\"Puffco start dab\"", "Puffco start dab start session",
            "Puffco start a dab, um.", "Puffco start a dab thanks um.",
            "Puffco um uh start a dab", "Puffco um start", "Puffco uh start it up",
            "Puffco, um. start dab", "Puffco, uh start, um a dab", "Puffco um don't start dab",
            "Puffco, um start dab wait stop", "Puffco, um start dab or stop",
            "Puffco, um I heard music start dab", "I heard Puffco um start dab",
            "Puffco, um could you start dab", "Puffco um start dab?", "\"Puffco um start dab\"",
            "Puffco, um start dev", "Puffco, um stir a dab", "Puffco, um started dab",
            "Puffco, um start dab for 30 seconds", "Puffco, um start dab then boost",
            "Puffco, please please start a dab.", "Hey hey Puffco start dab.", "Puffco start an dab.",
            "Puffco start this session.", "Puffco start dab right now.", "Puffco start dab and stop.",
            "Puffco start dab or stop.", "Puffco stop then start dab.", "Puffco start dab no stop.",
            "Puffco start dab wait stop.", "Puffco start dab — wait",
            "Puffco, start,, dab", "Puffco, start! dab", "Puffco, start? dab", "Puffco, start... dab",
            "Puffco, start, a, dab", "Puffco, start, dab, session", "Puffco, start, dab?",
            "Puffco, don't start, dab", "Puffco, start, dab no stop", "Puffco, start, dab or stop",
            "Puffco, start, dev", "Puffco, start, dab start dab", "Puffco, start, dab for 30 seconds",
            "Puffco, should I start, dab", "Puffco, start, music", "start, dab", "Carta, start, dab",
            "Puffco, boot up", "Puffco, begin. heating", "Puffco, heat, up", "Puffco, begin heating?",
        ] {
            assert_eq!(start_evidence(uncertain, &prefs, &VoiceCommand::StartSession), VoiceStartEvidence::ReviewOnly, "{uncertain}");
        }
        prefs.wake_word = "jarvis".into();
        assert_eq!(start_evidence("Jarvis, start dab.", &prefs, &VoiceCommand::StartSession), VoiceStartEvidence::ExactLiteral);
        assert_eq!(local_intent("drivers start dab", &prefs), LocalIntent::NoWake);
        assert_eq!(start_evidence("drivers start dab", &prefs, &VoiceCommand::StartSession), VoiceStartEvidence::ReviewOnly);
        prefs.wake_word = "opal assistant".into();
        assert_eq!(local_intent("Hey, Opal assistant, start the session please.", &prefs), LocalIntent::PhysicalReview(VoiceCommand::StartSession));
        assert_eq!(start_evidence("Hey, Opal assistant, start the session please.", &prefs, &VoiceCommand::StartSession), VoiceStartEvidence::ExactLiteral);
        assert_eq!(start_evidence("Opal assistant start a dab.", &prefs, &VoiceCommand::StartSession), VoiceStartEvidence::ExactLiteral);
        prefs.wake_enabled = false;
        assert_eq!(start_evidence("start dab", &prefs, &VoiceCommand::StartSession), VoiceStartEvidence::ExactLiteral);
        assert_eq!(start_evidence("um start dab", &prefs, &VoiceCommand::StartSession), VoiceStartEvidence::ReviewOnly);
        assert_eq!(start_evidence("start, dab", &prefs, &VoiceCommand::StartSession), VoiceStartEvidence::ReviewOnly);
        assert_eq!(start_evidence("begin heating", &prefs, &VoiceCommand::StartSession), VoiceStartEvidence::ReviewOnly);
        assert_eq!(start_evidence("Opal assistant start dab", &prefs, &VoiceCommand::StartSession), VoiceStartEvidence::ExactLiteral);
        assert_eq!(start_evidence("Opal assistant start, dab", &prefs, &VoiceCommand::StartSession), VoiceStartEvidence::ExactLiteral);
        assert_eq!(start_evidence("start dab at 550", &prefs, &VoiceCommand::StartSession), VoiceStartEvidence::ReviewOnly);
        assert_eq!(start_evidence("start dab", &prefs, &VoiceCommand::StopSession), VoiceStartEvidence::ReviewOnly);
    }

    #[test]
    fn natural_colloquial_session_and_slot_commands_remain_typed_reviews() {
        let mut prefs = VoicePrefs::default(); prefs.wake_word = "puffco".into();
        for exact in ["Puffco stop the sesh", "Puffco end the dab", "Puffco end session", "Puffco end the sesh"] {
            assert_eq!(local_intent(exact, &prefs), LocalIntent::PhysicalReview(VoiceCommand::StopSession), "{exact}");
        }
        for exact in ["Puffco switch to profile two", "Puffco switch to slot 2", "Puffco switch to preset two"] {
            assert_eq!(local_intent(exact, &prefs), LocalIntent::PhysicalReview(VoiceCommand::SelectSlot(1)), "{exact}");
        }
        assert_eq!(local_intent("Puffco start my session", &prefs), LocalIntent::PhysicalReview(VoiceCommand::StartSession));
        assert_eq!(start_evidence("Puffco start my session", &prefs, &VoiceCommand::StartSession), VoiceStartEvidence::ExactLiteral);
        for unrelated in ["Puffco I had a dab", "Puffco take a hit", "Puffco don't start", "Puffco start developer tools", "Puffco reclaim my rig", "Puffco switch to the music", "Drivers start dab"] {
            assert!(!matches!(local_intent(unrelated, &prefs), LocalIntent::PhysicalReview(_)), "{unrelated}");
        }
    }

    #[test]
    fn active_stop_grammar_accepts_natural_request_without_reliable_wake_only() {
        let mut prefs = VoicePrefs {wake_word:"puffco".into(), ..Default::default()};
        for phrase in ["stop", "hey stop", "wait, stop!", "please stop the session", "no wait stop now", "actually stop it", "fucking stop", "and stop", "puff go stop", "Puffcoo, stop heating", "puff code stop the chamber please", "end this sesh", "cancel my dab", "Puffco please fucking stop"] {
            assert!(active_session_stop_phrase(phrase,&prefs),"{phrase}");
        }
        for phrase in ["don't stop", "do not stop", "I heard stop", "I said stop", "never stop", "stop?", "\"stop\"", "Puffco \"stop\"", "stop the music", "Puffco stop listening", "stop talking", "Carta stop", "start dab", "stop and start", "cancel", "Session ended. The chamber is cooling.","The chamber is warming. Target 500 degrees.","Near target. 500 degrees.","Session active."] {
            assert!(!active_session_stop_phrase(phrase,&prefs),"{phrase}");
        }
        assert_eq!(local_intent("Puffco \"stop\"",&prefs),LocalIntent::Unsupported);
        prefs.wake_word="jarvis".into();
        assert!(active_session_stop_phrase("Drivers, stop now", &prefs));
        assert!(!active_session_stop_phrase("drivers start dab", &prefs));
    }

    #[test]
    fn stop_followup_and_same_utterance_cancellation_are_exact() {
        let mut prefs = VoicePrefs::default(); prefs.wake_word = "puffco".into();
        for exact in ["stop", "wait stop", "wait, stop!", "stop session", "cancel"] { assert!(is_stop_followup(exact)); }
        for invalid in ["stop the music", "don't stop", "stop?", "stop and start", "Puffco stop", "Carta stop", "start dab", "boost", "[stop]", "I heard stop"] { assert!(!is_stop_followup(invalid), "{invalid}"); }
        for exact in [
            "Puffco start a dab wait stop", "Puffco, start a dab.... wait stop", "Puffco start session stop",
            "Puffco start sesh cancel", "Puffco, start the dab, stop.", "Hey Puffco start my session wait stop",
            "Puffco begin the session cancel", "Puffco, start, dab wait stop", "Puffco, start, a dab, cancel.",
            "Puffco, begin heating wait stop", "Puffco, um start a dab wait stop", "Puffco, uh heat up a dab cancel",
        ] {
            assert_eq!(local_intent(exact, &prefs), LocalIntent::PhysicalReview(VoiceCommand::StopSession), "{exact}");
            assert_eq!(start_evidence(exact, &prefs, &VoiceCommand::StartSession), VoiceStartEvidence::ReviewOnly, "{exact}");
        }
        for invalid in ["Puffco start a dab or stop", "Puffco start a dab wait don't stop", "Carta start a dab wait stop", "Puffco start dev wait stop", "Puffco start a dab wait stop the music", "Puffco start, dab or stop", "Puffco start, dab wait don't stop"] {
            assert!(!matches!(local_intent(invalid, &prefs), LocalIntent::PhysicalReview(VoiceCommand::StartSession | VoiceCommand::StopSession)), "{invalid}");
        }
    }

    #[test]
    fn exact_start_correction_and_review_decisions_are_local_and_separate() {
        let mut prefs = VoicePrefs::default();
        prefs.wake_word = "puffco".into();
        assert_eq!(local_intent("Puffco, start dev.", &prefs), LocalIntent::PhysicalReview(VoiceCommand::StartSession));
        assert_eq!(local_intent("Puffco, confirm start.", &prefs), LocalIntent::ReviewDecision(VoiceReviewDecision::ConfirmStart));
        assert_eq!(local_intent("Puffco, cancel start.", &prefs), LocalIntent::ReviewDecision(VoiceReviewDecision::CancelStart));
        assert_eq!(parse_command("start dev"), None);
        for rejected in ["start dev", "confirm start", "Carta start dev", "Puffco start dev tools", "Puffco please confirm start", "Puffco confirm start please", "Puffco confirm start or cancel", "Puffco don't confirm start", "Puffco confirm dev", "Hey Puffco confirm start", "Puffcoo confirm start", "I heard Puffco confirm start"] {
            assert!(!matches!(local_intent(rejected, &prefs), LocalIntent::ReviewDecision(_) | LocalIntent::PhysicalReview(_)), "{rejected}");
        }
        for rejected in ["confirm start", "cancel start", "start dev"] {
            assert_eq!(local_followup_intent(rejected, &prefs), LocalIntent::Unsupported);
        }
        prefs.wake_word = "carta".into();
        assert_eq!(local_intent("Carta, confirm start.", &prefs), LocalIntent::ReviewDecision(VoiceReviewDecision::ConfirmStart));
        prefs.wake_word = "opal assistant".into();
        assert_eq!(local_intent("Opal assistant, cancel start.", &prefs), LocalIntent::ReviewDecision(VoiceReviewDecision::CancelStart));
    }

    #[test]
    fn pinned_whisper_sapi_acoustic_corpus_routes_only_exact_positives() {
        let mut prefs = VoicePrefs::default();
        prefs.wake_word="puffco".into();
        // Raw transcript strings from the pinned Tiny synthetic acoustic corpus.
        // This fixture tests routing, not recognition on a live microphone.
        let positives = [
            "Puffco, Open Curves.", "Hey, Puffco, Open HUD.",
            "Puffco, Open Flash Profiles.", "Hey Puffco, Open Appearance.",
            "Puffco, Open Curves.", "Puffco, Open Settings.",
        ];
        let negatives = [
            "Hey Puffball, Open Curves.", "Can you show the settings for this game?",
            "Hey, Peter, open settings.", "Hey Coffee! Open HUD.",
            "There are some interesting temperatures in the weather forecast today.",
            "Open Curves.", "Hey Puppy, Open Curves.", "CARTA, Open Settings.",
            "Open Settings.", "Hey Popcorn. Open Settings.",
        ];
        for text in positives {
            assert!(matches!(local_intent(text, &prefs), LocalIntent::Ui(_)), "{text}");
        }
        for text in negatives {
            assert_eq!(local_intent(text, &prefs), LocalIntent::NoWake, "{text}");
        }
    }

    #[test]
    fn perceptual_meter_shows_quiet_usable_pcm_and_decay_without_changing_pcm() {
        let quiet: [i16; FRAME] = std::array::from_fn(|i| if i % 2 == 0 { 100 } else { -100 });
        let retained = quiet;
        let energy = frame_energy(&quiet);
        let heard = display_level(0.0, energy);
        assert!(heard > 0.4 && heard < 0.5);
        assert_eq!(quiet, retained);
        assert_eq!(display_level(0.0, frame_energy(&[0; FRAME])), 0.0);
        assert!(display_level(heard, 0.0) < heard);
        let mut decayed = heard;
        for _ in 0..100 { decayed = display_level(decayed, 0.0); }
        assert_eq!(decayed, 0.0);
    }

    #[test]
    fn segmenter_preserves_onset_and_bounds_with_no_dc_or_short_click() {
        let mut vad=Segmenter::new();
        for _ in 0..100 { assert!(vad.feed([1000; FRAME]).is_none()); }
        assert!(vad.feed(active()).is_none());
        for _ in 0..20 { assert!(vad.feed([0; FRAME]).is_none()); }
        for _ in 0..15 { assert!(vad.feed(active()).is_none()); }
        let mut output=None;
        for _ in 0..MAX_END_SILENCE {
            if let Some(Segment::Utterance(samples))=vad.feed([0; FRAME]) { output=Some(samples); }
        }
        let pcm=output.unwrap();
        assert!(pcm.windows(FRAME).any(|frame| frame==active()));
        assert!(pcm.len() <= MAX_FRAMES*FRAME);
        assert!(pcm.len() >= (15+END_SILENCE)*FRAME);
    }

    #[test]
    fn adaptive_endpoint_preserves_short_wake_and_long_natural_pause() {
        for (voiced, expected) in [(8, 33), (35, 25), (90, 30), (130, 35)] {
            let mut vad = Segmenter::new();
            for _ in 0..voiced { assert!(vad.feed(active()).is_none()); }
            for _ in 1..expected { assert!(vad.feed([0; FRAME]).is_none()); }
            assert!(matches!(vad.feed([0; FRAME]), Some(Segment::Utterance(_))), "{voiced}");
        }
        let mut vad = Segmenter::new();
        for _ in 0..10 { assert!(vad.feed(active()).is_none()); }
        for _ in 0..28 { assert!(vad.feed([0; FRAME]).is_none(), "560ms wake gap"); }
        for _ in 0..40 { assert!(vad.feed(active()).is_none()); }
        for _ in 0..24 { assert!(vad.feed([0; FRAME]).is_none()); }
        let Some(Segment::Utterance(pcm)) = vad.feed([0; FRAME]) else { panic!("complete phrase"); };
        assert!(pcm.len() >= (10+28+40+25)*FRAME);
        assert_eq!(end_silence_frames(35, 0.012), 28);
    }

    #[test]
    fn preroll_retains_soft_leading_speech_before_onset_debounce() {
        let mut vad = Segmenter::new();
        // 360ms leading low-energy speech below the start threshold, then
        // 80ms of clearly voiced frames. Old 300ms ring lost its first 7 frames.
        let soft = std::array::from_fn(|i| if i % 2 == 0 { 30 } else { -30 });
        for _ in 0..40 { assert!(vad.feed([0; FRAME]).is_none()); }
        for _ in 0..18 { assert!(vad.feed(soft).is_none()); }
        for _ in 0..ONSET { assert!(vad.feed(active()).is_none()); }
        assert_eq!(vad.speech.len(), PRE_ROLL * FRAME);
        assert_eq!(vad.speech.chunks_exact(FRAME).filter(|f| *f == soft).count(), 18);
    }

    #[test]
    fn conservative_utterance_timestamp_includes_pcm_and_endpoint_buffer() {
        use std::time::{Duration, Instant};
        let now = Instant::now();
        let start = estimate_utterance_start(now, 1600, 3200).unwrap();
        assert_eq!(now.duration_since(start), Duration::from_millis(800));
        assert!(estimate_utterance_start(now, usize::MAX, 3200).is_none());
        // Decoder completion notably later does not change this timestamp.
        let completion = now + Duration::from_secs(2);
        assert_eq!(completion.duration_since(start), Duration::from_millis(2800));
    }

    #[test]
    fn stationary_background_rearms_only_after_discard_and_calibration() {
        let mut vad = Segmenter::new();
        let noise = |n: usize| -> [i16; FRAME] {
            let level = 500 + (n % 7) as i16 * 7;
            std::array::from_fn(|i| if (i + n) % 2 == 0 { level } else { -level })
        };
        let mut abandoned = 0;
        for n in 0..(MAX_FRAMES + FLOOR_CALIBRATION_FRAMES + 100) {
            match vad.feed(noise(n)) {
                Some(Segment::TooLong) => abandoned += 1,
                Some(Segment::Utterance(_)) => panic!("background or clipped speech decoded"),
                None => {}
            }
        }
        assert_eq!(abandoned, 1);
        assert!(!vad.suppress);
        assert!(vad.floor > 0.01);
        for _ in 0..15 { assert!(vad.feed(active()).is_none()); }
        let mut output = None;
        for n in 0..MAX_END_SILENCE {
            if let Some(Segment::Utterance(samples)) = vad.feed(noise(n)) { output = Some(samples); }
        }
        let pcm = output.expect("new distinct speech above recovered floor");
        assert!(pcm.windows(FRAME).any(|frame| frame == active()));
        assert!(pcm.len() <= MAX_FRAMES * FRAME);
        // No repeated background-only decode and the next speech still works.
        for n in 0..100 { assert!(vad.feed(noise(n)).is_none()); }
        for _ in 0..ONSET { assert!(vad.feed(active()).is_none()); }
        let mut second = false;
        for n in 0..MAX_END_SILENCE {
            second |= matches!(vad.feed(noise(n)), Some(Segment::Utterance(_)));
        }
        assert!(second);
    }

    #[test]
    fn capture_gap_discards_partial_phrase_and_its_tail_until_fresh_quiet() {
        let mut vad = Segmenter::new();
        vad.floor = 0.01;
        for _ in 0..30 { assert!(vad.feed(active()).is_none()); }
        assert!(!vad.speech.is_empty());
        vad.discard_until_quiet();
        assert!(vad.speech.is_empty() && vad.lead.is_empty() && vad.suppress);
        for _ in 0..40 { assert!(vad.feed(active()).is_none()); }
        for _ in 0..END_SILENCE { assert!(vad.feed([0; FRAME]).is_none()); }
        assert!(!vad.suppress);
        assert_eq!(vad.floor, 0.01);
        for _ in 0..20 { assert!(vad.feed(active()).is_none()); }
        let mut complete = None;
        for _ in 0..MAX_END_SILENCE {
            if let Some(Segment::Utterance(samples)) = vad.feed([0; FRAME]) { complete = Some(samples); }
        }
        assert_eq!(complete.unwrap().len(), (20 + end_silence_frames(20, 0.01)) * FRAME);
    }

    #[test]
    fn variable_overlong_audio_does_not_calibrate_or_decode_its_tail() {
        let mut vad = Segmenter::new();
        for _ in 0..MAX_FRAMES { let _ = vad.feed(active()); }
        assert!(vad.suppress);
        for n in 0..(FLOOR_CALIBRATION_FRAMES * 3) {
            let level = if n % 2 == 0 { 300 } else { 900 };
            let frame = std::array::from_fn(|i| if i % 2 == 0 { level } else { -level });
            assert!(vad.feed(frame).is_none());
        }
        assert!(vad.suppress);
        assert_eq!(vad.stationary.count, 1);
    }

    #[test]
    fn continuous_overlong_activity_is_never_truncated_to_a_command() {
        let mut vad=Segmenter::new(); let mut denied=0;
        for _ in 0..(MAX_FRAMES*3) {
            match vad.feed(active()) {
                Some(Segment::TooLong) => denied+=1,
                Some(Segment::Utterance(_)) => panic!("clipped speech must not decode"),
                None=>{}
            }
        }
        assert_eq!(denied,1);
        for _ in 0..END_SILENCE { assert!(vad.feed([0; FRAME]).is_none()); }
        for _ in 0..ONSET { assert!(vad.feed(active()).is_none()); }
        let mut recovered=false;
        for _ in 0..MAX_END_SILENCE {
            if let Some(Segment::Utterance(_))=vad.feed([0; FRAME]) { recovered=true; }
        }
        assert!(recovered);
    }
}

#[cfg(test)]
#[test]
fn custom_shortcuts_and_history_are_read_only(){
    use crate::VoiceStatusQuery::*;
    let mut p=VoicePrefs::default(); p.wake_word="puffco".into();
    for (word,target) in [("power report","battery"),("purple haze","slot two"),("my score","best session this week")]{
        assert!(VoicePrefs::valid_alias(word,target));
        p.aliases.insert(word.into(),target.into());
        assert!(matches!(local_intent(&format!("Puffco {word}"),&p),LocalIntent::Ui(_)));
        assert_eq!(local_intent(word,&p),LocalIntent::NoWake);
    }
    for (phrase,q) in [("what was my best session this week",WeekBest),("what profile was that",PreviousProfile)]{
        assert_eq!(local_intent(&format!("Puffco, {phrase}?"),&p),LocalIntent::Ui(VoiceCommand::ReadStatus(q)));
    }
    assert!(!VoicePrefs::valid_alias("stop","battery"));
    assert!(!VoicePrefs::valid_alias("power report","start"));
}

#[cfg(test)]
mod hands_free_tests {
    use super::*;

    #[test]
    fn recovery_words_cannot_be_shadowed_by_a_legacy_alias() {
        let mut prefs = VoicePrefs::default();
        prefs.wake_word = "puffco".into();
        assert!(!VoicePrefs::valid_alias("pause hands free", "battery"));
        assert!(!VoicePrefs::valid_alias("resume hands free", "temperature"));
        assert_eq!(crate::command_label(&VoiceCommand::HandsFree(crate::HandsFree::Pause)), "Pause Hands-Free");
        prefs.aliases.insert("pause hands free".into(), "battery".into());
        prefs.aliases.insert("resume hands free".into(), "temperature".into());
        assert!(VoicePrefs::valid_alias("read this screen", "battery"));
        prefs.aliases.insert("read this screen".into(), "battery".into());
        assert_eq!(local_intent("Puffco pause hands free", &prefs), LocalIntent::Ui(VoiceCommand::HandsFree(crate::HandsFree::Pause)));
        assert_eq!(local_intent("Puffco resume hands free", &prefs), LocalIntent::Ui(VoiceCommand::HandsFree(crate::HandsFree::Resume)));
        assert!(matches!(local_intent("Puffco read this screen", &prefs), LocalIntent::Ui(VoiceCommand::ReadStatus(crate::VoiceStatusQuery::Battery))));
    }

    #[test]
    fn navigation_and_help_are_wake_scoped_ui_only() {
        let mut prefs = VoicePrefs::default();
        prefs.wake_enabled = true;
        prefs.wake_word = "puffco".into();
        for phrase in [
            "what can I say", "where am I", "read this page", "repeat that",
            "page eight", "next page", "previous page", "go back", "scroll down",
            "scroll up", "scroll to top", "scroll to bottom", "open hands free",
            "open local AI", "open spoken replies", "open connection diagnostics", "hands-free help",
            "read this screen", "open hands-free settings", "find setting gpu",
            "pause hands free", "resume hands free", "cancel", "show numbers",
        ] {
            assert!(matches!(local_intent(&format!("Puffco, {phrase}."), &prefs),
                LocalIntent::Ui(VoiceCommand::HandsFree(_))), "{phrase}");
            assert!(!matches!(local_intent(phrase, &prefs), LocalIntent::Ui(_)), "{phrase}");
        }
        for phrase in ["page nine", "not page two", "scroll down or start", "go back and confirm start",
            "page 1 then start", "find setting start session", "find setting GPU then heat"] {
            assert!(!matches!(local_intent(&format!("Puffco, {phrase}."), &prefs),
                LocalIntent::Ui(VoiceCommand::HandsFree(_))), "{phrase}");
        }
        assert_eq!(local_intent("Puffco, stop session", &prefs), LocalIntent::PhysicalReview(VoiceCommand::StopSession));
    }
}
