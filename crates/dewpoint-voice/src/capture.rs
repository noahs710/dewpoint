use std::{
    collections::VecDeque,
    ffi::c_void,
    sync::{Arc, Condvar, Mutex},
    time::Duration,
};
use windows::{
    core::{implement, Ref, Result, GUID, HRESULT, PCWSTR},
    Win32::{
        Foundation::{E_NOTIMPL, E_POINTER, S_FALSE, S_OK},
        Media::{
            Audio::*,
            Speech::{ISpStream, SpStream},
        },
        System::Com::*,
    },
};

const FORMAT: WAVEFORMATEX = WAVEFORMATEX {
    wFormatTag: 1,
    nChannels: 1,
    nSamplesPerSec: 16000,
    nAvgBytesPerSec: 32000,
    nBlockAlign: 2,
    wBitsPerSample: 16,
    cbSize: 0,
};

/// Integrity of one live PCM packet. A gap makes the whole utterance
/// ineligible for recognition; copying its suffix could invert a command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RawPacket { Empty, Samples, Discontinuity }

fn raw_packet_discontinuous(flags: u32) -> bool {
    flags & (AUDCLNT_BUFFERFLAGS_DATA_DISCONTINUITY.0 as u32
        | AUDCLNT_BUFFERFLAGS_TIMESTAMP_ERROR.0 as u32) != 0
}

pub struct Capture {
    client: IAudioClient,
    reader: IAudioCaptureClient,
    volume: Option<Endpoints::IAudioEndpointVolume>,
}

impl Capture {
    pub fn open(id: &str) -> Result<Self> {
        let endpoint: Vec<_> = crate::native_input_endpoint_id(id)
            .encode_utf16()
            .chain([0])
            .collect();
        unsafe {
            let devices: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let device = devices.GetDevice(PCWSTR(endpoint.as_ptr()))?;
            let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
            client.Initialize(
                AUDCLNT_SHAREMODE_SHARED,
                AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
                2_000_000,
                0,
                &FORMAT,
                None,
            )?;
            let reader = client.GetService()?;
            client.Start()?;
            let volume = device.Activate(CLSCTX_ALL, None).ok();
            Ok(Self {
                client,
                reader,
                volume,
            })
        }
    }

    /// Actual shared-mode endpoint buffer size in frames at the capture format.
    pub(crate) fn buffer_frames(&self) -> Result<u32> {
        // SAFETY: this COM client is owned by the current capture worker.
        unsafe { self.client.GetBufferSize() }
    }

    pub fn warning(&self, silent: bool) -> &'static str {
        if let Some(volume) = &self.volume {
            unsafe {
                if volume.GetMute().is_ok_and(|v| v.as_bool()) {
                    return "Windows has muted this microphone. Unmute it in Sound settings.";
                }
                if volume.GetMasterVolumeLevelScalar().is_ok_and(|v| v <= 0.) {
                    return "Windows input volume is zero. Raise it in Sound settings.";
                }
            }
        }
        if silent {
            "No usable sound detected. Check the headset mute switch, boom position and input volume."
        } else {
            ""
        }
    }

    /// Pause the owned WASAPI stream and flush unread samples. The COM client
    /// stays initialized, but no PCM is recorded while the decoder is busy.
    pub(crate) fn pause_and_discard(&self) -> Result<()> {
        // SAFETY: this capture client is exclusively owned on the worker,
        // with no outstanding GetBuffer borrow. Reset requires a stopped client.
        unsafe { self.client.Stop()?; self.client.Reset() }
    }

    /// Resume the same selected endpoint from an empty buffer after decoding.
    pub(crate) fn resume_empty(&self) -> Result<()> {
        // SAFETY: only the capture owner calls this after pause_and_discard.
        unsafe { self.client.Start() }
    }

    /// One bounded raw PCM packet for explicit recording. Recording may end
    /// part-way through the last packet and does not enter the command parser.
    pub(crate) fn pump_raw(&self, samples: &mut Vec<i16>, remaining: usize) -> Result<bool> {
        Ok(self.pump_raw_inner(samples, remaining, false)? == RawPacket::Samples)
    }

    /// The command listener must not recognize a truncated or discontinuous
    /// packet. The caller abandons the entire previous segment on a gap.
    pub(crate) fn pump_command_raw(&self, samples: &mut Vec<i16>, remaining: usize) -> Result<RawPacket> {
        self.pump_raw_inner(samples, remaining, true)
    }

    fn pump_raw_inner(&self, samples: &mut Vec<i16>, remaining: usize, strict: bool) -> Result<RawPacket> {
        if remaining == 0 { return Ok(RawPacket::Empty); }
        // SAFETY: exclusive capture ownership; copy only the bounded samples
        // before ReleaseBuffer. Every acquired nonempty packet is released.
        unsafe {
            if self.reader.GetNextPacketSize()? == 0 { return Ok(RawPacket::Empty); }
            let (mut data, mut count, mut flags) = (std::ptr::null_mut(), 0, 0);
            self.reader.GetBuffer(&mut data, &mut count, &mut flags, None, None)?;
            if count == 0 { return Ok(RawPacket::Empty); }
            let silent = flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0;
            if strict && (raw_packet_discontinuous(flags) || count as usize > remaining || (!silent && data.is_null())) {
                self.reader.ReleaseBuffer(count)?;
                return Ok(RawPacket::Discontinuity);
            }
            let n = (count as usize).min(remaining);
            if silent || data.is_null() {
                samples.resize(samples.len() + n, 0);
            } else {
                samples.extend_from_slice(std::slice::from_raw_parts(data.cast::<i16>(), n));
            }
            self.reader.ReleaseBuffer(count)?;
            Ok(RawPacket::Samples)
        }
    }

    pub fn pump(&self, output: &mut Feed) -> Result<bool> {
        let mut received = false;
        unsafe {
            while self.reader.GetNextPacketSize()? != 0 {
                let (mut data, mut count, mut flags) = (std::ptr::null_mut(), 0, 0);
                self.reader
                    .GetBuffer(&mut data, &mut count, &mut flags, None, None)?;
                if count == 0 {
                    break;
                }
                if flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 || data.is_null() {
                    output.push(&vec![0; count as usize]);
                } else {
                    output.push(std::slice::from_raw_parts(
                        data.cast::<i16>(),
                        count as usize,
                    ));
                }
                self.reader.ReleaseBuffer(count)?;
                received = true;
            }
        }
        Ok(received)
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        unsafe {
            let _ = self.client.Stop();
        }
    }
}

#[derive(Default)]
struct Buffer {
    pcm: VecDeque<u8>,
    closed: bool,
    offset: u64,
}

#[derive(Default)]
struct Pipe {
    state: Mutex<Buffer>,
    ready: Condvar,
}

#[derive(Default, Clone)]
pub struct Feed {
    pipe: Arc<Pipe>,
    pub level: f32,
    pub signal: bool,
    gain: f32,
    floor: f32,
}

impl Feed {
    pub fn stream(&self) -> Result<ISpStream> {
        let base: IStream = Reader(self.pipe.clone()).into();
        unsafe {
            let stream: ISpStream = CoCreateInstance(&SpStream, None, CLSCTX_INPROC_SERVER)?;
            stream.SetBaseStream(
                &base,
                &GUID::from_u128(0xc31adbae_527f_4ff5_a230_f62bb61ff70c),
                &FORMAT,
            )?;
            Ok(stream)
        }
    }

    pub fn closed(&self) -> bool {
        self.pipe.state.lock().unwrap().closed
    }
    pub fn close(&self) {
        let mut b = self.pipe.state.lock().unwrap();
        b.closed = true;
        b.pcm.clear();
        self.pipe.ready.notify_all();
    }

    pub fn push(&mut self, samples: &[i16]) {
        let mut b = self.pipe.state.lock().unwrap();
        for block in samples.chunks(160) {
            let (energy, peak) = block.iter().fold((0.0f32, 0.0f32), |(energy, peak), &sample| {
                let sample = sample as f32;
                (energy + sample * sample, peak.max(sample.abs()))
            });
            let rms = (energy / block.len() as f32).sqrt();
            self.signal |= rms > 2.;
            self.floor += (rms - self.floor) * if rms < self.floor { 0.12 } else { 0.002 };
            let target = if rms > (self.floor * 2.2).max(12.) {
                (2700. / rms).clamp(0.25, 25.)
            } else {
                1.
            };
            // A quiet preceding syllable may leave the AGC at 25x gain.
            // Limit both ends of the existing ramp by this block's actual
            // peak: a loud consonant must not saturate the i16 stream before
            // the gradual AGC attack catches up. No lookahead beyond the
            // existing 10 ms block, and the raw microphone path is untouched.
            let peak_limit = 32_700.0 / peak.max(1.0);
            let old = self.gain.max(0.25).min(peak_limit);
            self.gain = (old + (target - old) * if target < old { 0.65 } else { 0.18 })
                .min(peak_limit);
            self.level = (self.level * 0.96).max((rms - 1.).max(1.).log10() / 4.52);
            for (i, &sample) in block.iter().enumerate() {
                let gain = old + (self.gain - old) * (i + 1) as f32 / block.len() as f32;
                b.pcm.extend(((sample as f32 * gain) as i16).to_le_bytes());
            }
        }
        let excess = b.pcm.len().saturating_sub(32000);
        b.pcm.drain(..excess);
        self.pipe.ready.notify_one();
    }
}

impl Drop for Feed {
    fn drop(&mut self) {
        self.close();
    }
}

#[implement(IStream)]
struct Reader(Arc<Pipe>);

impl ISequentialStream_Impl for Reader_Impl {
    fn Read(&self, dst: *mut c_void, count: u32, read: *mut u32) -> HRESULT {
        if !read.is_null() {
            unsafe {
                *read = 0;
            }
        }
        if count == 0 {
            return S_OK;
        }
        if dst.is_null() {
            return E_POINTER;
        }
        let pipe = &self.0;
        let mut b = pipe.state.lock().unwrap();
        let mut done = 0;
        while done < count && !b.closed {
            if b.pcm.is_empty() {
                let (next, wait) = pipe.ready.wait_timeout(b, Duration::from_secs(2)).unwrap();
                b = next;
                if wait.timed_out() {
                    break;
                }
                continue;
            }
            let src = b.pcm.as_slices().0;
            let n = src.len().min((count - done) as usize);
            unsafe {
                std::ptr::copy_nonoverlapping(src.as_ptr(), dst.cast::<u8>().add(done as usize), n);
            }
            b.pcm.drain(..n);
            done += n as u32;
            b.offset += n as u64;
        }
        if !read.is_null() {
            unsafe {
                *read = done;
            }
        }

        if done == count {
            S_OK
        } else {
            S_FALSE
        }
    }
    fn Write(&self, _: *const c_void, _: u32, _: *mut u32) -> HRESULT {
        E_NOTIMPL
    }
}

impl IStream_Impl for Reader_Impl {
    fn Seek(&self, delta: i64, origin: STREAM_SEEK, pos: *mut u64) -> Result<()> {
        let offset = self.0.state.lock().unwrap().offset;
        if delta != 0 || !(origin == STREAM_SEEK_CUR || (origin == STREAM_SEEK_SET && offset == 0))
        {
            return Err(E_NOTIMPL.into());
        }
        if !pos.is_null() {
            unsafe {
                *pos = offset;
            }
        }
        Ok(())
    }
    fn SetSize(&self, _: u64) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn CopyTo(&self, _: Ref<IStream>, _: u64, _: *mut u64, _: *mut u64) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn Commit(&self, _: &STGC) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn Revert(&self) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn LockRegion(&self, _: u64, _: u64, _: &LOCKTYPE) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn UnlockRegion(&self, _: u64, _: u64, _: u32) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn Stat(&self, _: *mut STATSTG, _: &STATFLAG) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn Clone(&self) -> Result<IStream> {
        Err(E_NOTIMPL.into())
    }
}


#[cfg(test)]
mod conditioning_tests {
    use super::Feed;

    fn samples(feed: &Feed) -> Vec<i16> {
        let pcm = feed.pipe.state.lock().unwrap();
        let bytes: Vec<u8> = pcm.pcm.iter().copied().collect();
        bytes.chunks_exact(2).map(|pair| i16::from_le_bytes([pair[0], pair[1]])).collect()
    }

    #[test]
    fn quiet_to_loud_syllable_preserves_transient_instead_of_clipping() {
        let mut feed = Feed::default();
        let quiet: Vec<i16> = [100, -100].repeat(80);
        for _ in 0..30 { feed.push(&quiet); }
        assert!(feed.gain > 10.0, "quiet speech is amplified");
        let burst: Vec<i16> = [12_000, -12_000].repeat(80);
        feed.push(&burst);
        let output = samples(&feed);
        let tail = &output[output.len()-burst.len()..];
        assert!(tail.iter().all(|v| v.unsigned_abs() <= 32_700));
        assert!(tail.iter().all(|v| v.unsigned_abs() > 2_000));
        assert!(tail.chunks_exact(2).all(|v| v[0] > 0 && v[1] < 0));
    }

    #[test]
    fn silence_remains_silence_and_feed_stays_sample_aligned() {
        let mut feed = Feed::default();
        feed.push(&vec![0; 20_000]);
        let output = samples(&feed);
        assert_eq!(output.len(), 16_000);
        assert!(output.iter().all(|v| *v == 0));
        assert!(!feed.signal);
    }
}

#[cfg(test)]
mod raw_packet_tests {
    use super::*;
    #[test]
    fn command_packet_rejects_missing_audio_or_timing_flags_not_silence() {
        let silence = AUDCLNT_BUFFERFLAGS_SILENT.0 as u32;
        let gap = AUDCLNT_BUFFERFLAGS_DATA_DISCONTINUITY.0 as u32;
        let timing = AUDCLNT_BUFFERFLAGS_TIMESTAMP_ERROR.0 as u32;
        assert!(!raw_packet_discontinuous(0));
        assert!(!raw_packet_discontinuous(silence));
        for flags in [gap, timing, gap | silence, timing | silence, gap | timing] {
            assert!(raw_packet_discontinuous(flags));
        }
    }
}
