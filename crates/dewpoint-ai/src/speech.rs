//! Whisper.cpp transcription (ears) and PCM16 WAV encoding helpers.

use crate::{catalog, store};
use std::io::{Read, Write};
use std::path::Path;
use std::process::Command;
use std::time::Duration;

const TRANSCRIBE_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_WAV_BYTES: usize = 32 * 1024 * 1024;
const MAX_WAV_SECONDS: usize = 60;
/// Measured on a synthetic Dewpoint-domain speech fixture. The model returns
/// original text, not a rewritten command. A prompt cannot guarantee accuracy.
const INITIAL_PROMPT: &str = "The software is called Dewpoint. Dewpoint controls the HUD and device settings.";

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

pub fn transcribe_wav(wav: &Path) -> Result<String, String> {
    transcribe_wav_in(&store::ai_dir(), wav)
}
pub fn transcribe_wav_in(dir: &Path, wav: &Path) -> Result<String, String> {
    transcribe_wav_cancellable_in(dir, wav, &|| false)
}

/// Explicit local WAV transcription. Never performs capture, inference dispatch, network
/// access or installation. Only the pinned locally installed tiny.en files are admitted.
pub fn transcribe_wav_cancellable_in(dir: &Path, wav: &Path, cancel: &dyn Fn() -> bool) -> Result<String, String> {
    require_speech(dir)?;
    transcribe_selected(wav, cancel, |snapshot, cancel| run_local_decoder(dir, snapshot, cancel))
}

/// Future explicit owned audio capture can feed bounded PCM directly, without
/// creating a user-visible recording or routing a transcript into commands.
pub fn transcribe_pcm_cancellable_in(dir: &Path, samples: &[i16], rate: u32, cancel: &dyn Fn() -> bool) -> Result<String, String> {
    require_speech(dir)?;
    if !(8_000..=96_000).contains(&rate) || samples.is_empty() || samples.len() > rate as usize * MAX_WAV_SECONDS {
        return Err("PCM must contain non-empty mono audio up to 60 seconds at 8–96 kHz.".into());
    }
    let bytes = encode_wav_i16(samples, rate);
    decode_validated(&bytes, cancel, |snapshot, cancel| run_local_decoder(dir, snapshot, cancel))
}
fn require_speech(dir: &Path) -> Result<(), String> {
    if store::status_in(dir).feature_available(store::Feature::Speech) { Ok(()) }
    else { Err("Enable local speech and install its verified components first.".into()) }
}
fn run_local_decoder(dir: &Path, snapshot: &Path, cancel: &dyn Fn() -> bool) -> Result<String, String> {
        let cli = catalog::whisper_cli(dir);
        let model = store::selected_speech_model_path(dir);
        let mut command = Command::new(&cli);
        command.arg("-m").arg(&model).arg("-f").arg(snapshot)
            .arg("-nt").arg("-np").arg("-ng")
            .arg("-t").arg(whisper_threads().to_string()).arg("-l").arg("en")
            .arg("--prompt").arg(INITIAL_PROMPT);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x0800_0000);
        }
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
    let data = wav_payload(bytes)?;
    if cancel() { return Err("Local speech request cancelled.".into()); }
    // An exact digital silence cannot contain words. Never send it through a
    // domain-prompted recognizer that might invent a transcript.
    if data.iter().all(|&byte| byte == 0) { return Ok(String::new()); }
    if cancel() { return Err("Local speech request cancelled.".into()); }
    // Decode exactly the validated bytes, not a user path that can change meanwhile.
    // The copy is temporary and removed on completion, failure or cancellation.
    let staged = WavSnapshot::new(bytes)?;
    let raw = decode(&staged.path, cancel)?;
    if cancel() { return Err("Local speech request cancelled.".into()); }
    Ok(clean_transcript(&raw))
}

/// Validate bounded RIFF chunks and PCM layout before letting the native decoder read them.
fn wav_payload(bytes: &[u8]) -> Result<&[u8], String> {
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
            data = Some(body);
        }
        pos = end.checked_add(n % 2).filter(|&p| p <= bytes.len()).ok_or("Missing WAV padding.")?;
    }
    data.ok_or("WAV audio data missing.".into())
}


pub fn clean_transcript(raw: &str) -> String {
    let mut parts = Vec::new();
    for line in raw.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('[') || line.starts_with('(') || line.starts_with("read_audio_data") {
            continue;
        }
        parts.push(line.trim_start_matches(|c: char| c == '-' || c == ' '));
    }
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
        assert_eq!(clean_transcript("[00:00:00.000 --> 00:00:01.000]   hello   world\n"), "");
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
        assert_eq!(wav_payload(&wav).unwrap().len(), 6);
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
    fn silence_and_cancel_do_not_invoke_decoder() {
        let source = WavSnapshot::new(&encode_wav_i16(&[0; 320], 16_000)).unwrap();
        let none = transcribe_selected(&source.path, &|| false, |_, _| panic!("silence decoded"));
        assert_eq!(none.unwrap(), "");
        assert!(transcribe_selected(&source.path, &|| true, |_, _| panic!("cancel decoded")).is_err());
    }
}
