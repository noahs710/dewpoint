//! Generic, unitless shape starters. These describe geometry only; there are
//! no recommended temperatures or durations and no physical-control actions.
//! Materialization requires explicitly supplied owner values and produces an
//! unsaved custom curve, validated by the existing core curve constraints.

use crate::curve::{Curve, Interp, Keyframe};
use crate::error::CoreError;
use crate::fields::{SAFE_TEMP_MAX_F, SAFE_TEMP_MIN_F, UI_DURATION_MAX_S, UI_DURATION_MIN_S};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CurveShape {
    Level,
    Rise,
    Fall,
    Arch,
    Valley,
}

/// A dimensionless geometry anchor, not a telemetry sample or setpoint.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShapePoint {
    pub time_fraction: f64,
    pub height_fraction: f64,
    /// Interpolation from this anchor to the next.
    pub interp: Interp,
}

const fn point(time_fraction: f64, height_fraction: f64, interp: Interp) -> ShapePoint {
    ShapePoint { time_fraction, height_fraction, interp }
}

const LEVEL: [ShapePoint; 2] = [point(0.0, 0.0, Interp::Linear), point(1.0, 0.0, Interp::Linear)];
const RISE: [ShapePoint; 2] = [point(0.0, 0.0, Interp::Linear), point(1.0, 1.0, Interp::Linear)];
const FALL: [ShapePoint; 2] = [point(0.0, 1.0, Interp::Linear), point(1.0, 0.0, Interp::Linear)];
const ARCH: [ShapePoint; 3] = [point(0.0, 0.0, Interp::Smooth), point(0.5, 1.0, Interp::Smooth), point(1.0, 0.0, Interp::Linear)];
const VALLEY: [ShapePoint; 3] = [point(0.0, 1.0, Interp::Smooth), point(0.5, 0.0, Interp::Smooth), point(1.0, 1.0, Interp::Linear)];

impl CurveShape {
    pub const ALL: [Self; 5] = [Self::Level, Self::Rise, Self::Fall, Self::Arch, Self::Valley];

    /// Stable UI identity, deliberately distinct from persistent curve IDs.
    pub const fn key(self) -> &'static str {
        match self {
            Self::Level => "level",
            Self::Rise => "rise",
            Self::Fall => "fall",
            Self::Arch => "arch",
            Self::Valley => "valley",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Level => "Level",
            Self::Rise => "Rise",
            Self::Fall => "Fall",
            Self::Arch => "Arch",
            Self::Valley => "Valley",
        }
    }

    pub const fn description(self) -> &'static str {
        match self {
            Self::Level => "A constant level from beginning to end.",
            Self::Rise => "A straight rising line.",
            Self::Fall => "A straight falling line.",
            Self::Arch => "A smooth rise and return, with one midpoint maximum.",
            Self::Valley => "A smooth fall and return, with one midpoint minimum.",
        }
    }

    pub const fn normalized_points(self) -> &'static [ShapePoint] {
        match self {
            Self::Level => &LEVEL,
            Self::Rise => &RISE,
            Self::Fall => &FALL,
            Self::Arch => &ARCH,
            Self::Valley => &VALLEY,
        }
    }

    /// Instantiate a geometry-only starter using explicit owner inputs, never
    /// a suggested device setting. For Level supply the same value twice; for
    /// all other shapes `high_f` must be strictly greater than `low_f`.
    /// No number is auto-clamped, and the result is neither saved nor run.
    pub fn materialize(self, low_f: f64, high_f: f64, duration_s: f64) -> Result<Curve, CoreError> {
        if ![low_f, high_f].into_iter().all(|v| v.is_finite() && (SAFE_TEMP_MIN_F..=SAFE_TEMP_MAX_F).contains(&v)) {
            return Err(CoreError::Invalid(format!("both levels must be finite and within {SAFE_TEMP_MIN_F}..{SAFE_TEMP_MAX_F} F")));
        }
        if !duration_s.is_finite() || !(UI_DURATION_MIN_S..=UI_DURATION_MAX_S).contains(&duration_s) {
            return Err(CoreError::Invalid(format!("duration must be {UI_DURATION_MIN_S}..{UI_DURATION_MAX_S} seconds")));
        }
        if self == Self::Level {
            if low_f != high_f {
                return Err(CoreError::Invalid("Level requires one value (matching low and high)".into()));
            }
        } else if low_f >= high_f {
            return Err(CoreError::Invalid("high level must be greater than low level".into()));
        }
        let keyframes = self.normalized_points().iter().map(|p| {
            // Keep owner-specified endpoints exactly rather than relying on
            // floating-point subtraction/addition to reproduce the high value.
            let temp_f = if p.height_fraction == 0.0 { low_f } else if p.height_fraction == 1.0 { high_f }
                else { low_f + (high_f - low_f) * p.height_fraction };
            Keyframe::new(p.time_fraction * duration_s, temp_f, p.interp)
        }).collect();
        let curve = Curve::new("", self.label(), keyframes, duration_s).with_description(self.description());
        curve.validate()?;
        Ok(curve)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::StoreData;

    #[test]
    fn exactly_five_distinct_unitless_shapes() {
        assert_eq!(CurveShape::ALL.map(CurveShape::label), ["Level", "Rise", "Fall", "Arch", "Valley"]);
        assert_eq!(CurveShape::ALL.map(CurveShape::key), ["level", "rise", "fall", "arch", "valley"]);
        for (index, shape) in CurveShape::ALL.into_iter().enumerate() {
            let points = shape.normalized_points();
            assert_eq!(points.first().unwrap().time_fraction, 0.0);
            assert_eq!(points.last().unwrap().time_fraction, 1.0);
            assert!(points.iter().all(|p| (0.0..=1.0).contains(&p.time_fraction) && (0.0..=1.0).contains(&p.height_fraction)));
            assert!(points.windows(2).all(|w| w[0].time_fraction < w[1].time_fraction));
            for other in CurveShape::ALL.into_iter().skip(index + 1) {
                assert_ne!(points, other.normalized_points());
            }
        }
    }

    #[test]
    fn materialized_curves_preserve_owner_endpoints_and_existing_limits() {
        let low = SAFE_TEMP_MIN_F;
        let high = SAFE_TEMP_MAX_F;
        for duration_s in [UI_DURATION_MIN_S, UI_DURATION_MAX_S] {
            for shape in CurveShape::ALL {
                let upper = if shape == CurveShape::Level { low } else { high };
                let curve = shape.materialize(low, upper, duration_s).unwrap();
                assert!(curve.id.is_empty() && !curve.builtin && curve.created_at.is_empty());
                assert_eq!(curve.duration_s, duration_s);
                assert_eq!(curve.keyframes.first().unwrap().t, 0.0);
                assert_eq!(curve.keyframes.last().unwrap().t, duration_s);
                assert_eq!(curve.min_temp(), low);
                assert_eq!(curve.max_temp(), upper);
                assert_eq!(curve.keyframes.len(), shape.normalized_points().len());
                curve.validate().unwrap();
                assert!(curve.keyframes.iter().zip(shape.normalized_points()).all(|(k, p)| k.interp == p.interp));
                for i in 0..=32 {
                    let value = curve.sample(duration_s * f64::from(i) / 32.0);
                    assert!((low..=upper).contains(&value));
                }
            }
        }
        let duration = UI_DURATION_MAX_S;
        assert_eq!(CurveShape::Rise.materialize(low, high, duration).unwrap().sample(0.0), low);
        assert_eq!(CurveShape::Rise.materialize(low, high, duration).unwrap().sample(duration), high);
        assert_eq!(CurveShape::Fall.materialize(low, high, duration).unwrap().sample(0.0), high);
        assert_eq!(CurveShape::Fall.materialize(low, high, duration).unwrap().sample(duration), low);
        assert_eq!(CurveShape::Arch.materialize(low, high, duration).unwrap().sample(duration / 2.0), high);
        assert_eq!(CurveShape::Valley.materialize(low, high, duration).unwrap().sample(duration / 2.0), low);
    }

    #[test]
    fn rejects_nonfinite_reversed_or_out_of_range_owner_numbers_without_clamping() {
        let low = SAFE_TEMP_MIN_F;
        let high = SAFE_TEMP_MAX_F;
        let duration = UI_DURATION_MIN_S;
        for shape in CurveShape::ALL {
            let upper = if shape == CurveShape::Level { low } else { high };
            for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, SAFE_TEMP_MIN_F - 1.0, SAFE_TEMP_MAX_F + 1.0] {
                assert!(shape.materialize(bad, upper, duration).is_err());
                assert!(shape.materialize(low, bad, duration).is_err());
            }
            for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, UI_DURATION_MIN_S - 1.0, UI_DURATION_MAX_S + 1.0] {
                assert!(shape.materialize(low, upper, bad).is_err());
            }
            if shape == CurveShape::Level {
                assert!(shape.materialize(low, high, duration).is_err());
            } else {
                assert!(shape.materialize(low, low, duration).is_err());
                assert!(shape.materialize(high, low, duration).is_err());
            }
        }
    }

    #[test]
    fn starters_do_not_modify_legacy_factory_curves_or_owner_library() {
        let mut store = StoreData::default();
        let legacy = Curve::builtin_presets();
        assert_eq!(legacy.len(), 10);
        let mut edited = legacy[0].clone();
        edited.name = "Owner edited legacy fixture".into();
        let edited = store.upsert_curve_preset(edited).unwrap();
        let mut custom = CurveShape::Level.materialize(SAFE_TEMP_MIN_F, SAFE_TEMP_MIN_F, UI_DURATION_MIN_S).unwrap();
        custom.id = "owner-curve-fixture".into();
        custom.name = "Owner custom fixture".into();
        store.upsert_curve(custom.clone()).unwrap();
        let before = serde_json::to_vec(&store).unwrap();
        for shape in CurveShape::ALL {
            let high = if shape == CurveShape::Level { SAFE_TEMP_MIN_F } else { SAFE_TEMP_MAX_F };
            let draft = shape.materialize(SAFE_TEMP_MIN_F, high, UI_DURATION_MIN_S).unwrap();
            assert!(draft.id.is_empty() && !draft.builtin);
        }
        assert_eq!(serde_json::to_vec(&store).unwrap(), before);
        assert_eq!(store.find_curve(&edited.id), Some(edited));
        assert_eq!(store.find_curve(&custom.id), Some(custom));
        assert_eq!(Curve::builtin_presets(), legacy);
    }
}
