//! Whisper.cpp transcription (ears) and PCM16 WAV encoding helpers.

use crate::catalog;
use crate::store;
use std::io::{Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const TRANSCRIBE_TIMEOUT: Duration = Duration::from_secs(30);
/// Domain bias for whisper's initial prompt; also repairs "dab" being heard as "tab".
const INITIAL_PROMPT: &str = "Dewpoint, Puffco, dab, boost, HUD, temperature, profile.";

pub fn transcribe_wav(wav: &Path) -> Result<String, String> {
    transcribe_wav_in(&store::ai_dir(), wav)
}

pub fn transcribe_wav_in(dir: &Path, wav: &Path) -> Result<String, String> {
    let cli = catalog::whisper_cli(dir);
    let model = catalog::whisper_model(dir);
    if !cli.is_file() || !model.is_file() {
        return Err("local AI speech model is not installed".to_owned());
    }
    if !wav.is_file() {
        return Err(format!("audio file not found: {}", wav.display()));
    }
    let mut command = Command::new(&cli);
    command
        .arg("-m").arg(&model)
        .arg("-f").arg(wav)
        .arg("-nt")
        .arg("-np")
        .arg("-t").arg("4")
        .arg("-l").arg("en")
        .arg("--prompt").arg(INITIAL_PROMPT);
    command.stdin(Stdio::null());
    command.stdout(Stdio::piped());
    command.stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    let mut child = command.spawn().map_err(|e| format!("starting whisper: {e}"))?;
    let mut stdout = child.stdout.take();
    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                if start.elapsed() >= TRANSCRIBE_TIMEOUT {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(format!("speech recognition timed out after {}s", TRANSCRIBE_TIMEOUT.as_secs()));
                }
                std::thread::sleep(Duration::from_millis(15));
            }
            Err(e) => return Err(format!("waiting for whisper: {e}")),
        }
    };
    let mut text = String::new();
    if let Some(pipe) = stdout.as_mut() {
        let _ = pipe.read_to_string(&mut text);
    }
    if !status.success() {
        return Err(format!("whisper exited with {status}"));
    }
    Ok(clean_transcript(&text))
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
