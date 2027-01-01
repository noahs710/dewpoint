//! Presentation-only easing of the latest accepted temperature. Never feeds core,
//! control, scoring, recording, safety, history, or firmware polling.
use dewpoint_core::{
    display_temp::{DISPLAY_TEMP_MAX_AGE, DisplayTemperature, DisplayTemperatureState},
    snapshot::{ConnStatus, Snapshot},
};
use std::time::{Duration, Instant};

/// Only a sub-degree remainder may animate, and only towards a received sample.
pub const MAX_DISPLAY_DELTA_F: f64 = 0.75;
const IMMEDIATE_STEP_F: f64 = 3.0;
const EASE_TIME: Duration = Duration::from_millis(80);
const MAX_CONTINUOUS_GAP: Duration = Duration::from_millis(1200);
pub const EASE_WAKE: Duration = Duration::from_millis(16);
const MIN_EASE_F: f64 = 0.01;

#[derive(Clone, Copy, Debug, PartialEq)]
struct Transition {
    from_f: f64,
    target_f: f64,
    started: Instant,
}
impl Transition {
    fn value(self, now: Instant) -> f64 {
        let Some(elapsed)=now.checked_duration_since(self.started) else {
            // A backwards clock must not replay older display values.
            return self.target_f;
        };
        if elapsed>=EASE_TIME { return self.target_f; }
        let t=elapsed.as_secs_f64()/EASE_TIME.as_secs_f64();
        let eased=t*t*(3.0-2.0*t);
        // Smoothstep is monotonic on [0,1] and bounded by both accepted endpoints.
        let v=self.from_f+(self.target_f-self.from_f)*eased;
        v.clamp(self.from_f.min(self.target_f),self.from_f.max(self.target_f))
    }
    fn active(self,now:Instant)->bool {
        now.checked_duration_since(self.started).is_some_and(|age|age<EASE_TIME)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DisplayObserver {
    last: Option<DisplayTemperature>,
    watermark: Option<DisplayTemperature>,
    shown: Option<f64>,
    transition: Option<Transition>,
    last_tick: Option<Instant>,
}
impl DisplayObserver {
    pub fn update(&mut self, s: &Snapshot, t: &DisplayTemperatureState, now: Instant) -> bool {
        let attached=s.connection.status==ConnStatus::Connected && s.device.is_some()
            && s.carta.is_none() && !s.live.stale;
        self.observe_at(t.visible(attached,s.live.temp_display_epoch,
            s.live.temp_display_sequence,now), now)
    }

    fn observe_at(&mut self, visible:Option<DisplayTemperature>, now:Instant)->bool {
        let previous=self.last;
        let previous_shown=self.shown;
        let clock_reset=self.last_tick.is_some_and(|last|now<last);
        self.last_tick=Some(now);
        let visible=visible.filter(|sample|sample.temp_f.is_finite() &&
            now.checked_duration_since(sample.received_at).is_some_and(|age|age<DISPLAY_TEMP_MAX_AGE));
        // A contradictory or regressing identity must not displace a newer
        // accepted observation. The raw watch producer normally prevents this.
        let visible=visible.filter(|sample|self.watermark.is_none_or(|old|
            sample.epoch>old.epoch || (sample.epoch==old.epoch && sample.sequence>old.sequence && sample.received_at>=old.received_at)
                || *sample==old));
        let Some(sample)=visible else {
            self.last=None;
            self.shown=None;
            self.transition=None;
            return previous.is_some() || previous_shown.is_some();
        };
        if clock_reset {
            self.transition=None;
        } else if previous!=Some(sample) {
            let continuous=previous.filter(|old| old.epoch==sample.epoch &&
                sample.received_at.checked_duration_since(old.received_at)
                    .is_some_and(|gap|gap<=MAX_CONTINUOUS_GAP));
            self.transition=continuous.and_then(|old|{
                let step=sample.temp_f-old.temp_f;
                if step.abs()>=IMMEDIATE_STEP_F || step.abs()<MIN_EASE_F {
                    return None;
                }
                if old.state == sample.state && sample.state == dewpoint_core::fields::OpState::Idle
                    && old.temp_f <= 90. && sample.temp_f <= 90.
                    && old.temp_f.round_ties_even() == sample.temp_f.round_ties_even()
                {
                    return None;
                }
                let start=self.transition.map_or(old.temp_f,|t|t.value(now))
                    .clamp(old.temp_f.min(sample.temp_f),old.temp_f.max(sample.temp_f));
                // Never hold the complete old step. The latest real reading is
                // visible immediately to within at most 0.75°F; only this small
                // remainder eases, entirely inside the observed endpoints.
                let from=sample.temp_f+(start-sample.temp_f)
                    .clamp(-MAX_DISPLAY_DELTA_F, MAX_DISPLAY_DELTA_F);
                ((from-sample.temp_f).abs()>=MIN_EASE_F)
                    .then_some(Transition{from_f:from,target_f:sample.temp_f,started:now})
            });
        }
        if self.transition.is_some_and(|t|!t.active(now)) { self.transition=None; }
        self.last=Some(sample);
        self.watermark=Some(sample);
        self.shown=Some(self.transition.map_or(sample.temp_f,|t|t.value(now)));
        previous_shown != self.shown || previous.is_none_or(|old|
            old.epoch != sample.epoch || old.state != sample.state || old.temp_f != sample.temp_f)
    }

    /// Unmodified latest real sample for all raw callers and diagnostic readback.
    pub fn current(&self)->Option<DisplayTemperature> { self.last }

    /// Rendering may see a new watch value before this observer runs. Always
    /// fall back to that exact accepted value rather than a stale eased value.
    /// The caller must obtain a fresh, epoch-checked sample from the watch.
    pub fn presentation_for(&self,sample:DisplayTemperature,now:Instant)->f64 {
        if self.last!=Some(sample) || self.last_tick.is_some_and(|last|now<last) {
            return sample.temp_f;
        }
        self.transition.map_or(sample.temp_f,|t|t.value(now))
    }
    pub fn is_animating(&self,now:Instant)->bool {
        self.transition.is_some_and(|t|t.active(now))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sample(epoch:u64,sequence:u64,temp_f:f64,received_at:Instant)->DisplayTemperature {
        DisplayTemperature{epoch,sequence,temp_f,state:dewpoint_core::fields::OpState::Idle,received_at}
    }
    fn bound(shown:f64,raw:f64) {
        assert!((shown-raw).abs()<=MAX_DISPLAY_DELTA_F+1e-9);
        assert!((shown.round()-raw.round()).abs()<=1.);
    }
    #[test]
    fn idle_identical_samples_advance_freshness_without_repainting() {
        let mut o=DisplayObserver::default();
        let now=Instant::now();
        let a=sample(1,1,500.,now);
        let b=sample(1,2,500.,now);
        assert!(!o.observe_at(None,now));
        assert!(o.observe_at(Some(a),now));
        assert!(!o.observe_at(Some(a),now));
        assert!(!o.observe_at(Some(b),now));
        assert_eq!(o.current(),Some(b));
        assert!(!o.is_animating(now));
        assert!(o.observe_at(None,now));
        assert!(!o.observe_at(None,now));
        assert_eq!(o.current(),None);
    }
    #[test]
    fn idle_sensor_noise_keeps_the_exact_readout_without_animating_the_same_digit() {
        let mut o = DisplayObserver::default();
        let t = Instant::now();
        let a = sample(1, 1, 75.1, t);
        let b = sample(1, 2, 75.2, t + Duration::from_millis(500));
        let c = sample(1, 3, 75.7, t + Duration::from_secs(1));
        o.observe_at(Some(a), t);
        assert!(o.observe_at(Some(b), b.received_at));
        assert_eq!(o.presentation_for(b, b.received_at), b.temp_f);
        assert!(!o.is_animating(b.received_at));
        assert!(o.observe_at(Some(c), c.received_at));
        assert!(o.is_animating(c.received_at));
    }
    #[test]
    fn jitter_eases_only_received_sub_degree_remainder_and_reaches_exact_sample() {
        let mut o=DisplayObserver::default();
        let t=Instant::now();
        let a=sample(1,1,500.2,t);
        let b=sample(1,2,500.8,t+Duration::from_millis(500));
        o.observe_at(Some(a),t);
        assert_eq!(o.presentation_for(a,t),a.temp_f);
        assert!(o.observe_at(Some(b),b.received_at));
        assert_eq!(o.current(),Some(b));
        assert!(o.is_animating(b.received_at));
        let start=o.presentation_for(b,b.received_at);
        let middle=o.presentation_for(b,b.received_at+Duration::from_millis(40));
        let end=o.presentation_for(b,b.received_at+EASE_TIME);
        assert!(start<middle && middle<end);
        assert_eq!(end,b.temp_f);
        for v in [start,middle,end] {bound(v,b.temp_f);assert!((a.temp_f..=b.temp_f).contains(&v));}
        assert!(o.observe_at(Some(b),b.received_at+Duration::from_millis(40)));
        assert!(o.observe_at(Some(b),b.received_at+EASE_TIME));
        assert!(!o.is_animating(b.received_at+EASE_TIME));
        assert!(!o.observe_at(Some(b),b.received_at+Duration::from_millis(100)));
    }
    #[test]
    fn heating_and_cooling_medium_steps_are_bounded_large_steps_immediate() {
        let mut o=DisplayObserver::default();
        let t=Instant::now();
        let a=sample(1,1,480.,t);
        let b=sample(1,2,482.5,t+Duration::from_millis(500));
        let c=sample(1,3,480.5,t+Duration::from_millis(1000));
        let d=sample(1,4,510.,t+Duration::from_millis(1500));
        let e=sample(1,5,450.,t+Duration::from_millis(2000));
        o.observe_at(Some(a),t);
        o.observe_at(Some(b),b.received_at);
        let rise=o.presentation_for(b,b.received_at);
        assert!(rise>a.temp_f && rise<b.temp_f);bound(rise,b.temp_f);
        o.observe_at(Some(c),c.received_at);
        let fall=o.presentation_for(c,c.received_at);
        assert!(fall>c.temp_f && fall<b.temp_f);bound(fall,c.temp_f);
        for v in [d,e] {
            o.observe_at(Some(v),v.received_at);
            assert_eq!(o.presentation_for(v,v.received_at),v.temp_f);
            assert!(!o.is_animating(v.received_at));
        }
    }
    #[test]
    fn reversal_and_unseen_watch_sample_never_publish_prediction_or_stale_value() {
        let mut o=DisplayObserver::default();
        let t=Instant::now();
        let a=sample(1,1,500.,t);
        let b=sample(1,2,502.,t+Duration::from_millis(500));
        let c=sample(1,3,501.8,t+Duration::from_millis(510));
        o.observe_at(Some(a),t);
        o.observe_at(Some(b),b.received_at);
        assert_eq!(o.presentation_for(c,c.received_at),c.temp_f,"unseen watch is exact");
        o.observe_at(Some(c),c.received_at);
        for dt in [0,16,40,80] {
            let v=o.presentation_for(c,c.received_at+Duration::from_millis(dt));
            assert!((c.temp_f..=b.temp_f).contains(&v));bound(v,c.temp_f);
        }
        assert_eq!(o.current(),Some(c));
    }
    #[test]
    fn gaps_epoch_stale_invalid_and_nonmonotonic_time_reset() {
        let mut o=DisplayObserver::default();
        let t=Instant::now();
        let a=sample(1,1,500.,t);
        let gap=sample(1,2,501.,t+Duration::from_millis(1500));
        let fresh=sample(2,1,501.5,t+Duration::from_millis(1600));
        o.observe_at(Some(a),t);
        for v in [gap,fresh] {
            o.observe_at(Some(v),v.received_at);
            assert_eq!(o.presentation_for(v,v.received_at),v.temp_f);
            assert!(!o.is_animating(v.received_at));
        }
        let next=sample(2,2,502.,t+Duration::from_millis(1700));
        o.observe_at(Some(next),next.received_at);
        o.observe_at(Some(next),next.received_at+Duration::from_millis(20));
        o.observe_at(Some(next),next.received_at+Duration::from_millis(10));
        assert!(!o.is_animating(next.received_at+Duration::from_millis(10)));
        assert_eq!(o.presentation_for(next,next.received_at+Duration::from_millis(10)),next.temp_f);
        assert!(o.observe_at(Some(next),next.received_at+DISPLAY_TEMP_MAX_AGE));
        assert!(o.current().is_none());
        let invalid=sample(2,3,f64::NAN,t+Duration::from_secs(7));
        assert!(!o.observe_at(Some(invalid),invalid.received_at));
        assert!(o.current().is_none());
        assert!(!o.is_animating(invalid.received_at));
    }
    #[test]
    fn disconnected_snapshot_never_retains_old_visible_sample() {
        let mut o=DisplayObserver::default();
        let now=Instant::now();
        o.observe_at(Some(sample(1,2,500.,now)),now);
        assert!(o.update(&Snapshot::default(),&DisplayTemperatureState::default(),now));
        assert!(o.current().is_none());
        assert!(!o.is_animating(now));
    }
    #[test]
    fn regressing_or_contradictory_identity_does_not_resurrect_after_reset() {
        let mut o=DisplayObserver::default();
        let t=Instant::now();
        let newer=sample(3,2,501.,t);
        let older=sample(3,1,500.,t);
        let conflicting=sample(3,2,510.,t);
        o.observe_at(Some(newer),t);
        assert!(o.observe_at(Some(older),t));
        assert!(o.current().is_none());
        for bad in [older,conflicting,sample(2,99,500.,t)] {
            assert!(!o.observe_at(Some(bad),t));
            assert!(o.current().is_none());
        }
        let good=sample(3,3,502.,t+Duration::from_millis(10));
        assert!(o.observe_at(Some(good),good.received_at));
        assert_eq!(o.current(),Some(good));
        assert_eq!(o.presentation_for(good,good.received_at),good.temp_f);
    }

}
