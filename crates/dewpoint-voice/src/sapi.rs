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

/// Legacy SAPI tokens may be missing even when real Core Audio endpoints
/// are available. Keep tokens solely for backward-compatible saved IDs.
fn legacy_input_tokens() -> Vec<InputDevice> {
    let Ok(category) = audio_category() else { return Vec::new(); };
    let Ok(tokens) = (unsafe { category.EnumTokens(PCWSTR::null(), PCWSTR::null()) }) else {
        return Vec::new();
    };
    let mut devices = Vec::new();
    for index in 0..256 {
        let Ok(token) = (unsafe { tokens.Item(index) }) else { break; };
        let id = token_id(&token);
        if id.is_empty() { continue; }
        devices.push(InputDevice { id, name: token_name(&token), is_default: false });
    }
    devices
}

fn endpoint_friendly_name(endpoint: &windows::Win32::Media::Audio::IMMDevice) -> Option<String> {
    use windows::Win32::Foundation::PROPERTYKEY;
    use windows::Win32::System::Com::StructuredStorage::{PropVariantClear, PropVariantToStringAlloc};
    // PKEY_Device_FriendlyName, documented "{A45C254E-DF1C-4EFD-8020-67D146A850E0},14".
    let key = PROPERTYKEY { fmtid: GUID::from_u128(0xa45c254e_df1c_4efd_8020_67d146a850e0), pid: 14 };
    // SAFETY: metadata-only property store, no audio client activation or capture.
    // Clear the returned variant and free the optional converted COM string.
    unsafe {
        let properties = endpoint.OpenPropertyStore(STGM_READ).ok()?;
        let mut value = properties.GetValue(&key).ok()?;
        let name = PropVariantToStringAlloc(&value).ok().map(|ptr| take_pwstr(ptr));
        let _ = PropVariantClear(&mut value);
        name.filter(|name| !name.trim().is_empty())
    }
}

fn prefer_verified_legacy_id(mut active: InputDevice, legacy: &[InputDevice]) -> InputDevice {
    let mut matches = legacy.iter().filter(|token|
        crate::native_input_endpoint_id(&token.id) != token.id
            && crate::same_input_endpoint(&token.id, &active.id));
    if let Some(token) = matches.next().filter(|_| matches.next().is_none()) {
        // This token is merely another representation of the same verified
        // active endpoint. Missing/ambiguous tokens never hide the native ID.
        if active.name.trim().is_empty() { active.name = token.name.clone(); }
        active.id = token.id.clone();
    }
    if active.name.trim().is_empty() { active.name = "Microphone".into(); }
    active
}

fn enumerate_active_wasapi() -> windows::core::Result<Vec<InputDevice>> {
    use windows::Win32::Media::Audio::{
        eCapture, eConsole, IMMDeviceEnumerator, MMDeviceEnumerator, DEVICE_STATE_ACTIVE,
    };
    // SAFETY: all COM objects and returned endpoint strings are scoped to this
    // worker. Enumerating endpoints and metadata does not open a microphone.
    unsafe {
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None::<&windows::core::IUnknown>, CLSCTX_ALL)?;
        let default = enumerator.GetDefaultAudioEndpoint(eCapture, eConsole).ok()
            .and_then(|device| device.GetId().ok()).map(|id| take_pwstr(id));
        let collection = enumerator.EnumAudioEndpoints(eCapture, DEVICE_STATE_ACTIVE)?;
        let count = collection.GetCount()?;
        let mut devices = Vec::with_capacity(count.min(256) as usize);
        for index in 0..count.min(256) {
            let endpoint = collection.Item(index)?;
            let id = take_pwstr(endpoint.GetId()?);
            if id.trim().is_empty() { continue; }
            let is_default = default.as_deref().is_some_and(|default| id.eq_ignore_ascii_case(default));
            devices.push(InputDevice { id, name: endpoint_friendly_name(&endpoint).unwrap_or_default(), is_default });
        }
        Ok(devices)
    }
}

/// Active WASAPI catalog, with optional matching legacy SAPI token IDs. This
/// is the same capture endpoint space used by both local PCM and Windows
/// recognition. No microphone is opened during enumeration.
pub fn input_devices_checked() -> Result<Vec<InputDevice>, String> {
    let _com = ComGuard::init().map_err(|e| format!("Cannot initialize audio endpoint enumeration: {e}"))?;
    let native = enumerate_active_wasapi().map_err(|e| format!("Windows audio endpoint enumeration failed: {e}"))?;
    let legacy = legacy_input_tokens();
    let mut devices: Vec<_> = native.into_iter().map(|endpoint| prefer_verified_legacy_id(endpoint, &legacy)).collect();
    devices.sort_by(|a,b| (!a.is_default, &a.name, &a.id).cmp(&(!b.is_default, &b.name, &b.id)));
    Ok(devices)
}

/// Read the endpoint's documented form-factor metadata without opening a
/// stream. Unknown/non-voice forms remain available through manual selection.
fn is_voice_form(endpoint: &windows::Win32::Media::Audio::IMMDevice) -> bool {
    use windows::Win32::Media::Audio::{Handset, Headset, Microphone, PKEY_AudioEndpoint_FormFactor};
    use windows::Win32::System::Com::StructuredStorage::{PropVariantClear, PropVariantToUInt32};
    // SAFETY: this COM property store is opened read-only on the owned thread;
    // its returned PROPVARIANT is cleared on both conversion outcomes.
    unsafe {
        let Ok(properties) = endpoint.OpenPropertyStore(STGM_READ) else { return false; };
        let Ok(mut value) = properties.GetValue(&PKEY_AudioEndpoint_FormFactor) else { return false; };
        let form = PropVariantToUInt32(&value);
        let _ = PropVariantClear(&mut value);
        form.is_ok_and(|v| [Microphone, Headset, Handset].iter().any(|kind| kind.0 as u32 == v))
    }
}

/// Explicit Auto microphone selection. Called only after the live voice owner
/// has admitted the user's Enable request. The alternatives are inspected using
/// endpoint metadata and (if needed) peak meters, never opened as PCM streams.
/// See Microsoft's IAudioMeterInformation and PKEY_AudioEndpoint_FormFactor docs.
pub fn auto_input_endpoint_checked() -> Result<String, String> {
    use crate::auto_input::{Observation, METER_WINDOWS, WINDOW_MS, choose_auto_input};
    use windows::Win32::Media::Audio::{eCapture, IMMDeviceEnumerator, MMDeviceEnumerator, DEVICE_STATE_ACTIVE,
        Endpoints::{IAudioEndpointVolume, IAudioMeterInformation}};
    let _com = ComGuard::init().map_err(|e| format!("Cannot initialize Auto microphone selection: {e}"))?;
    // SAFETY: enumerator/endpoint metadata, read-only volume/mute queries and
    // endpoint meter scalars are scoped to this blocking COM thread. No IAudioClient,
    // IAudioCaptureClient, PCM data or writes are involved.
    unsafe {
        let enumerator: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None::<&windows::core::IUnknown>, CLSCTX_ALL)
            .map_err(|e| format!("Auto microphone enumeration failed: {e}"))?;
        let collection = enumerator.EnumAudioEndpoints(eCapture, DEVICE_STATE_ACTIVE)
            .map_err(|e| format!("Auto microphone enumeration failed: {e}"))?;
        let count = collection.GetCount().map_err(|e| format!("Auto microphone enumeration failed: {e}"))?;
        if count > 32 { return Err("Too many active audio endpoints for Auto; choose an exact microphone manually.".into()); }
        let mut observations = Vec::new();
        let mut endpoints = Vec::new();
        for index in 0..count {
            let endpoint = collection.Item(index).map_err(|e| format!("Auto microphone enumeration changed: {e}"))?;
            if !is_voice_form(&endpoint) { continue; }
            let id = take_pwstr(endpoint.GetId().map_err(|e| format!("Auto microphone identity failed: {e}"))?);
            let available = endpoint.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None).is_ok_and(|volume| {
                volume.GetMute().is_ok_and(|mute| !mute.as_bool())
                    && volume.GetMasterVolumeLevelScalar().is_ok_and(|level| level.is_finite() && level > 0.)
            });
            observations.push(Observation {id,available,peaks:[None;METER_WINDOWS]});
            endpoints.push(endpoint);
        }
        if observations.iter().filter(|o|o.available).count() > 1 {
            let meters: Vec<_> = endpoints.iter().zip(&observations).map(|(endpoint,observation)| {
                if observation.available { endpoint.Activate::<IAudioMeterInformation>(CLSCTX_ALL,None).ok() } else { None }
            }).collect();
            for window in 0..METER_WINDOWS {
                std::thread::sleep(std::time::Duration::from_millis(WINDOW_MS));
                for (observation,meter) in observations.iter_mut().zip(&meters) {
                    observation.peaks[window]=meter.as_ref().and_then(|m|m.GetPeakValue().ok());
                }
            }
        }
        choose_auto_input(&observations).map_err(|e|e.to_string())
    }
}

/// Legacy convenience API; callers that need the actual failure use checked.
pub fn input_devices() -> Vec<InputDevice> {
    input_devices_checked().unwrap_or_default()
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

/// Additional evidence only for an explicitly recognized built-in wake. If
/// the acoustic engine substitutes a low-confidence wake into a high-confidence
/// command, the aggregate phrase confidence can hide the bad wake token.
fn recognized_builtin_wake(text: &str) -> Option<&'static str> {
    crate::WAKE_WORDS.iter().find_map(|word| {
        matches!(crate::parse_wake_phrase(text, word.id),
            crate::WakePhrase::Command(_) | crate::WakePhrase::WakeOnly).then_some(word.id)
    })
}

/// Use the shortest lexical suffix of the leading wake-only prefix so an
/// uncertain "hey" is not confused with the actual brand. Both words in a
/// split wake (e.g. puff co) must have normal/high categorical confidence.
/// No numeric engine-confidence threshold or fuzzy wake alias is introduced.
fn built_in_wake_words_confident(wake: &str, words: &[(String, i8)]) -> bool {
    if crate::wake_word(wake).is_none() { return false; }
    let phrase = |start: usize, end: usize| words[start..end].iter()
        .map(|(text, _)| text.as_str()).collect::<Vec<_>>().join(" ");
    for end in 1..=words.len().min(12) {
        if !matches!(crate::parse_wake_phrase(&phrase(0, end), wake), crate::WakePhrase::WakeOnly) {
            continue;
        }
        let start = (0..end).rev().find(|start|
            matches!(crate::parse_wake_phrase(&phrase(*start, end), wake), crate::WakePhrase::WakeOnly));
        if let Some(start) = start {
            return words[start..end].iter().all(|(text, confidence)|
                !text.trim().is_empty() && matches!(*confidence, 0 | 1));
        }
    }
    false
}

fn recognition_confidence(result: &ISpRecoResult, text: &str) -> Option<(i8, bool)> {
    // SAFETY: SAPI owns and documents the returned phrase allocation and the
    // contained rule/element pointers until CoTaskMemFree. The root rule
    // identifies the entire top-level result; inspect only bounded, root-first
    // elements for wake admission and opt-in file-only test diagnostics.
    unsafe {
        let phrase = result.GetPhrase().ok()?;
        if phrase.is_null() { return None; }
        let base = &(*phrase).Base;
        let confidence = base.Rule.Confidence;
        let wake_confident = if let Some(wake) = recognized_builtin_wake(text) {
            // SAPI's root phrase owns the lexical element array. Reject an
            // addressed result if its bounded word evidence is unavailable.
            if base.pElements.is_null() || base.Rule.ulFirstElement != 0
                || !(1..=64).contains(&base.Rule.ulCountOfElements) {
                false
            } else {
                let words: Vec<(String, i8)> = (0..(base.Rule.ulCountOfElements as usize).min(12))
                    .map(|i| {
                        let element = &*base.pElements.add(i);
                        let lexical = if element.pszLexicalForm.is_null() { String::new() }
                            else { element.pszLexicalForm.to_string().unwrap_or_default() };
                        (lexical, element.ActualConfidence)
                    }).collect();
                built_in_wake_words_confident(wake, &words)
            }
        } else {
            true
        };
        #[cfg(test)]
        if std::env::var_os("DEWPOINT_TEST_CONFIDENCE").is_some() {
            let root = if base.Rule.pszName.is_null() { String::new() }
                else { base.Rule.pszName.to_string().unwrap_or_default() };
            eprintln!("sapi confidence root={root:?} text={text:?} rule={confidence} real={}", base.Rule.SREngineConfidence);
            if !base.pElements.is_null() && base.Rule.ulFirstElement == 0 && base.Rule.ulCountOfElements <= 64 {
                for i in 0..base.Rule.ulCountOfElements as usize {
                    let word = &*base.pElements.add(i);
                    let label = if word.pszLexicalForm.is_null() { String::new() }
                        else { word.pszLexicalForm.to_string().unwrap_or_default() };
                    eprintln!("  word={label:?} actual={} required={} real={} duration_100ns={}",
                        word.ActualConfidence, word.RequiredConfidence, word.SREngineConfidence, word.ulAudioSizeTime);
                }
            }
        }
        CoTaskMemFree(Some(phrase.cast()));
        Some((confidence, wake_confident))
    }
}

fn handle_event(inner: &Inner, event: &SPEVENT) {
    let id = (event._bitfield as u32 & 0xFFFF) as i32;
    if id == SPEI_RECOGNITION.0 || id == SPEI_HYPOTHESIS.0 || id == SPEI_FALSE_RECOGNITION.0 {
        let pointer = event.lParam.0 as *mut c_void;
        if pointer.is_null() {
            if id == SPEI_FALSE_RECOGNITION.0 {
                inner.on_untrusted_result("", "Speech was rejected by Windows; no command executed. Try the wake word and a short command.");
            }
            return;
        }
        // SAFETY: SAPI recognition/hypothesis events transfer an optional
        // ISpRecoResult reference; from_raw takes the returned owned reference.
        let result = unsafe { ISpRecoResult::from_raw(pointer) };
        let text = event_text(&result);
        if id == SPEI_FALSE_RECOGNITION.0 {
            // A false recognition is feedback only, even when Windows provides
            // plausible text. Never parse/dispatch its words or arm the wake.
            #[cfg(test)]
            if std::env::var_os("DEWPOINT_TEST_CONFIDENCE").is_some() {
                let _ = recognition_confidence(&result, &text);
            }
            inner.on_untrusted_result(&text, "Speech was rejected by Windows; no command executed. Try the wake word and a short command.");
        } else if id == SPEI_RECOGNITION.0 {
            match recognition_confidence(&result, &text) {
                Some((confidence, true)) if confidence >= 0 => inner.on_result(&text),
                Some((confidence, false)) if confidence >= 0 => inner.on_untrusted_result(&text,
                    "Wake word confidence was low or unavailable; no command executed. Try the wake word again."),
                _ => inner.on_untrusted_result(&text, "Low or unknown speech confidence; no command executed. Try again."),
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
        let devices = input_devices_checked().map_err(|detail| SessionOutcome::Failed {
            state: VoiceState::NoMic, detail,
        })?;
        let mut candidates = devices.into_iter().filter(|d| match &self.device_id {
            Some(id) => crate::same_input_endpoint(&d.id, id),
            None => d.is_default,
        });
        let device = candidates.next().filter(|_| candidates.next().is_none()).ok_or_else(|| SessionOutcome::Failed {
            state: VoiceState::NoMic,
            detail: "Selected or default microphone is unavailable or ambiguous. Connect it or choose another input in Settings > Voice.".into(),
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
            | event_bit(SPEI_FALSE_RECOGNITION.0)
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
    #[ignore = "file-only PCM fixture; set DEWPOINT_TEST_NEGATIVE_PCM to a naked command or non-wake lookalike"]
    fn rejects_unaddressed_audio() {
        let bytes = std::fs::read(std::env::var("DEWPOINT_TEST_NEGATIVE_PCM").unwrap()).unwrap();
        assert!(bytes.len() >= 320 && bytes.len() % 2 == 0);
        let samples: Vec<i16> = bytes.chunks_exact(2)
            .map(|p| i16::from_le_bytes([p[0], p[1]])).collect();
        assert!(samples.iter().any(|sample| *sample != 0), "fixture must contain actual speech");
        for divisor in [1, 24] {
            let mut backend = SapiBackend::new(false, None);
            backend.fixture = Some(std::iter::repeat_n(0, 32000)
                .chain(samples.iter().map(|sample| *sample / divisor))
                .collect());
            let engine = VoiceEngine::start_with(move || Box::new(backend));
            let mut rx = engine.subscribe_commands();
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(7);
            let (mut peak, mut listening, mut ever_armed) = (0.0f32, false, false);
            let mut unexpected = None;
            while std::time::Instant::now() < deadline {
                let status = engine.status();
                peak = peak.max(status.input_level);
                listening |= status.state == VoiceState::Listening;
                ever_armed |= status.wake_armed;
                if let Ok(event) = rx.try_recv() {
                    unexpected = Some(event);
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            let status = engine.status();
            engine.stop();
            assert!(listening && peak > 0.0, "audio fixture must have been processed, peak={peak}, {status:?}");
            assert!(unexpected.is_none(), "unaddressed speech emitted a command: {unexpected:?}");
            assert!(!ever_armed && !status.wake_armed, "unaddressed speech incorrectly armed wake: {status:?}");
            println!("divisor={divisor} level={peak} last phrase={:?}; no command", status.last_phrase);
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
    fn wasapi_catalog_preserves_exact_legacy_identity_without_substring_matching() {
        let native = "{0.0.1.00000000}.{fixture-endpoint}";
        let legacy = format!(r"HKEY_LOCAL_MACHINE\SOFTWARE\Microsoft\Speech\AudioInput\TokenEnums\MMAudioIn\{native}");
        let input = |id: &str, name: &str, default: bool| InputDevice {id:id.into(), name:name.into(), is_default:default};
        let active = input(native, "Real Mic", true);
        let stale = input(&format!("{legacy}-different"), "Stale", false);
        let matched = input(&legacy, "Legacy display name", false);
        assert!(crate::same_input_endpoint(native, &legacy));
        assert!(!crate::same_input_endpoint(native, &stale.id));
        assert!(!crate::same_input_endpoint(native, &format!(r"arbitrary\{native}")));
        let preserved = prefer_verified_legacy_id(active.clone(), &[stale.clone(), matched.clone()]);
        assert_eq!(preserved, input(&legacy, "Real Mic", true));
        assert_eq!(prefer_verified_legacy_id(active.clone(), &[stale]), active);
        assert_eq!(prefer_verified_legacy_id(active.clone(), &[matched.clone(), matched]), active);
    }

    #[test]
    #[ignore = "read-only Windows audio endpoint metadata, never starts audio capture"]
    fn active_wasapi_catalog_read_only() {
        let devices = input_devices_checked().expect("WASAPI metadata enumeration");
        println!("Active capture endpoints: {}, verified default count: {}", devices.len(), devices.iter().filter(|x| x.is_default).count());
        for d in &devices { println!("{} | default={}", d.name, d.is_default); }
        assert!(devices.iter().all(|x| !x.id.trim().is_empty() && !x.name.trim().is_empty()));
        assert!(devices.iter().filter(|x| x.is_default).count() <= 1);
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
    fn built_in_wake_requires_confident_lexical_evidence_not_lead_in_or_command_confidence() {
        let words = |items: &[(&str, i8)]| items.iter().map(|(w, c)| ((*w).into(), *c)).collect::<Vec<_>>();
        assert_eq!(recognized_builtin_wake("hey Puffco open curves"), Some("puffco"));
        assert_eq!(recognized_builtin_wake("Car ta"), Some("carta"));
        assert_eq!(recognized_builtin_wake("open curves"), None);
        assert_eq!(recognized_builtin_wake("hey puppy open curves"), None);
        assert_eq!(recognized_builtin_wake("opal assistant open curves"), None);
        assert!(built_in_wake_words_confident("puffco", &words(&[("hey", -1), ("puffco", 1), ("open", -1), ("curves", 1)])));
        assert!(!built_in_wake_words_confident("puffco", &words(&[("hey", 1), ("puffco", -1), ("open", 1), ("curves", 1)])));
        assert!(built_in_wake_words_confident("puffco", &words(&[("puff", 0), ("co", 1), ("open", 1), ("hud", 1)])));
        assert!(!built_in_wake_words_confident("puffco", &words(&[("puff", 1), ("co", -1), ("open", 1), ("hud", 1)])));
        assert!(built_in_wake_words_confident("carta", &words(&[("hey", -1), ("car", 0), ("tah", 1)])));
        assert!(!built_in_wake_words_confident("puffco", &words(&[("puppy", 1), ("open", 1), ("hud", 1)])));
        assert!(!built_in_wake_words_confident("puffco", &words(&[("carta", 1), ("open", 1), ("hud", 1)])));
        assert!(!built_in_wake_words_confident("puffco", &words(&[("puffco", 2)])), "invalid confidence is not high");
        assert!(!built_in_wake_words_confident("puffco", &[]));
    }

    #[test]
    fn brand_wake_grammar_keeps_both_addressed_and_plain_phrases() {
        let puffco = grammar_xml(grammar_phrases_for("puffco"));
        assert!(puffco.contains("<item>puffco, open hud</item>"));
        assert!(puffco.contains("<item>puff co, open hud</item>"));
        assert!(puffco.contains("<item>hey puff co, open control deck</item>"));
        assert!(puffco.contains("<item>open hud</item>"));
        assert!(!puffco.contains("<item>puppy, open hud</item>"));
        let carta = grammar_xml(grammar_phrases_for("carta"));
        assert!(carta.contains("<item>car ta, open hud</item>"));
        assert!(carta.contains("<item>car tah, open hud</item>"));
        assert!(!carta.contains("<item>puff co, open hud</item>"));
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
