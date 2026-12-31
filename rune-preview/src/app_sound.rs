//! Experimental, local-only app cues. No audio worker exists while idle;
//! a single accepted cue owns a bounded, cancelable PCM playback.
use std::{
    sync::{Arc, atomic::{AtomicBool, Ordering}},
    thread::JoinHandle,
    time::{Duration, Instant},
};

const RATE: usize = 24_000; // shared PCM transport: 24 kHz, mono, signed LE i16
const GAP: Duration = Duration::from_millis(650);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cue { Saved, Connected, Disconnected, Warning }

/// Tiny original non-musical UI timbres: a soft click, airy connection
/// bloom, subdued disconnect thud, and lower double warning pulse.
/// Each has shaped attack/release, no loop, and substantial headroom.
fn samples(cue: Cue, volume: u8) -> Vec<u8> {
    let seconds = match cue {
        Cue::Saved => 0.14, Cue::Connected => 0.22,
        Cue::Disconnected => 0.19, Cue::Warning => 0.26,
    };
    let len = (seconds * RATE as f64) as usize;
    let peak = 0.18 * f64::from(volume.min(100)) / 100.;
    let mut output = Vec::with_capacity(len * 2);
    let tau = std::f64::consts::TAU;
    for n in 0..len {
        let t = n as f64 / RATE as f64;
        let end = (len-1-n) as f64 / RATE as f64;
        let edge = (t/0.009).min(1.) * (end/0.028).min(1.);
        let ramp = |start:f64, stop:f64| {
            let u = t-start;
            if u < 0. || t>=stop { 0. }
            else { (u/0.012).min(1.)*((stop-t)/0.030).min(1.)*(-u/0.085).exp() }
        };
        let osc = |freq:f64, sweep:f64| (tau * (freq*t+sweep*t*t*0.5)).sin();
        let signal = match cue {
            Cue::Saved => ramp(0.,seconds)*(0.72*osc(580.,250.)+0.28*osc(1220.,-310.)),
            Cue::Connected => ramp(0.,seconds)*(0.68*osc(370.,1200.)+0.32*osc(760.,800.)),
            Cue::Disconnected => ramp(0.,seconds)*(0.82*osc(355.,-850.)+0.18*osc(790.,-1150.)),
            Cue::Warning => (ramp(0.,0.095)+0.83*ramp(0.142,seconds))*
                (0.82*osc(260.,-90.)+0.18*osc(515.,-180.)),
        };
        let value = (i16::MAX as f64 * peak * edge * signal).round() as i16;
        output.extend(value.to_le_bytes());
    }
    output
}

#[derive(Debug, Default)]
struct Gate { last: Option<Instant> }
impl Gate {
    fn admit(&mut self, now: Instant, enabled: bool, volume:u8, busy: bool) -> bool {
        if !enabled || volume==0 || busy ||
            self.last.is_some_and(|last| now.saturating_duration_since(last)<GAP) {
            return false;
        }
        self.last=Some(now);
        true
    }
}

#[derive(Debug)]
struct Active {
    cancel: Arc<AtomicBool>,
    worker: JoinHandle<()>,
}

#[derive(Debug, Default)]
pub struct SoundEngine {
    gate: Gate,
    active: Option<Active>,
}

impl SoundEngine {
    /// Cancel the active cue immediately when mute/preferences change; don't
    /// block the UI on driver shutdown. A subsequent cue cannot overlap it.
    pub fn cancel(&mut self) {
        if let Some(active)=&self.active { active.cancel.store(true,Ordering::Release); }
    }

    pub fn play(&mut self, cue:Cue, enabled:bool, volume:u8) {
        if !enabled || volume==0 { self.cancel(); return; }
        if self.active.as_ref().is_some_and(|x| x.worker.is_finished()) {
            self.active=None;
        }
        // Never start a cue over an already speaking Pocket reply. If speech
        // begins during a cue the playback's cancellation callback stops it.
        if !self.gate.admit(Instant::now(),enabled,volume,
            self.active.is_some() || crate::local_tts::speaking()) { return; }
        self.spawn(cue,volume);
    }

    #[cfg(all(windows,not(test)))]
    fn spawn(&mut self, cue:Cue, volume:u8) {
        use crate::local_tts::tts_pcm_stream::PcmStream;
        let cancel = Arc::new(AtomicBool::new(false));
        let signal = cancel.clone();
        if let Ok(worker) = std::thread::Builder::new()
            .name("dewpoint-app-cue".into())
            .spawn(move || {
                let stopped = move || signal.load(Ordering::Acquire) || crate::local_tts::speaking();
                if stopped() { return; }
                let bytes = samples(cue,volume);
                let Ok(mut stream)=PcmStream::open(stopped) else { return; };
                for chunk in bytes.chunks(4096) {
                    if stream.push(chunk).is_err() { return; }
                }
                let _=stream.finish();
            }) {
            self.active=Some(Active{cancel,worker});
        }
    }
    #[cfg(any(not(windows),test))]
    fn spawn(&mut self, _cue:Cue, _volume:u8) {}
}

impl Drop for SoundEngine {
    fn drop(&mut self) { self.cancel(); }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cues_are_distinct_bounded_and_silent_at_both_edges() {
        let cues=[Cue::Saved,Cue::Connected,Cue::Disconnected,Cue::Warning];
        let mut observed = Vec::new();
        for cue in cues {
            let full=samples(cue,100);
            assert!(full.len()>= RATE*2/10 && full.len()<=RATE*2/3);
            let values:Vec<i16>=full.chunks_exact(2).map(|s|i16::from_le_bytes([s[0],s[1]])).collect();
            assert_eq!(values.first(),Some(&0)); assert_eq!(values.last(),Some(&0));
            let max=values.iter().map(|n|n.unsigned_abs()).max().unwrap();
            assert!(max>100 && max<=6000);
            assert!(samples(cue,0).into_iter().all(|byte|byte==0));
            let quiet=samples(cue,25);
            assert_eq!(full.len(),quiet.len());
            let quiet_max=quiet.chunks_exact(2).map(|s|i16::from_le_bytes([s[0],s[1]]).unsigned_abs()).max().unwrap();
            assert!(quiet_max <= max/4+1);
            assert!(!observed.contains(&full));
            observed.push(full);
        }
    }
    #[test]
    fn muted_busy_and_rapid_cues_never_admit() {
        let mut gate=Gate::default(); let now=Instant::now();
        assert!(!gate.admit(now,false,40,false));
        assert!(!gate.admit(now,true,0,false));
        assert!(!gate.admit(now,true,40,true));
        assert!(gate.admit(now,true,40,false));
        assert!(!gate.admit(now+Duration::from_millis(300),true,40,false));
        assert!(gate.admit(now+GAP,true,40,false));
        assert!(!gate.admit(now+GAP*2,true,40,true));
    }
}
