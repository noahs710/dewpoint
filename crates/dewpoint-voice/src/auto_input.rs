use std::fmt;

/// The fixed, short metering window reads scalars only. No alternate endpoint
/// is opened as a PCM capture stream, and no sound is retained by Auto.
pub(crate) const METER_WINDOWS: usize = 6;
pub(crate) const WINDOW_MS: u64 = 120;
const SIGNAL_FLOOR: f32 = 0.018;
const REQUIRED_WINDOWS: usize = 2;

#[derive(Debug, Clone)]
pub(crate) struct Observation {
    pub id: String,
    /// Exact available endpoint, verified eligible form factor and no mute/zero volume.
    pub available: bool,
    /// Missing/invalid scalar measurements cannot establish a quiet alternative.
    pub peaks: [Option<f32>; METER_WINDOWS],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AutoInputError {
    NoEligibleInput,
    AmbiguousIdentity,
    MeterUnavailable,
    NoSignal,
    AmbiguousSignal,
}
impl fmt::Display for AutoInputError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NoEligibleInput => "Auto found no available unmuted microphone/headset endpoint. Choose your microphone manually in Settings.",
            Self::AmbiguousIdentity => "Auto cannot distinguish microphone identities. Select an exact microphone in Settings.",
            Self::MeterUnavailable => "Auto cannot verify activity on every eligible microphone. Select an exact microphone in Settings.",
            Self::NoSignal => "Auto found no clear active microphone signal. Speak while enabling voice, or select your microphone manually. Some idle devices expose no peak level until another app opens them.",
            Self::AmbiguousSignal => "Auto found activity on multiple microphones. Select the microphone you intend to use in Settings.",
        })
    }
}

/// A single verified available voice endpoint is sufficient metadata. Otherwise
/// require sustained above-floor activity on exactly one eligible endpoint and
/// valid measurements on every candidate. Windows default status and names
/// are intentionally absent from this policy.
pub(crate) fn choose_auto_input(observations: &[Observation]) -> Result<String, AutoInputError> {
    let candidates: Vec<_> = observations.iter().filter(|o| o.available).collect();
    if candidates.is_empty() { return Err(AutoInputError::NoEligibleInput); }
    for (i, candidate) in candidates.iter().enumerate() {
        if candidate.id.trim().is_empty() || candidate.id.len() > 4096 || candidate.id.chars().any(char::is_control)
            || candidates[..i].iter().any(|other| other.id.eq_ignore_ascii_case(&candidate.id)) {
            return Err(AutoInputError::AmbiguousIdentity);
        }
    }
    if candidates.len() == 1 { return Ok(candidates[0].id.clone()); }
    let mut active = candidates.iter().filter(|o| o.peaks.iter().flatten().filter(|&&p| p >= SIGNAL_FLOOR).count() >= REQUIRED_WINDOWS);
    if candidates.iter().any(|c| c.peaks.iter().any(|p| !p.is_some_and(|v| v.is_finite() && (0. ..=1.).contains(&v)))) {
        return Err(AutoInputError::MeterUnavailable);
    }
    let winner = active.next().ok_or(AutoInputError::NoSignal)?;
    if active.next().is_some() { return Err(AutoInputError::AmbiguousSignal); }
    Ok(winner.id.clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn observation(id: &str, available: bool, peaks: [Option<f32>; METER_WINDOWS]) -> Observation {
        Observation { id: id.into(), available, peaks }
    }
    fn quiet(id: &str) -> Observation { observation(id,true,[Some(0.);METER_WINDOWS]) }
    fn speaking(id: &str) -> Observation { observation(id,true,[Some(0.),Some(0.21),Some(0.12),Some(0.),Some(0.01),Some(0.)]) }
    #[test]
    fn auto_single_verified_endpoint_does_not_need_activity_meter() {
        assert_eq!(choose_auto_input(&[observation("muted", false, [None; METER_WINDOWS]), observation("headset",true,[None;METER_WINDOWS])]), Ok("headset".into()));
        assert_eq!(choose_auto_input(&[]), Err(AutoInputError::NoEligibleInput));
        assert_eq!(choose_auto_input(&[observation("muted",false,[None;METER_WINDOWS])]), Err(AutoInputError::NoEligibleInput));
    }
    #[test]
    fn auto_multi_input_requires_unique_sustained_activity_and_complete_evidence() {
        // Ordering or a system default cannot influence selection.
        for rows in [[quiet("virtual"),speaking("headset")],[speaking("headset"),quiet("virtual")]] {
            assert_eq!(choose_auto_input(&rows),Ok("headset".into()));
        }
        assert_eq!(choose_auto_input(&[quiet("a"),quiet("b")]),Err(AutoInputError::NoSignal));
        assert_eq!(choose_auto_input(&[speaking("a"),speaking("b")]),Err(AutoInputError::AmbiguousSignal));
        assert_eq!(choose_auto_input(&[speaking("a"),observation("b",true,[None;METER_WINDOWS])]),Err(AutoInputError::MeterUnavailable));
        assert_eq!(choose_auto_input(&[speaking("a"),observation("b",true,[Some(f32::NAN);METER_WINDOWS])]),Err(AutoInputError::MeterUnavailable));
        assert_eq!(choose_auto_input(&[observation("click",true,[Some(0.8),Some(0.),Some(0.),Some(0.),Some(0.),Some(0.)]),quiet("b")]),Err(AutoInputError::NoSignal));
        assert_eq!(choose_auto_input(&[speaking("a"),quiet("A")]),Err(AutoInputError::AmbiguousIdentity));
    }
    #[test]
    fn meter_window_is_bounded_without_pcm() { assert_eq!(METER_WINDOWS as u64 * WINDOW_MS,720); }
}
