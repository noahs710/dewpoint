//! Windows SAPI in-process recognizer backend.
//!
//! Unlike the WinRT `SpeechRecognizer`, which always captures the system default microphone,
//! an in-process SAPI recognizer can bind to any audio input token. That lets the user pick a
//! specific microphone (and avoid virtual/streaming devices that never carry their voice).

use std::ffi::c_void;
use std::sync::Arc;

use windows::core::{w, Interface, GUID, PCWSTR, PWSTR};
use windows::Win32::Foundation::{WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows::Win32::Media::Speech::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::Threading::WaitForSingleObject;

use crate::engine::{Backend, Inner, SessionOutcome, CONTROL_POLL};
use crate::types::VoiceState;
use crate::winrt::grammar_phrases_for;

const CLSID_SPINPROCRECOGNIZER: GUID = GUID::from_u128(0x41b89b6b_9399_11d2_9623_00c04f8ee628);
const CLSID_SPOBJECTTOKENCATEGORY: GUID = GUID::from_u128(0xa910187f_0c7a_45ac_92cc_59edafb77b53);

const ENGINE_SAPI: &str = "Windows Speech (command grammar, shared mic)";
const ENGINE_SAPI_DICTATION: &str = "Windows Speech (dictation, shared mic)";

const HR_ACCESS_DENIED: u32 = 0x8007_0005;

pub use crate::InputDevice;

struct ComGuard {
    uninit: bool,
}

impl ComGuard {
    fn init() -> windows::core::Result<Self> {
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        if hr.is_ok() {
            Ok(ComGuard { uninit: true })
        } else if hr.0 as u32 == 0x8001_0106 {
            // RPC_E_CHANGED_MODE: COM is already initialized on this thread in another mode.
            Ok(ComGuard { uninit: false })
        } else {
            Err(hr.into())
        }
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.uninit {
            unsafe { CoUninitialize() };
        }
    }
}

unsafe fn take_pwstr(pointer: PWSTR) -> String {
    let text = if pointer.0.is_null() {
        String::new()
    } else {
        pointer.to_string().unwrap_or_default()
    };
    if !pointer.0.is_null() {
        unsafe { CoTaskMemFree(Some(pointer.0 as *const c_void)) };
    }
    text
}

fn token_name(token: &ISpObjectToken) -> String {
    for name in [w!(""), w!("Name")] {
        if let Ok(pointer) = unsafe { token.GetStringValue(name) } {
            let text = unsafe { take_pwstr(pointer) };
            if !text.trim().is_empty() {
                return text;
            }
        }
    }
    if let Ok(attributes) = unsafe { token.OpenKey(w!("Attributes")) } {
        if let Ok(name) = unsafe { attributes.GetStringValue(w!("Name")) } {
            let name = unsafe { take_pwstr(name) };
            if !name.trim().is_empty() {
                return name;
            }
        }
    }
    String::new()
}

fn token_id(token: &ISpObjectToken) -> String {
    match unsafe { token.GetId() } {
        Ok(pointer) => unsafe { take_pwstr(pointer) },
        Err(_) => String::new(),
    }
}

fn audio_category() -> windows::core::Result<ISpObjectTokenCategory> {
    let category: ISpObjectTokenCategory = unsafe {
        CoCreateInstance(
            &CLSID_SPOBJECTTOKENCATEGORY,
            None::<&windows::core::IUnknown>,
            CLSCTX_INPROC_SERVER,
        )
    }?;
    unsafe { category.SetId(SPCAT_AUDIOIN, false)? };
    Ok(category)
}

fn default_endpoint_id() -> Option<String> {
    use windows::Win32::Media::Audio::{
        eCapture, eConsole, IMMDeviceEnumerator, MMDeviceEnumerator,
    };
    let enumerator: IMMDeviceEnumerator = unsafe {
        CoCreateInstance(
            &MMDeviceEnumerator,
            None::<&windows::core::IUnknown>,
            CLSCTX_ALL,
        )
    }
    .ok()?;
    let endpoint = unsafe { enumerator.GetDefaultAudioEndpoint(eCapture, eConsole) }.ok()?;
    let id = unsafe { take_pwstr(endpoint.GetId().ok()?) };
    (!id.is_empty()).then_some(id)
}

/// Lists the Windows audio capture endpoints SAPI can open, default first.
pub fn input_devices() -> Vec<InputDevice> {
    let _com = match ComGuard::init() {
        Ok(guard) => guard,
        Err(_) => return Vec::new(),
    };
    let Ok(category) = audio_category() else {
        return Vec::new();
    };
    let Ok(tokens) = (unsafe { category.EnumTokens(PCWSTR::null(), PCWSTR::null()) }) else {
        return Vec::new();
    };
    let default = default_endpoint_id();
    let mut devices = Vec::new();
    let mut index = 0u32;
    loop {
        let Ok(token) = (unsafe { tokens.Item(index) }) else {
            break;
        };
        index += 1;
        let id = token_id(&token);
        if id.is_empty() {
            continue;
        }
        let name = token_name(&token);
        let name = if name.is_empty() {
            "Microphone".to_string()
        } else {
            name
        };
        let endpoint = id.rsplit('\\').next().unwrap_or(&id);
        let is_default = default.as_deref().is_some_and(|default| {
            default
                .to_ascii_lowercase()
                .contains(&endpoint.to_ascii_lowercase())
        });
        devices.push(InputDevice {
            id,
            name,
            is_default,
        });
    }
    devices.sort_by_key(|device| !device.is_default);
    devices
}

fn com_error(error: &windows::core::Error) -> SessionOutcome {
    let code = error.code().0 as u32;
    if code == HR_ACCESS_DENIED {
        SessionOutcome::Failed {
            state: VoiceState::PermissionDenied,
            detail: "Microphone access is blocked. Allow desktop apps to use the microphone in Settings > Privacy & security > Microphone, then retry.".to_string(),
        }
    } else {
        SessionOutcome::Failed {
            state: VoiceState::Error,
            detail: format!(
                "Could not start the selected microphone: {} (0x{code:08X})",
                error.message()
            ),
        }
    }
}

fn grammar_xml(phrases: Vec<String>) -> String {
    let mut xml = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<grammar version=\"1.0\" xml:lang=\"en-US\" root=\"commands\" xmlns=\"http://www.w3.org/2001/06/grammar\" mode=\"voice\">\n<rule id=\"commands\" scope=\"public\">\n<one-of>\n",
    );
    for phrase in phrases {
        xml.push_str("<item>");
        xml.push_str(
            &phrase
                .replace('&', "&amp;")
                .replace('<', "&lt;")
                .replace('>', "&gt;"),
        );
        xml.push_str("</item>\n");
    }
    xml.push_str("</one-of>\n</rule>\n</grammar>\n");
    xml
}

fn write_grammar(wake: &str) -> Result<std::path::PathBuf, std::io::Error> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let path = std::env::temp_dir().join(format!(
        "dewpoint-voice-{}-{stamp}.grxml",
        std::process::id()
    ));
    std::fs::write(&path, grammar_xml(grammar_phrases_for(wake)))?;
    Ok(path)
}

fn event_bit(id: i32) -> u64 {
    // SPFEI(id) = (1 << id) | SPFEI_FLAGCHECK (bits for reserved events 30 and 33).
    (1u64 << id) | (1u64 << 30) | (1u64 << 33)
}

fn event_text(result: &ISpRecoResult) -> String {
    let mut pointer = PWSTR::null();
    match unsafe { result.GetText(u32::MAX, u32::MAX, true, &mut pointer, None) } {
        Ok(()) => unsafe { take_pwstr(pointer) },
        Err(_) => String::new(),
    }
}

fn handle_event(inner: &Inner, event: &SPEVENT) {
    let id = (event._bitfield as u32 & 0xFFFF) as i32;
    if id == SPEI_RECOGNITION.0 || id == SPEI_HYPOTHESIS.0 {
        let pointer = event.lParam.0 as *mut c_void;
        if pointer.is_null() {
            return;
        }
        let result = unsafe { ISpRecoResult::from_raw(pointer) };
        let text = event_text(&result);
        if id == SPEI_RECOGNITION.0 {
            let accepted = unsafe {
                result.GetPhrase().is_ok_and(|phrase| {
                    if phrase.is_null() {
                        return false;
                    }
                    let confidence = (*phrase).Base.Rule.Confidence;
                    CoTaskMemFree(Some(phrase.cast()));
                    confidence >= 0
                })
            };
            if accepted {
                inner.on_result(&text);
            } else {
                inner.on_untrusted_result(&text, "Low or unknown speech confidence; no command executed. Try again.");
            }
        } else {
            inner.on_partial(&text);
        }
    }
}

struct GrammarFile {
    path: std::path::PathBuf,
}

impl Drop for GrammarFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

enum Source {
    Mic(crate::capture::Capture),
    #[cfg(test)]
    Fixture(std::vec::IntoIter<i16>),
}

impl Source {
    fn pump(&mut self, feed: &mut crate::capture::Feed) -> windows::core::Result<bool> {
        match self {
            Self::Mic(mic) => mic.pump(feed),
            #[cfg(test)]
            Self::Fixture(samples) => {
                let mut block = [0; 160];
                for sample in &mut block {
                    *sample = samples.next().unwrap_or(0);
                }
                feed.push(&block);
                Ok(true)
            }
        }
    }
}

pub(crate) struct SapiBackend {
    #[cfg(test)]
    fixture: Option<Vec<i16>>,
    online: bool,
    device_id: Option<String>,
}

impl SapiBackend {
    pub(crate) fn new(online: bool, device_id: Option<String>) -> Self {
        SapiBackend {
            online,
            device_id,
            #[cfg(test)]
            fixture: None,
        }
    }

    fn open_input(&self) -> Result<(Source, String), SessionOutcome> {
        #[cfg(test)]
        if let Some(pcm) = self.fixture.clone() {
            return Ok((Source::Fixture(pcm.into_iter()), "Test audio".into()));
        }
        let device = input_devices().into_iter().find(|d| match &self.device_id {
            Some(id) => d.id.eq_ignore_ascii_case(id),
            None => d.is_default,
        }).ok_or_else(|| SessionOutcome::Failed {
            state: VoiceState::NoMic,
            detail: "Selected microphone is not available. Connect it or choose another input in Settings > Voice.".into(),
        })?;
        Ok((
            Source::Mic(crate::capture::Capture::open(&device.id).map_err(|e| com_error(&e))?),
            device.name,
        ))
    }

    fn run_session(&mut self, inner: &Arc<Inner>) -> Result<SessionOutcome, SessionOutcome> {
        let _com = ComGuard::init().map_err(|error| com_error(&error))?;
        let recognizer: ISpRecognizer = unsafe {
            CoCreateInstance(
                &CLSID_SPINPROCRECOGNIZER,
                None::<&windows::core::IUnknown>,
                CLSCTX_INPROC_SERVER,
            )
        }
        .map_err(|error| com_error(&error))?;

        let recognizers: ISpObjectTokenCategory = unsafe {
            CoCreateInstance(
                &CLSID_SPOBJECTTOKENCATEGORY,
                None::<&windows::core::IUnknown>,
                CLSCTX_INPROC_SERVER,
            )
        }
        .map_err(|error| com_error(&error))?;
        unsafe { recognizers.SetId(SPCAT_RECOGNIZERS, false) }
            .map_err(|error| com_error(&error))?;
        let recognizer_token = unsafe { recognizers.EnumTokens(PCWSTR::null(), PCWSTR::null()) }
            .and_then(|tokens| unsafe { tokens.Item(0) })
            .map_err(|error| SessionOutcome::Failed {
                state: VoiceState::Unsupported,
                detail: format!(
                    "Windows Speech Recognition is not installed: {}",
                    error.message()
                ),
            })?;
        unsafe { recognizer.SetRecognizer(&recognizer_token) }.map_err(|error| {
            SessionOutcome::Failed {
                state: VoiceState::Unsupported,
                detail: format!(
                    "Could not load Windows Speech Recognition: {}",
                    error.message()
                ),
            }
        })?;

        let session_seq = inner.control().seq;
        let feed = crate::capture::Feed::default();
        let stream = feed.stream().map_err(|e| com_error(&e))?;
        let mut producer = feed.clone();
        let online = self.online;
        std::thread::scope(|scope| {
            let (tx, rx) = std::sync::mpsc::channel();
            let worker = scope.spawn(move || -> Result<(), SessionOutcome> {
                let _com = ComGuard::init().map_err(|e| com_error(&e))?;
                let (mut source, name) = self.open_input()?;
                let mut name = Some(name);
                let mut last = std::time::Instant::now();
                let mut check = last;
                let mut silence = last;
                while !producer.closed() && inner.control().seq == session_seq && !inner.is_stopped() && !inner.is_muted() {
                    if source.pump(&mut producer).map_err(|e| com_error(&e))? {
                        last = std::time::Instant::now();
                        if let Some(name) = name.take() { let _ = tx.send(name); }
                        inner.on_level(producer.level);
                        if check.elapsed().as_millis() >= 500 {
                            if producer.signal { silence = std::time::Instant::now(); }
                            match &source {
                                Source::Mic(mic) => inner.input_warning(mic.warning(silence.elapsed().as_secs() >= 2)),
                                #[cfg(test)]
                                Source::Fixture(_) => {}
                            }
                            check = std::time::Instant::now();
                            producer.signal = false;
                        }
                    } else if last.elapsed().as_secs() >= 2 {
                        return Err(SessionOutcome::Failed { state: VoiceState::NoMic, detail: "No audio packets. Reconnect the microphone or choose another input.".into() });
                    }
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
                Ok(())
            });
            let result = rx
                .recv()
                .map_err(|_| SessionOutcome::Muted)
                .and_then(|name| {
                    Self::recognize(inner, &recognizer, stream, &feed, name, session_seq, online)
                });
            feed.close();
            worker.join().map_err(|_| SessionOutcome::Failed {
                state: VoiceState::Error,
                detail: "Audio capture failed.".into(),
            })??;
            result
        })
    }

    fn recognize(
        inner: &Arc<Inner>,
        recognizer: &ISpRecognizer,
        stream: ISpStream,
        feed: &crate::capture::Feed,
        selected_name: String,
        session_seq: u64,
        online: bool,
    ) -> Result<SessionOutcome, SessionOutcome> {
        unsafe { recognizer.SetInput(&stream, false) }.map_err(|e| com_error(&e))?;

        let context = unsafe { recognizer.CreateRecoContext() };
        let context = context.map_err(|error| com_error(&error))?;
        let notify = unsafe { context.SetNotifyWin32Event() };
        notify.map_err(|error| com_error(&error))?;
        let interest = event_bit(SPEI_RECOGNITION.0)
            | event_bit(SPEI_HYPOTHESIS.0)
            | event_bit(SPEI_END_SR_STREAM.0);
        unsafe { context.SetInterest(interest, interest) }.map_err(|error| com_error(&error))?;
        unsafe { context.SetContextState(SPCS_ENABLED) }.map_err(|error| com_error(&error))?;
        let grammar = unsafe { context.CreateGrammar(0) }.map_err(|error| com_error(&error))?;
        let compiled_wake = inner.prefs().wake_word;
        let file = GrammarFile {
            path: write_grammar(&compiled_wake).map_err(|error| SessionOutcome::Failed {
                state: VoiceState::Error,
                detail: format!("Could not prepare the speech grammar: {error}"),
            })?,
        };
        let wide: Vec<u16> = file
            .path
            .to_string_lossy()
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        unsafe { grammar.LoadCmdFromFile(PCWSTR(wide.as_ptr()), SPLO_STATIC) }.map_err(
            |error| SessionOutcome::Failed {
                state: VoiceState::Unsupported,
                detail: format!(
                    "Could not load the speech command grammar: {} (0x{:08X})",
                    error.message(),
                    error.code().0 as u32
                ),
            },
        )?;
        unsafe { grammar.SetRuleState(PCWSTR::null(), std::ptr::null_mut(), SPRS_ACTIVE) }
            .map_err(|error| com_error(&error))?;
        let mut dictating = false;
        let mut dictation_grammar: Option<ISpRecoGrammar> = None;
        if online {
            if let Ok(dict) = unsafe { context.CreateGrammar(1) } {
                if unsafe { dict.LoadDictation(PCWSTR::null(), SPLO_DYNAMIC) }.is_ok()
                    && unsafe { dict.SetDictationState(SPRS_ACTIVE) }.is_ok()
                {
                    dictating = true;
                    dictation_grammar = Some(dict);
                }
            }
        }
        drop(file);

        unsafe { recognizer.SetRecoState(SPRST_ACTIVE) }.map_err(|e| com_error(&e))?;
        let engine = if dictating {
            ENGINE_SAPI_DICTATION
        } else {
            ENGINE_SAPI
        };
        let mode_text = if dictating {
            "Listening with Windows dictation. Free-form commands are on and the microphone is shared with other apps."
        } else {
            "Listening with the on-device command grammar. Free-form dictation is off; fixed command phrases only. The microphone is shared with other apps."
        };
        inner.set_listening(engine, format!("Input: {selected_name}. {mode_text}"));
        let notify = unsafe { context.GetNotifyEventHandle() };
        let mut events = [SPEVENT::default(); 16];
        let outcome = 'session: loop {
            if inner.is_stopped() {
                break SessionOutcome::Stopped;
            }
            if inner.is_muted() {
                break SessionOutcome::Muted;
            }
            if !inner.wake_word_matches(&compiled_wake) {
                break SessionOutcome::Ended;
            }
            if inner.control().seq != session_seq {
                // Mute was toggled during this session (possibly already undone): release and recycle it.
                break SessionOutcome::Muted;
            }
            let waited = if notify.0.is_null() {
                std::thread::sleep(CONTROL_POLL.min(std::time::Duration::from_millis(50)));
                WAIT_OBJECT_0
            } else {
                unsafe { WaitForSingleObject(notify, 50) }
            };
            if waited == WAIT_TIMEOUT {
                continue;
            }
            if waited != WAIT_OBJECT_0 {
                break SessionOutcome::Ended;
            }
            loop {
                let mut fetched = 0u32;
                let ok = unsafe {
                    context.GetEvents(events.len() as u32, events.as_mut_ptr(), &mut fetched)
                };
                if ok.is_err() || fetched == 0 {
                    break;
                }
                for event in &events[..fetched as usize] {
                    if event._bitfield & 0xffff == SPEI_END_SR_STREAM.0 {
                        break 'session SessionOutcome::Failed {
                            state: VoiceState::Error,
                            detail: "Windows stopped reading microphone audio.".into(),
                        };
                    }
                    handle_event(inner, event);
                }
                if (fetched as usize) < events.len() {
                    break;
                }
            }
            if inner.is_stopped() {
                break SessionOutcome::Stopped;
            }
            if inner.is_muted() || inner.control().seq != session_seq {
                break SessionOutcome::Muted;
            }
        };

        feed.close();

        // Stop capture before releasing the grammar and recognizer objects.
        let _ = unsafe { context.SetContextState(SPCS_DISABLED) };
        let _ =
            unsafe { grammar.SetRuleState(PCWSTR::null(), std::ptr::null_mut(), SPRS_INACTIVE) };
        if let Some(dict) = dictation_grammar.as_ref() {
            let _ = unsafe { dict.SetDictationState(SPRS_INACTIVE) };
        }
        let _ = unsafe { recognizer.SetRecoState(SPRST_INACTIVE_WITH_PURGE) };
        drop(dictation_grammar);
        drop(grammar);
        drop(context);

        Ok(outcome)
    }
}

impl Backend for SapiBackend {
    fn run(&mut self, inner: &Arc<Inner>) -> SessionOutcome {
        match self.run_session(inner) {
            Ok(outcome) => outcome,
            Err(outcome) => outcome,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::VoiceEngine;
    use crate::types::VoiceState;

    fn wait_for_state(
        engine: &VoiceEngine,
        want: VoiceState,
        timeout: std::time::Duration,
    ) -> crate::VoiceStatus {
        let deadline = std::time::Instant::now() + timeout;
        loop {
            let status = engine.status();
            if status.state == want {
                return status;
            }
            if std::time::Instant::now() >= deadline {
                panic!("timed out waiting for {want:?}; last status: {status:?}");
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
    }

    #[test]
    #[ignore = "set DEWPOINT_TEST_PCM to 16 kHz mono signed PCM saying open curves"]
    fn recognizes_quiet_command() {
        let bytes = std::fs::read(std::env::var("DEWPOINT_TEST_PCM").unwrap()).unwrap();
        let phrase = std::env::var("DEWPOINT_TEST_PHRASE").unwrap_or_else(|_| "open curves".into());
        let expected = crate::parse_command(&phrase).expect("expected a valid voice command");
        for divisor in [1, 24] {
            let mut backend = SapiBackend::new(false, None);
            backend.fixture = Some(
                std::iter::repeat_n(0, 8000)
                    .chain(
                        bytes
                            .chunks_exact(2)
                            .map(|p| i16::from_le_bytes([p[0], p[1]]) / divisor),
                    )
                    .collect(),
            );
            let engine = VoiceEngine::start_with(move || Box::new(backend));
            let mut rx = engine.subscribe_commands();
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(7);
            let mut peak = 0f32;
            let event = loop {
                peak = peak.max(engine.status().input_level);
                if let Ok(event) = rx.try_recv() {
                    break event;
                }
                assert!(
                    std::time::Instant::now() < deadline,
                    "level={peak} {:?}",
                    engine.status()
                );
                std::thread::sleep(std::time::Duration::from_millis(20));
            };
            engine.stop();
            println!("divisor={divisor} level={peak} command={event:?}");
            assert!(peak > 0.);
            assert_eq!(event.command, expected);
        }
    }

    #[test]
    #[ignore = "opens each connected microphone in shared mode"]
    fn live_all_inputs() {
        let devices = input_devices();
        assert!(!devices.is_empty());
        let mut failures = Vec::new();
        for device in devices {
            let engine = VoiceEngine::start_with_device(false, Some(device.id));
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
            let mut peak = 0f32;
            while std::time::Instant::now() < deadline {
                peak = peak.max(engine.status().input_level);
                std::thread::sleep(std::time::Duration::from_millis(25));
            }
            let status = engine.status();
            engine.stop();
            println!(
                "{} level={peak} state={:?} {}",
                device.name, status.state, status.detail
            );
            if status.state != VoiceState::Listening || !status.detail.contains(&device.name) {
                failures.push(device.name);
            }
        }
        assert!(failures.is_empty(), "{failures:?}");
    }

    #[test]
    fn grammar_xml_has_all_phrases() {
        let xml = grammar_xml(crate::winrt::grammar_phrases());
        for phrase in crate::winrt::grammar_phrases() {
            assert!(
                xml.contains(&format!("<item>{phrase}</item>")),
                "missing {phrase}"
            );
        }
        for wake in crate::winrt::GRAMMAR_WAKES {
            assert!(xml.contains(&format!("<item>{wake}</item>")), "missing wake {wake}");
        }
        assert!(xml.contains("<item>Puffco, boost</item>"));
        assert!(xml.contains("<item>Carta, stop the session</item>"));
        assert!(xml.contains("<item>boost</item>"));
        let custom = grammar_xml(grammar_phrases_for("opal assistant"));
        assert!(custom.contains("<item>opal assistant, open hud</item>"));
        assert!(!custom.contains("<item>Puffco, boost</item>"));
    }

    #[test]
    #[ignore = "uses the real microphone"]
    fn live_sapi_selected_input() {
        let devices = input_devices();
        let again = input_devices();
        assert_eq!(
            devices, again,
            "device list should be stable across repeated calls"
        );
        println!("input devices: {devices:#?}");
        assert!(
            !devices.is_empty(),
            "expected at least one capture endpoint"
        );
        let wanted = std::env::var("DEWPOINT_TEST_MIC").ok();
        let chosen = wanted
            .as_deref()
            .and_then(|wanted| {
                devices
                    .iter()
                    .find(|d| d.name.contains(wanted) || d.id.contains(wanted))
            })
            .or_else(|| devices.first())
            .cloned()
            .expect("a microphone");

        let engine = VoiceEngine::start_with_device(false, Some(chosen.id.clone()));
        let listening = wait_for_state(
            &engine,
            VoiceState::Listening,
            std::time::Duration::from_secs(8),
        );
        println!(
            "state={:?} engine={:?} detail={:?}",
            listening.state, listening.engine, listening.detail
        );
        assert!(
            listening.detail.contains(&chosen.name),
            "detail should name the selected input: {}",
            listening.detail
        );
        assert!(
            listening.engine.contains("command grammar"),
            "expected command grammar engine: {}",
            listening.engine
        );

        for _ in 0..2 {
            engine.set_muted(true);
            let muted = wait_for_state(
                &engine,
                VoiceState::Muted,
                std::time::Duration::from_secs(3),
            );
            println!("muted: {:?}", muted.detail);
            engine.set_muted(false);
            let resumed = wait_for_state(
                &engine,
                VoiceState::Listening,
                std::time::Duration::from_secs(8),
            );
            println!(
                "resumed: engine={:?} detail={:?}",
                resumed.engine, resumed.detail
            );
            assert!(resumed.detail.contains(&chosen.name));
        }
        engine.stop();
        assert_eq!(engine.status().state, VoiceState::Off);

        let missing = VoiceEngine::start_with_device(false, Some("HKLM\\SOFTWARE\\Microsoft\\Speech\\AudioInput\\TokenEnums\\MMAudioIn\\does-not-exist".to_string()));
        let failed = wait_for_state(
            &missing,
            VoiceState::NoMic,
            std::time::Duration::from_secs(4),
        );
        println!("missing: {:?}", failed.detail);
        assert!(
            failed
                .detail
                .contains("Selected microphone is not available"),
            "unexpected detail: {}",
            failed.detail
        );
        missing.stop();
    }
}
