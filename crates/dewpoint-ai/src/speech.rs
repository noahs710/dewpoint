//! Whisper.cpp transcription (ears) and PCM16 WAV encoding helpers.

use crate::{catalog, store};
use crate::catalog::SpeechModel;
use std::borrow::Cow;
use std::io::{Read, Write};
use std::path::Path;
use std::process::Command;
use std::time::Duration;

const TRANSCRIBE_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_WAV_BYTES: usize = 32 * 1024 * 1024;
const MAX_WAV_SECONDS: usize = 60;
/// Domain vocabulary only (no example commands to imitate). Distinct
/// development terms help avoid turning genuine dev/developer speech into
/// the device's similar-sounding vocabulary. Compared on synthetic Windows
/// TTS fixtures; real speech remains unverified and is not command evidence.
const INITIAL_PROMPT: &str = "Dewpoint is the companion app for Puffco Peak Pro, Puffco Proxy, and CARTA. A dab, dabs, dabbing, a sesh, a session, heat profiles, mood lights, HUD, Bluetooth. Developer, dev tools.";

/// Optional vocabulary hint for an explicitly resolved custom wake phrase.
/// The independent voice parser remains the only wake/command authority.
/// Never accept punctuation, control characters, unbounded text, or command
/// examples in the model prompt. Invalid hints leave the verified default
/// transcription route available rather than guessing a different wake phrase.
pub fn prompt_for_wake(wake: Option<&str>) -> Cow<'static, str> {
    let Some(wake) = wake.filter(|text| (2..=40).contains(&text.len())
        && text.bytes().all(|b|b.is_ascii_alphabetic() || b == b' ')) else {
        return Cow::Borrowed(INITIAL_PROMPT);
    };
    let words = wake.split_ascii_whitespace().map(str::to_ascii_lowercase).collect::<Vec<_>>();
    if words.is_empty() || words.len()>4 || words.join(" ").len()<2
        || words.iter().any(|w| matches!(w.as_str(),
            "start"|"stop"|"boost"|"open"|"close"|"move"|"set"|"select"|"run"|"heat"|
            "turn"|"scan"|"disconnect"|"sleep"|"power"|"mute"|"unmute"|"reset"|
            "add"|"increase"|"decrease"|"show"|"launch"|"begin"|"abort"|"resume"|"cancel"|"execute"))
    {
        return Cow::Borrowed(INITIAL_PROMPT);
    }
    // The ordinary family names are already in the baseline vocabulary.
    if words.len()==1 && matches!(words[0].as_str(),"puffco"|"carta"|"dewpoint") {
        return Cow::Borrowed(INITIAL_PROMPT);
    }
    let title = words.iter().map(|word| {
        let mut canonical=word.clone();
        canonical[0..1].make_ascii_uppercase();
        canonical
    }).collect::<Vec<_>>().join(" ");
    // Keep the name in an early natural vocabulary sentence. Trailing
    // "Wake phrase: ..." hints were observed to delete leading wake words
    // from Tiny's transcript (including unrelated driver terms).
    let mut prompt = format!("Dewpoint and {title} are names. ");
    // Counter the observed Jarvis/drivers confusion without introducing a
    // fuzzy recognition or promoting actual driver speech to the custom wake.
    if words.iter().any(|word|word == "jarvis") {
        prompt.push_str("Driver, drivers. ");
    }
    prompt.push_str(INITIAL_PROMPT);
    Cow::Owned(prompt)
}

/// Bias Whisper toward saved profile names and harmless shortcut nouns.
/// Only short ASCII alphabetic words are included; action verbs and command
/// examples are dropped so vocabulary never becomes a command instruction.
pub fn vocabulary_hint<'a>(terms: impl IntoIterator<Item = &'a str>) -> String {
    let mut words = Vec::new();
    for raw in terms {
        for word in raw.split(|ch: char| !ch.is_ascii_alphabetic()) {
            let word = word.to_ascii_lowercase();
            if !(2..=16).contains(&word.len())
                || matches!(word.as_str(),
                    "start"|"stop"|"boost"|"open"|"close"|"move"|"set"|"select"|"run"|"heat"|
                    "turn"|"scan"|"disconnect"|"sleep"|"power"|"mute"|"unmute"|"reset"|
                    "add"|"increase"|"decrease"|"show"|"launch"|"begin"|"abort"|"resume"|
                    "cancel"|"confirm"|"never"|"not"|"no"|"dab"|"session"|"sesh"|"delete"|
                    "save"|"create"|"edit"|"clear"|"remove"|"write"|"execute")
                || words.contains(&word)
            {
                continue;
            }
            words.push(word);
            if words.len() == 10 {
                return words.join(" ");
            }
        }
    }
    words.join(" ")
}

/// Wake hint plus a bounded vocabulary list. The parser still decides whether
/// any transcript is addressed or can change the device.
pub fn prompt_for_wake_and_vocabulary(wake: Option<&str>, vocabulary: &str) -> Cow<'static, str> {
    let clean = vocabulary_hint([vocabulary]);
    if clean.is_empty() {
        return prompt_for_wake(wake);
    }
    let base = prompt_for_wake(wake);
    Cow::Owned(format!("Saved profile words: {clean}. {base}"))
}

fn thread_budget(available: usize, physical: Option<usize>) -> usize {
    available.min(physical.unwrap_or(4)).clamp(1, 8)
}

/// Query processor-core records, not logical SMT threads. Fall back conservatively
/// when topology isn't available; never exceed the process's available parallelism.
#[cfg(windows)]
fn physical_cores() -> Option<usize> {
    use std::ffi::c_void;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetLogicalProcessorInformationEx(relation: i32, buffer: *mut c_void, size: *mut u32) -> i32;
    }
    let mut size = 0u32;
    // SAFETY: null buffer is the documented size query; size pointer remains writable.
    unsafe { GetLogicalProcessorInformationEx(0, std::ptr::null_mut(), &mut size) };
    if size < 8 || size > 256 * 1024 { return None; }
    let mut aligned = vec![0u64; (size as usize).div_ceil(8)];
    // SAFETY: correctly aligned, writable buffer has at least size bytes. API reports new size
    // rather than overflowing if processor topology changes between calls.
    let ok = unsafe { GetLogicalProcessorInformationEx(0, aligned.as_mut_ptr().cast(), &mut size) };
    if ok == 0 || size as usize > aligned.len() * 8 { return None; }
    // SAFETY: initialized backing words; slice byte length is within the allocation.
    let bytes = unsafe { std::slice::from_raw_parts(aligned.as_ptr().cast::<u8>(), size as usize) };
    count_core_records(bytes)
}
#[cfg(not(windows))]
fn physical_cores() -> Option<usize> { None }

fn count_core_records(mut bytes: &[u8]) -> Option<usize> {
    let mut count = 0usize;
    while !bytes.is_empty() {
        if bytes.len() < 8 { return None; }
        let relation = u32::from_le_bytes(bytes[..4].try_into().ok()?);
        let size = u32::from_le_bytes(bytes[4..8].try_into().ok()?) as usize;
        if relation != 0 || size < 8 || size > bytes.len() { return None; }
        bytes = &bytes[size..];
        count += 1;
    }
    (count > 0).then_some(count)
}

pub fn whisper_threads() -> usize {
    thread_budget(std::thread::available_parallelism().map_or(1, |n| n.get()), physical_cores())
}

/// Keep the resident and offline CLI decoder on the same bounded search width.
/// Tiny's synthetic fast-speech fixture improved at width 8 with the unchanged
/// prompt and no regressions in sampled contrast/negation phrases. Base and
/// Small have not been evaluated with a wider beam; preserve their default 5.
pub const fn whisper_beam_width(model: SpeechModel) -> usize {
    match model {
        SpeechModel::TinyFast => 8,
        SpeechModel::BaseBalanced | SpeechModel::SmallAccuracy => 5,
    }
}

pub fn transcribe_wav(wav: &Path) -> Result<String, String> {
    transcribe_wav_in(&store::ai_dir(), wav)
}
pub fn transcribe_wav_in(dir: &Path, wav: &Path) -> Result<String, String> {
    transcribe_wav_cancellable_in(dir, wav, &|| false)
}

/// Explicit local WAV transcription. Never performs capture, command dispatch, network
/// access or installation. Only the selected pinned local English tier is admitted.
pub fn transcribe_wav_cancellable_in(dir: &Path, wav: &Path, cancel: &dyn Fn() -> bool) -> Result<String, String> {
    if cancel() { return Err("Local speech request cancelled.".into()); }
    let model = require_speech(dir)?;
    transcribe_selected(wav, cancel, |snapshot, cancel| run_local_decoder(dir, model, snapshot, None, cancel))
}

/// Future explicit owned audio capture can feed bounded PCM directly, without
/// creating a user-visible recording or routing a transcript into commands.
pub fn transcribe_pcm_cancellable_in(dir: &Path, samples: &[i16], rate: u32, cancel: &dyn Fn() -> bool) -> Result<String, String> {
    if cancel() { return Err("Local speech request cancelled.".into()); }
    let model = require_speech(dir)?;
    transcribe_admitted_pcm(dir, model, samples, rate, None, cancel)
}

/// Live voice pins its explicit initial speech model; reject any newly selected
/// tier rather than reloading a potentially different path during inference.
pub fn transcribe_pcm_for_model_cancellable_in(
    dir: &Path, expected: SpeechModel, samples: &[i16], rate: u32, cancel: &dyn Fn() -> bool,
) -> Result<String, String> {
    transcribe_pcm_for_model_with_wake_cancellable_in(dir, expected, samples, rate, None, cancel)
}

/// Same pinned local model admission with the current resolved recognizer's
/// optional vocabulary hint. The returned text is still untrusted speech;
/// this function neither authorizes nor dispatches a command.
pub fn transcribe_pcm_for_model_with_wake_cancellable_in(
    dir: &Path, expected: SpeechModel, samples: &[i16], rate: u32, wake: Option<&str>, cancel: &dyn Fn() -> bool,
) -> Result<String, String> {
    if cancel() { return Err("Local speech request cancelled.".into()); }
    let model = require_speech(dir)?;
    if model != expected { return Err("Local speech tier changed. Stop and restart local voice to select the new tier.".into()); }
    transcribe_admitted_pcm(dir, expected, samples, rate, wake, cancel)
}

fn transcribe_admitted_pcm(
    dir: &Path, model: SpeechModel, samples: &[i16], rate: u32, wake: Option<&str>, cancel: &dyn Fn() -> bool,
) -> Result<String, String> {
    if cancel() { return Err("Local speech request cancelled.".into()); }
    if !(8_000..=96_000).contains(&rate) || samples.is_empty() || samples.len() > rate as usize * MAX_WAV_SECONDS {
        return Err("PCM must contain non-empty mono audio up to 60 seconds at 8-96 kHz.".into());
    }
    let bytes = encode_wav_i16(samples, rate);
    decode_validated(&bytes, cancel, |snapshot, cancel| run_local_decoder(dir, model, snapshot, wake, cancel))
}
fn require_speech(dir: &Path) -> Result<SpeechModel, String> {
    let status = store::status_in(dir);
    if status.feature_available(store::Feature::Speech) { Ok(status.speech_model) }
    else { Err("Enable local speech and install its verified components first.".into()) }
}
fn local_decoder_command(dir: &Path, model: SpeechModel, snapshot: &Path, threads: usize, wake: Option<&str>) -> Result<Command, String> {
    let dir = std::path::absolute(dir).map_err(|_| "Local speech directory unavailable.")?;
    let snapshot = std::path::absolute(snapshot).map_err(|_| "Selected audio path unavailable.")?;
    let cli = catalog::whisper_cli(&dir);
    let model_path = dir.join(model.model_dest());
    let root = cli.parent().ok_or("Local speech runtime directory unavailable.")?;
    let mut command = Command::new(&cli);
    let prompt=prompt_for_wake(wake);
    // The pinned b5907 CLI actually supports these switches. Do not let a
    // parent process override decoder selection or access other backends.
    command.current_dir(root)
        .env_remove("GGML_BACKEND_PATH")
        .env_remove("WHISPER_ARG_DEVICE")
        .env_remove("WHISPER_COMMON_MINIAUDIO_SKIP")
        .arg("-m").arg(&model_path).arg("-f").arg(snapshot)
        .arg("-nt").arg("-np").arg("-ng")
        .arg("-t").arg(threads.clamp(1, 8).to_string()).arg("-l").arg("en")
        .arg("-bs").arg(whisper_beam_width(model).to_string())
        .arg("--prompt").arg(prompt.as_ref());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    Ok(command)
}

fn run_local_decoder(dir: &Path, model: SpeechModel, snapshot: &Path, wake: Option<&str>, cancel: &dyn Fn() -> bool) -> Result<String, String> {
    if cancel() { return Err("Local speech request cancelled.".into()); }
    let mut command = local_decoder_command(dir, model, snapshot, whisper_threads(), wake)?;
    crate::process::run(&mut command, TRANSCRIBE_TIMEOUT, cancel)
}

struct WavSnapshot {
    path: std::path::PathBuf,
    folder: std::path::PathBuf,
}
impl Drop for WavSnapshot {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
        let _ = std::fs::remove_dir(&self.folder);
    }
}
impl WavSnapshot {
    fn new(bytes: &[u8]) -> Result<Self, String> {
        static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let nonce = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let time = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
            .map_err(|e| e.to_string())?.as_nanos();
        let folder = std::env::temp_dir().join(format!("dewpoint-wav-{}-{time}-{nonce}", std::process::id()));
        std::fs::create_dir(&folder).map_err(|e| format!("Cannot stage WAV: {e}"))?;
        let snapshot = Self { path: folder.join("selected.wav"), folder };
        let mut file = std::fs::OpenOptions::new().write(true).create_new(true)
            .open(&snapshot.path).map_err(|e| format!("Cannot stage WAV: {e}"))?;
        file.write_all(bytes).map_err(|e| format!("Cannot stage WAV: {e}"))?;
        drop(file);
        Ok(snapshot)
    }
}

fn transcribe_selected(
    wav: &Path, cancel: &dyn Fn() -> bool,
    decode: impl FnOnce(&Path, &dyn Fn() -> bool) -> Result<String, String>,
) -> Result<String, String> {
    if cancel() { return Err("Local speech request cancelled.".into()); }
    if !wav.extension().and_then(|x| x.to_str()).is_some_and(|x| x.eq_ignore_ascii_case("wav")) {
        return Err("Choose a PCM16 mono/stereo WAV file.".into());
    }
    let source = std::fs::File::open(wav).map_err(|e| format!("Cannot open WAV: {e}"))?;
    let meta = source.metadata().map_err(|e| format!("Cannot inspect WAV: {e}"))?;
    if !meta.is_file() || meta.len() > MAX_WAV_BYTES as u64 {
        return Err("WAV must be a local regular file no larger than 32 MiB.".into());
    }
    let mut bytes = Vec::new();
    source.take((MAX_WAV_BYTES + 1) as u64).read_to_end(&mut bytes)
        .map_err(|e| format!("Cannot read WAV: {e}"))?;
    decode_validated(&bytes, cancel, decode)
}

fn decode_validated(
    bytes: &[u8], cancel: &dyn Fn() -> bool,
    decode: impl FnOnce(&Path, &dyn Fn() -> bool) -> Result<String, String>,
) -> Result<String, String> {
    let payload = wav_payload(bytes)?;
    if cancel() { return Err("Local speech request cancelled.".into()); }
    // Exact DC-flat audio (including non-zero offsets and stereo channels with
    // distinct constant offsets) has no time-varying speech. Do not ask a
    // prompted recognizer to guess. No amplitude gate discards quiet speech.
    if payload.is_dc_flat() { return Ok(String::new()); }
    if cancel() { return Err("Local speech request cancelled.".into()); }
    // Decode exactly the validated bytes, not a user path that can change meanwhile.
    // The copy is temporary and removed on completion, failure or cancellation.
    let staged = WavSnapshot::new(bytes)?;
    let raw = decode(&staged.path, cancel)?;
    if cancel() { return Err("Local speech request cancelled.".into()); }
    Ok(clean_transcript(&raw))
}

struct WavPayload<'a> { data: &'a [u8], frame_bytes: usize }
impl WavPayload<'_> {
    fn is_dc_flat(&self) -> bool {
        let first = &self.data[..self.frame_bytes];
        self.data.chunks_exact(self.frame_bytes).all(|frame| frame == first)
    }
}

/// Validate bounded RIFF chunks and PCM layout before letting the native decoder read them.
fn wav_payload(bytes: &[u8]) -> Result<WavPayload<'_>, String> {
    if bytes.len() > MAX_WAV_BYTES || bytes.len() < 12 || &bytes[..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err("Not a bounded RIFF/WAVE file.".into());
    }
    let riff = u32::from_le_bytes(bytes[4..8].try_into().unwrap()) as usize;
    if riff.checked_add(8) != Some(bytes.len()) {
        return Err("WAV RIFF size does not match the file.".into());
    }
    let mut pos = 12usize;
    let mut layout = None;
    let mut data = None;
    while pos < bytes.len() {
        if bytes.len() - pos < 8 { return Err("Truncated WAV chunk header.".into()); }
        let tag = &bytes[pos..pos+4];
        let n = u32::from_le_bytes(bytes[pos+4..pos+8].try_into().unwrap()) as usize;
        let end = pos.checked_add(8).and_then(|base| base.checked_add(n)).filter(|&end| end <= bytes.len())
            .ok_or("Truncated WAV chunk.")?;
        let body = &bytes[pos+8..end];
        if tag == b"fmt " {
            if layout.is_some() || n < 16 { return Err("Invalid WAV format chunk.".into()); }
            let format = u16::from_le_bytes(body[..2].try_into().unwrap());
            let channels = u16::from_le_bytes(body[2..4].try_into().unwrap());
            let rate = u32::from_le_bytes(body[4..8].try_into().unwrap());
            let byte_rate = u32::from_le_bytes(body[8..12].try_into().unwrap());
            let block = u16::from_le_bytes(body[12..14].try_into().unwrap());
            let bits = u16::from_le_bytes(body[14..16].try_into().unwrap());
            if format != 1 || !matches!(channels, 1 | 2) || !(8_000..=96_000).contains(&rate)
                || bits != 16 || block != 2 * channels || byte_rate != rate * u32::from(block) {
                return Err("Choose PCM16 mono/stereo WAV at 8–96 kHz.".into());
            }
            layout = Some((rate as usize, block as usize));
        }
        if tag == b"data" {
            if data.is_some() { return Err("WAV must contain one audio data chunk.".into()); }
            let (rate, block) = layout.ok_or("WAV data precedes format.")?;
            if n == 0 || n % block != 0 || n / block > rate * MAX_WAV_SECONDS {
                return Err("WAV must contain non-empty audio up to 60 seconds.".into());
            }
            data = Some(WavPayload { data: body, frame_bytes: block });
        }
        pos = end.checked_add(n % 2).filter(|&p| p <= bytes.len()).ok_or("Missing WAV padding.")?;
    }
    data.ok_or("WAV audio data missing.".into())
}


fn whisper_timestamp(text: &str) -> bool {
    let b = text.as_bytes();
    b.len() == 12 && b[2] == b':' && b[5] == b':' && b[8] == b'.'
        && b.iter().enumerate().all(|(i, v)| matches!(i, 2 | 5 | 8) || v.is_ascii_digit())
}

fn strip_timestamp(line: &str) -> &str {
    if let Some((prefix, suffix)) = line.strip_prefix('[').and_then(|s| s.split_once(']'))
        && let Some((from, to)) = prefix.split_once(" --> ")
        && whisper_timestamp(from) && whisper_timestamp(to)
    { suffix.trim_start() } else { line }
}

fn strip_noise_prefix(mut line: &str) -> &str {
    const MARKERS: &[&str] = &["[BLANK_AUDIO]", "[SILENCE]", "[NO SPEECH]", "[MUSIC]", "[INAUDIBLE]",
        "(SILENCE)", "(MUSIC)", "(INAUDIBLE)"];
    // Only exact recognized non-speech annotations at the front, separated
    // from any words. Unknown square brackets or parentheses remain visible.
    while let Some(rest) = MARKERS.iter().find_map(|mark| {
        let head = line.get(..mark.len())?;
        if !head.eq_ignore_ascii_case(mark) { return None; }
        let rest = line.get(mark.len()..)?;
        if rest.is_empty() || rest.starts_with(char::is_whitespace) { Some(rest.trim_start()) } else { None }
    }) { line = rest; }
    line
}

pub fn clean_transcript(raw: &str) -> String {
    let mut parts = Vec::new();
    for line in raw.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with("read_audio_data:") { continue; }
        let line = strip_noise_prefix(strip_timestamp(line));
        if !line.is_empty() { parts.push(line); }
    }
    // Preserve the original words, punctuation and signs. A leading minus is
    // not a speaker marker: stripping it can change the user's meaning.
    parts.join(" ").split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn encode_wav_i16(samples: &[i16], sample_rate: u32) -> Vec<u8> {
    let data_len = (samples.len() * 2) as u32;
    let mut out = Vec::with_capacity(44 + data_len as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len).to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&sample_rate.to_le_bytes());
    out.extend_from_slice(&(sample_rate * 2).to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    for sample in samples {
        out.extend_from_slice(&sample.to_le_bytes());
    }
    out
}

pub fn write_wav_i16(path: &Path, samples: &[i16], sample_rate: u32) -> std::io::Result<()> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)?;
    }
    let mut file = std::fs::File::create(path)?;
    file.write_all(&encode_wav_i16(samples, sample_rate))?;
    file.flush()
}

pub fn read_wav_i16(bytes: &[u8]) -> Result<(Vec<i16>, u32), String> {
    if bytes.len() < 12 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err("not a RIFF/WAVE file".to_owned());
    }
    let mut pos = 12usize;
    let mut sample_rate = 0u32;
    let mut channels = 0u16;
    let mut bits = 0u16;
    let mut format = 0u16;
    while pos + 8 <= bytes.len() {
        let id = &bytes[pos..pos + 4];
        let len = u32::from_le_bytes(bytes[pos + 4..pos + 8].try_into().unwrap()) as usize;
        let body_start = pos + 8;
        let body_end = body_start.saturating_add(len).min(bytes.len());
        let body = &bytes[body_start..body_end];
        if id == b"fmt " {
            if body.len() < 16 {
                return Err("fmt chunk too short".to_owned());
            }
            format = u16::from_le_bytes([body[0], body[1]]);
            channels = u16::from_le_bytes([body[2], body[3]]);
            sample_rate = u32::from_le_bytes([body[4], body[5], body[6], body[7]]);
            bits = u16::from_le_bytes([body[14], body[15]]);
        } else if id == b"data" {
            if format != 1 || channels != 1 || bits != 16 {
                return Err(format!("unsupported WAV layout (format={format}, channels={channels}, bits={bits})"));
            }
            let samples = body
                .chunks_exact(2)
                .map(|c| i16::from_le_bytes([c[0], c[1]]))
                .collect();
            return Ok((samples, sample_rate));
        }
        pos = body_start + len + (len & 1);
    }
    Err("WAV has no data chunk".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wav_header_is_valid_and_roundtrips() {
        let samples: Vec<i16> = (0..320).map(|i| ((i * 37) % 2000 - 1000) as i16).collect();
        let wav = encode_wav_i16(&samples, 16_000);
        assert_eq!(&wav[0..4], b"RIFF");
        assert_eq!(u32::from_le_bytes(wav[4..8].try_into().unwrap()) as usize, wav.len() - 8);
        assert_eq!(&wav[8..12], b"WAVE");
        assert_eq!(&wav[12..16], b"fmt ");
        assert_eq!(u16::from_le_bytes(wav[20..22].try_into().unwrap()), 1);
        assert_eq!(u16::from_le_bytes(wav[22..24].try_into().unwrap()), 1);
        assert_eq!(u32::from_le_bytes(wav[24..28].try_into().unwrap()), 16_000);
        assert_eq!(u32::from_le_bytes(wav[28..32].try_into().unwrap()), 32_000);
        assert_eq!(u16::from_le_bytes(wav[32..34].try_into().unwrap()), 2);
        assert_eq!(u16::from_le_bytes(wav[34..36].try_into().unwrap()), 16);
        assert_eq!(&wav[36..40], b"data");
        assert_eq!(u32::from_le_bytes(wav[40..44].try_into().unwrap()) as usize, samples.len() * 2);
        let (decoded, rate) = read_wav_i16(&wav).unwrap();
        assert_eq!(decoded, samples);
        assert_eq!(rate, 16_000);
    }

    #[test]
    fn transcript_cleanup_strips_noise_markers() {
        assert_eq!(clean_transcript("  Move the HUD 2 pixels left.  \n[BLANK_AUDIO]\n"), "Move the HUD 2 pixels left.");
        assert_eq!(clean_transcript("[00:00:00.000 --> 00:00:01.000]   hello   world\n"), "hello world");
        assert_eq!(clean_transcript("[00:00:01.000 --> 00:00:02.500] [BLANK_AUDIO] -20 pixels.\n"), "-20 pixels.");
        assert_eq!(clean_transcript("(quietly) Please open Appearance.\n[unverified] Text"), "(quietly) Please open Appearance. [unverified] Text");
        assert_eq!(clean_transcript("[MUSIC] (silence)"), "");
        assert_eq!(clean_transcript("-20 pixels\n-5 degrees"), "-20 pixels -5 degrees");
        assert_eq!(clean_transcript("read_audio_data: reading audio data from 'x.wav' ...\n Start a dab.\n"), "Start a dab.");
        assert_eq!(clean_transcript(""), "");
    }

    #[test]
    fn rejects_non_wav_input() {
        assert!(read_wav_i16(b"nope").is_err());
    }
}

#[cfg(test)]
mod selected_wav_tests {
    use super::*;
    #[test]
    fn topology_caps_threads_without_using_smt_as_physical_cores() {
        assert_eq!(thread_budget(16, Some(8)), 8);
        assert_eq!(thread_budget(4, Some(2)), 2);
        assert_eq!(thread_budget(2, Some(8)), 2);
        assert_eq!(thread_budget(16, None), 4);
        let record = [0, 0, 0, 0, 8, 0, 0, 0];
        let mut records = record.to_vec();
        records.extend_from_slice(&record);
        assert_eq!(count_core_records(&records), Some(2));
        assert_eq!(count_core_records(&records[..9]), None);
    }
    #[test]
    fn validates_data_length_format_and_duration() {
        let mut wav = encode_wav_i16(&[12, -12, 33], 16_000);
        assert_eq!(wav_payload(&wav).unwrap().data.len(), 6);
        wav.pop();
        assert!(wav_payload(&wav).is_err());
        let long = encode_wav_i16(&vec![1; 16_000 * 61], 16_000);
        assert!(wav_payload(&long).is_err());
    }
    #[test]
    fn fake_decoder_only_receives_valid_snapshot_and_cleanup_occurs() {
        let input = encode_wav_i16(&[12, -12, 33], 16_000);
        let source = WavSnapshot::new(&input).unwrap();
        let seen = std::cell::RefCell::new(None);
        let result = transcribe_selected(&source.path, &|| false, |path, _| {
            assert_ne!(path, source.path);
            assert_eq!(std::fs::read(path).unwrap(), input);
            *seen.borrow_mut() = Some(path.to_owned());
            Ok("Dewpoint, open settings.".to_owned())
        }).unwrap();
        assert_eq!(result, "Dewpoint, open settings.");
        assert!(!seen.into_inner().unwrap().exists());
    }
    #[test]
    fn direct_pcm_fixture_shares_validation_and_cleanup() {
        let bytes = encode_wav_i16(&[1, -2, 3], 16_000);
        let seen = std::cell::RefCell::new(None);
        assert_eq!(decode_validated(&bytes, &|| false, |path, _| {
            assert_eq!(std::fs::read(path).unwrap(), bytes);
            *seen.borrow_mut() = Some(path.to_owned());
            Ok("raw text".into())
        }).unwrap(), "raw text");
        assert!(!seen.into_inner().unwrap().exists());
    }
    #[test]
    fn constant_offsets_are_silent_but_a_single_quiet_change_is_not() {
        let flat = encode_wav_i16(&[123; 320], 16_000);
        assert_eq!(decode_validated(&flat, &|| false, |_, _| panic!("DC offset decoded")).unwrap(), "");
        let mut quiet = vec![123; 320];
        quiet[160] = 124;
        let quiet = encode_wav_i16(&quiet, 16_000);
        assert_eq!(decode_validated(&quiet, &|| false, |_, _| Ok("quiet original".into())).unwrap(), "quiet original");

        // Encode two constant but unequal channels in a valid stereo frame;
        // a byte-wise zero gate would send this silent recording to Whisper.
        let mut stereo = encode_wav_i16(&[123, -456, 123, -456], 16_000);
        stereo[22..24].copy_from_slice(&2u16.to_le_bytes());
        stereo[28..32].copy_from_slice(&64_000u32.to_le_bytes());
        stereo[32..34].copy_from_slice(&4u16.to_le_bytes());
        assert_eq!(decode_validated(&stereo, &|| false, |_, _| panic!("stereo DC offset decoded")).unwrap(), "");
    }

    #[test]
    fn decoder_uses_english_cpu_and_owned_runtime_paths() {
        let cmd = local_decoder_command(Path::new("synthetic-ai"), SpeechModel::BaseBalanced, Path::new("selected.wav"), 99, None).unwrap();
        assert!(Path::new(cmd.get_program()).is_absolute());
        assert!(cmd.get_current_dir().unwrap().is_absolute());
        let args = cmd.get_args().map(|x| x.to_string_lossy().into_owned()).collect::<Vec<_>>();
        assert!(args.windows(2).any(|a| a[0] == "-l" && a[1] == "en"));
        assert!(args.windows(2).any(|a| a[0] == "-m" && Path::new(&a[1]).ends_with(SpeechModel::BaseBalanced.model_dest())));
        assert!(!args.iter().any(|a| a.contains("ggml-tiny")));
        assert!(args.windows(2).any(|a| a[0] == "-t" && a[1] == "8"));
        assert!(args.windows(2).any(|a| a[0] == "-bs" && a[1] == "5"));
        assert!(args.iter().any(|a| a == "-ng"));
        assert!(args.iter().any(|a| a == "-nt"));
        assert!(args.windows(2).any(|a| a[0] == "--prompt" && a[1] == INITIAL_PROMPT));
        assert!(cmd.get_envs().any(|(k, v)| k == "WHISPER_COMMON_MINIAUDIO_SKIP" && v.is_none()));
        assert!(cmd.get_envs().any(|(k, v)| k == "GGML_BACKEND_PATH" && v.is_none()));
    }

    #[test]
    fn only_tiny_uses_wider_search_in_bounded_cli_tier_selection() {
        for (model, expected) in [(SpeechModel::TinyFast, 8), (SpeechModel::BaseBalanced, 5),
                                  (SpeechModel::SmallAccuracy, 5)] {
            assert_eq!(whisper_beam_width(model), expected);
            let cmd = local_decoder_command(Path::new("synthetic-ai"), model,
                Path::new("selected.wav"), 4, Some("Puffco")).unwrap();
            let args = cmd.get_args().map(|x| x.to_string_lossy().into_owned()).collect::<Vec<_>>();
            let value = expected.to_string();
            assert_eq!(args.iter().filter(|x| x.as_str() == "-bs").count(), 1);
            assert!(args.windows(2).any(|a| a[0] == "-bs" && a[1] == value));
            assert!(args.windows(2).any(|a| a[0] == "--prompt" && a[1] == INITIAL_PROMPT));
        }
    }

    #[test]
    fn speech_prompt_has_bounded_domain_nouns_without_imitation_commands() {
        let words = INITIAL_PROMPT.split(|ch:char| !ch.is_ascii_alphabetic())
            .filter(|word| !word.is_empty()).collect::<Vec<_>>();
        for term in ["Dewpoint","Puffco","Peak","Proxy","CARTA","dab","dabs","dabbing","sesh","session","HUD","Bluetooth","Developer","dev","tools"] {
            assert!(words.contains(&term), "domain vocabulary missing: {term}");
        }
        assert!(INITIAL_PROMPT.len() <= 200);
        // Keep the prompt as vocabulary, not an example heater command that
        // could prime an unaddressed or ambiguous transcript to copy it.
        assert!(!words.iter().any(|w| ["start","stop","boost"].contains(w)));
    }

    #[test]
    fn custom_wake_is_bounded_vocabulary_only_and_one_decoder_argument() {
        for wake in [None,Some("Puffco"),Some("CARTA"),Some("dewpoint"),
            Some("J"),Some(""),Some("Jarvis\nstart dab"),Some("Jarvis --prompt"),
            Some("Jarvis 123"),Some("start dab"),Some("open settings"),
            Some("one two three four five"),Some("abcdefghijklmnopqrstuvwxyz abcdefghijklmno")] {
            assert_eq!(prompt_for_wake(wake).as_ref(),INITIAL_PROMPT,"unexpected hint: {wake:?}");
        }
        let jarvis=format!("Dewpoint and Jarvis are names. Driver, drivers. {INITIAL_PROMPT}");
        assert_eq!(prompt_for_wake(Some("  jarvis  ")).as_ref(),jarvis.as_str());
        let other=format!("Dewpoint and Ada Lovelace are names. {INITIAL_PROMPT}");
        assert_eq!(prompt_for_wake(Some("ADA lovelace")).as_ref(),other.as_str());
        assert!(jarvis.len()<=260);
        let cmd=local_decoder_command(Path::new("synthetic-ai"),SpeechModel::BaseBalanced,
            Path::new("selected.wav"),2,Some("jarvis")).unwrap();
        let args=cmd.get_args().map(|x|x.to_string_lossy()).collect::<Vec<_>>();
        assert_eq!(args.iter().filter(|x|x.as_ref()=="--prompt").count(),1);
        let value=args.windows(2).find(|pair|pair[0]=="--prompt").unwrap();
        assert_eq!(value[1].as_ref(),jarvis.as_str());
        assert!(args.windows(2).any(|p|p[0]=="-t" && p[1]=="2"));
    }

    #[test]
    fn personal_vocabulary_is_bounded_and_never_commands() {
        assert_eq!(
            vocabulary_hint(["Start dab Citrus, Jesse James; 710 stop boost"]),
            "citrus jesse james"
        );
        let prompt = prompt_for_wake_and_vocabulary(Some("Jarvis"), "Citrus Jesse James");
        assert!(prompt.starts_with("Saved profile words: citrus jesse james. Dewpoint and Jarvis are names."));
        assert!(prompt.len() <= 400);
        let many = (0..40).map(|i| format!("name{}", (b'a' + (i % 26) as u8) as char)).collect::<Vec<_>>().join(" ");
        assert_eq!(vocabulary_hint([many.as_str()]).split_whitespace().count(), 10);
        assert_eq!(vocabulary_hint(["Citrus710"]), "citrus");
        for bad in ["start", "stop", "confirm", "cancel", "dab", "session", "sesh", "a"] {
            assert_eq!(vocabulary_hint([bad]), "", "unsafe hint: {bad}");
        }
    }

    #[test]
    fn silence_and_cancel_do_not_invoke_decoder() {
        let source = WavSnapshot::new(&encode_wav_i16(&[0; 320], 16_000)).unwrap();
        let none = transcribe_selected(&source.path, &|| false, |_, _| panic!("silence decoded"));
        assert_eq!(none.unwrap(), "");
        assert!(transcribe_selected(&source.path, &|| true, |_, _| panic!("cancel decoded")).is_err());
    }
}
