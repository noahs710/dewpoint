//! Preference and local qualification evidence for the resident Whisper worker.
//! Qualification is not permission to capture audio and never qualifies TTS.
//! The native worker independently verifies all pinned artifacts, exact local
//! device and driver, current dedicated budget, backend placement, and prewarm.

use crate::catalog::{self, SpeechModel};
use serde::Deserialize;
use serde_json::Value;
use std::{
    fs,
    io::Read,
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};

const MAX_RECORD_BYTES: u64 = 16 * 1024;
const MAX_QUALIFICATION_AGE_S: u64 = 30 * 24 * 60 * 60;
const MIB: u64 = 1024 * 1024;
const MAX_AUTO_PEAK_BYTES: u64 = 512 * MIB;
const SMALL_MAX_AUTO_PEAK_BYTES: u64 = 1024 * MIB;
// Small's independent Radeon file-only witness measured a peak of 882,511,872
// bytes. ceil(peak * 1.25) + 128 MiB is the minimum, never a universal bound.
const SMALL_MINIMUM_RESERVE_BYTES: u64 = 1_237_357_568;

pub const fn minimum_vulkan_reserve(model: SpeechModel) -> u64 {
    match model {
        SpeechModel::TinyFast => 472_880_128,
        SpeechModel::BaseBalanced => 610_178_048,
        SpeechModel::SmallAccuracy => SMALL_MINIMUM_RESERVE_BYTES,
    }
}

pub const fn vulkan_budget_divisor(model: SpeechModel) -> u64 {
    match model {
        SpeechModel::TinyFast | SpeechModel::BaseBalanced => 20,
        SpeechModel::SmallAccuracy => 10,
    }
}
pub const RUNTIME_MANIFEST_SHA256: &str =
    "F157027EDFADC8812D859DA3D5825A699665EBBC8069876528B3876C121768D3";
pub const GPU_DLL_SHA256: &str = "CBCBF3172BAC93E648976FEB9568EEB0633F0665EFE2F1ED9141A3240CE0EC5B";
pub const QUALIFICATION_FILE: &str = "voice-vulkan-qualification.json";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SpeechAcceleration {
    #[default]
    Auto,
    Cpu,
    Gpu,
}

impl SpeechAcceleration {
    pub const ALL: [Self; 3] = [Self::Auto, Self::Cpu, Self::Gpu];
    pub fn id(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Cpu => "cpu",
            Self::Gpu => "gpu",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::Cpu => "CPU",
            Self::Gpu => "GPU",
        }
    }
    pub(crate) fn from_saved(value: Option<&Value>) -> Self {
        match value {
            None => Self::Auto,
            Some(v) => match v.as_str() {
                Some("auto") => Self::Auto,
                Some("gpu") => Self::Gpu,
                _ => Self::Cpu,
            },
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Qualification {
    version: u32,
    runtime_manifest_sha256: String,
    gpu_dll_sha256: String,
    adapter_key: String,
    tiers: Vec<Tier>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Tier {
    model_id: String,
    model_sha256: String,
    peak_bytes: u64,
    reserve_bytes: u64,
    measured_budget_bytes: u64,
    completed_runs: u32,
    qualified_at_unix_s: u64,
}

/// Local-only evidence; never emit adapter identifiers in user-facing errors.
pub struct QualifiedVulkan {
    pub adapter_key: String,
    pub reserve_bytes: u64,
}

fn plain_file(path: &Path) -> bool {
    let Ok(m) = fs::symlink_metadata(path) else {
        return false;
    };
    if !m.is_file() || m.file_type().is_symlink() || m.len() > MAX_RECORD_BYTES {
        return false;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if m.file_attributes() & 0x400 != 0 {
            return false;
        }
    }
    true
}

fn valid_key(key: &str) -> bool {
    let parts = key.split('-').collect::<Vec<_>>();
    parts.len() == 5
        && parts.iter().zip([8, 8, 8, 32, 32]).all(|(p, n)| {
            p.len() == n
                && p.bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        })
        && parts[3].bytes().any(|b| b != b'0')
        && parts[4].bytes().any(|b| b != b'0')
}

fn read_qualification(dir: &Path) -> Result<Qualification, &'static str> {
    let path = dir.join(QUALIFICATION_FILE);
    if !plain_file(&path) {
        return Err("Local Vulkan qualification missing or invalid.");
    }
    let file = fs::File::open(path).map_err(|_| "Local Vulkan qualification unavailable.")?;
    let mut data = Vec::new();
    file.take(MAX_RECORD_BYTES + 1)
        .read_to_end(&mut data)
        .map_err(|_| "Local Vulkan qualification unreadable.")?;
    if data.len() as u64 > MAX_RECORD_BYTES {
        return Err("Local Vulkan qualification exceeds its bound.");
    }
    serde_json::from_slice(&data).map_err(|_| "Local Vulkan qualification is not valid.")
}

fn validate(
    qualification: Qualification,
    model: SpeechModel,
    preference: SpeechAcceleration,
    now: u64,
) -> Result<QualifiedVulkan, &'static str> {
    if preference == SpeechAcceleration::Cpu {
        return Err("CPU selected.");
    }
    let minimum_reserve = minimum_vulkan_reserve(model);
    let budget_divisor = vulkan_budget_divisor(model);
    let max_auto_peak = match model {
        SpeechModel::TinyFast | SpeechModel::BaseBalanced => MAX_AUTO_PEAK_BYTES,
        SpeechModel::SmallAccuracy => SMALL_MAX_AUTO_PEAK_BYTES,
    };
    if qualification.version != 1
        || !qualification
            .runtime_manifest_sha256
            .eq_ignore_ascii_case(RUNTIME_MANIFEST_SHA256)
        || !qualification
            .gpu_dll_sha256
            .eq_ignore_ascii_case(GPU_DLL_SHA256)
        || !valid_key(&qualification.adapter_key)
        || qualification.tiers.len() > 3
    {
        return Err("Local Vulkan qualification does not match the pinned runtime.");
    }
    let expected_hash = catalog::component(model.model_id())
        .ok_or("Whisper model pin unavailable.")?
        .sha256;
    let mut entries = qualification
        .tiers
        .into_iter()
        .filter(|tier| tier.model_id == model.model_id());
    let tier = entries
        .next()
        .ok_or("Selected Whisper tier has no local GPU qualification.")?;
    if entries.next().is_some()
        || !tier.model_sha256.eq_ignore_ascii_case(expected_hash)
        || tier.completed_runs < 2
        || tier.peak_bytes == 0
        || tier.measured_budget_bytes == 0
        || now
            .checked_sub(tier.qualified_at_unix_s)
            .is_none_or(|age| age > MAX_QUALIFICATION_AGE_S)
    {
        return Err("Selected Whisper tier has missing, stale or mismatched GPU evidence.");
    }
    // Observed peak is evidence from bounded synthetic runs, not a universal
    // upper bound. Actual native budget and backend receipt are independently
    // rechecked immediately before the only worker owns the microphone.
    let required_reserve =
        (u128::from(tier.peak_bytes) * 125).div_ceil(100) + u128::from(128 * MIB);
    if tier.reserve_bytes < minimum_reserve
        || u128::from(tier.reserve_bytes) < required_reserve
        || tier.reserve_bytes > tier.measured_budget_bytes / budget_divisor
    {
        return Err("Qualified GPU memory reserve is not conservative.");
    }
    if preference == SpeechAcceleration::Auto
        && tier.peak_bytes > max_auto_peak.min(tier.measured_budget_bytes / budget_divisor)
    {
        return Err("Measured GPU footprint is too large for Auto.");
    }
    Ok(QualifiedVulkan {
        adapter_key: qualification.adapter_key,
        reserve_bytes: tier.reserve_bytes,
    })
}

pub fn qualify(
    dir: &Path,
    model: SpeechModel,
    preference: SpeechAcceleration,
) -> Result<QualifiedVulkan, &'static str> {
    if preference == SpeechAcceleration::Cpu {
        return Err("CPU selected.");
    }
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| "Local clock cannot validate qualification.")?
        .as_secs();
    validate(read_qualification(dir)?, model, preference, now)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn fixture(model: SpeechModel) -> Value {
        let (peak, reserve, budget) = if model == SpeechModel::SmallAccuracy {
            (882_511_872, SMALL_MINIMUM_RESERVE_BYTES, 16_168_480_768)
        } else { (128*MIB, 700*MIB, 16*1024*MIB) };
        json!({"version":1,"runtime_manifest_sha256":RUNTIME_MANIFEST_SHA256,"gpu_dll_sha256":GPU_DLL_SHA256,
            "adapter_key":"00001002-00000001-00000001-00000000000000000000000000000001-00000000000000000000000000000002",
            "tiers":[{"model_id":model.model_id(),"model_sha256":catalog::component(model.model_id()).unwrap().sha256,
                "peak_bytes":peak,"reserve_bytes":reserve,"measured_budget_bytes":budget,
                "completed_runs":2,"qualified_at_unix_s":100}]})
    }
    fn check(doc: Value, model: SpeechModel, preference: SpeechAcceleration, now: u64) -> bool {
        validate(serde_json::from_value(doc).unwrap(), model, preference, now).is_ok()
    }
    #[test]
    fn default_preference_and_invalid_legacy_value() {
        assert_eq!(
            SpeechAcceleration::from_saved(None),
            SpeechAcceleration::Auto
        );
        assert_eq!(
            SpeechAcceleration::from_saved(Some(&json!("gpu"))),
            SpeechAcceleration::Gpu
        );
        assert_eq!(
            SpeechAcceleration::from_saved(Some(&json!("unexpected"))),
            SpeechAcceleration::Cpu
        );
    }
    #[test]
    fn qualified_models_are_exact_and_time_bounded() {
        let tiny = SpeechModel::TinyFast;
        let doc = fixture(tiny);
        assert!(check(doc.clone(), tiny, SpeechAcceleration::Auto, 100));
        assert!(!check(
            doc.clone(),
            SpeechModel::BaseBalanced,
            SpeechAcceleration::Gpu,
            100
        ));
        assert!(!check(
            doc.clone(),
            SpeechModel::SmallAccuracy,
            SpeechAcceleration::Gpu,
            100
        ));
        assert!(!check(doc.clone(), tiny, SpeechAcceleration::Gpu, 99));
        assert!(!check(
            doc.clone(),
            tiny,
            SpeechAcceleration::Gpu,
            100 + MAX_QUALIFICATION_AGE_S + 1
        ));
        let mut wrong = doc.clone();
        wrong["tiers"][0]["model_sha256"] = json!("bad");
        assert!(!check(wrong, tiny, SpeechAcceleration::Gpu, 100));
        let mut wrong = doc.clone();
        wrong["runtime_manifest_sha256"] = json!("bad");
        assert!(!check(wrong, tiny, SpeechAcceleration::Gpu, 100));
        let mut wrong = doc.clone();
        wrong["tiers"][0]["completed_runs"] = json!(1);
        assert!(!check(wrong, tiny, SpeechAcceleration::Gpu, 100));
        let mut wrong = doc.clone();
        wrong["tiers"][0]["measured_budget_bytes"] = json!(256 * MIB);
        assert!(!check(wrong, tiny, SpeechAcceleration::Gpu, 100));
        let mut wrong = doc;
        wrong["tiers"][0]["reserve_bytes"] = json!(129 * MIB);
        assert!(!check(wrong, tiny, SpeechAcceleration::Gpu, 100));
    }

    #[test]
    fn small_measured_reserve_and_auto_limits_are_separate_and_fail_closed() {
        let small = SpeechModel::SmallAccuracy;
        let doc = fixture(small);
        assert_eq!((882_511_872_u64 * 125).div_ceil(100) + 128 * MIB, SMALL_MINIMUM_RESERVE_BYTES);
        assert!(check(doc.clone(), small, SpeechAcceleration::Gpu, 100));
        assert!(check(doc.clone(), small, SpeechAcceleration::Auto, 100));
        assert!(!check(doc.clone(), small, SpeechAcceleration::Cpu, 100));
        let mut lower = doc.clone();
        lower["tiers"][0]["reserve_bytes"] = json!(SMALL_MINIMUM_RESERVE_BYTES - 1);
        assert!(!check(lower, small, SpeechAcceleration::Gpu, 100));
        let mut budget = doc.clone();
        budget["tiers"][0]["measured_budget_bytes"] = json!(SMALL_MINIMUM_RESERVE_BYTES * 10);
        assert!(check(budget.clone(), small, SpeechAcceleration::Auto, 100));
        budget["tiers"][0]["measured_budget_bytes"] = json!(SMALL_MINIMUM_RESERVE_BYTES * 10 - 1);
        assert!(!check(budget.clone(), small, SpeechAcceleration::Auto, 100));
        assert!(!check(budget, small, SpeechAcceleration::Gpu, 100));
        let mut high = doc.clone();
        high["tiers"][0]["peak_bytes"] = json!(SMALL_MAX_AUTO_PEAK_BYTES);
        high["tiers"][0]["reserve_bytes"] = json!((SMALL_MAX_AUTO_PEAK_BYTES * 125).div_ceil(100) + 128*MIB);
        assert!(check(high.clone(), small, SpeechAcceleration::Auto, 100));
        high["tiers"][0]["peak_bytes"] = json!(SMALL_MAX_AUTO_PEAK_BYTES + 1);
        high["tiers"][0]["reserve_bytes"] = json!(((SMALL_MAX_AUTO_PEAK_BYTES + 1) * 125).div_ceil(100) + 128*MIB);
        assert!(!check(high.clone(), small, SpeechAcceleration::Auto, 100));
        assert!(check(high, small, SpeechAcceleration::Gpu, 100));
        let mut missing = doc.clone();
        missing["tiers"] = json!([]);
        assert!(!check(missing, small, SpeechAcceleration::Auto, 100));
        let mut wrong = doc.clone();
        wrong["tiers"][0]["model_sha256"] = json!(catalog::component(SpeechModel::BaseBalanced.model_id()).unwrap().sha256);
        assert!(!check(wrong, small, SpeechAcceleration::Gpu, 100));
        let mut wrong = doc.clone();
        wrong["tiers"][0]["completed_runs"] = json!(1);
        assert!(!check(wrong, small, SpeechAcceleration::Gpu, 100));
        let mut wrong = doc.clone();
        wrong["gpu_dll_sha256"] = json!("wrong");
        assert!(!check(wrong, small, SpeechAcceleration::Auto, 100));
        let mut wrong = doc.clone();
        wrong["adapter_key"] = json!("00001002-00000001-00000001-00000000000000000000000000000000-00000000000000000000000000000002");
        assert!(!check(wrong, small, SpeechAcceleration::Auto, 100));
        let mut duplicate = doc.clone();
        duplicate["tiers"].as_array_mut().unwrap().push(doc["tiers"][0].clone());
        assert!(!check(duplicate, small, SpeechAcceleration::Auto, 100));
        assert!(!check(doc.clone(), small, SpeechAcceleration::Auto, 99));
        assert!(!check(doc, small, SpeechAcceleration::Auto, 100 + MAX_QUALIFICATION_AGE_S + 1));
    }

    #[test]
    fn small_policy_does_not_relax_tiny_or_base_and_three_tiers_are_bounded() {
        let small = SpeechModel::SmallAccuracy;
        let mut doc = fixture(small);
        for model in [SpeechModel::TinyFast, SpeechModel::BaseBalanced] {
            let tier = fixture(model);
            doc["tiers"].as_array_mut().unwrap().push(tier["tiers"][0].clone());
            let mut high = fixture(model);
            high["tiers"][0]["peak_bytes"] = json!(MAX_AUTO_PEAK_BYTES);
            high["tiers"][0]["reserve_bytes"] = json!((MAX_AUTO_PEAK_BYTES*125).div_ceil(100)+128*MIB);
            assert!(check(high.clone(), model, SpeechAcceleration::Auto, 100));
            high["tiers"][0]["peak_bytes"] = json!(MAX_AUTO_PEAK_BYTES + 1);
            high["tiers"][0]["reserve_bytes"] = json!(((MAX_AUTO_PEAK_BYTES+1)*125).div_ceil(100)+128*MIB);
            assert!(!check(high.clone(), model, SpeechAcceleration::Auto, 100));
            assert!(check(high, model, SpeechAcceleration::Gpu, 100));
            let mut reserve = fixture(model);
            reserve["tiers"][0]["reserve_bytes"] = json!(16*1024*MIB / 20 + 1);
            assert!(!check(reserve, model, SpeechAcceleration::Gpu, 100));
        }
        for model in [SpeechModel::TinyFast, SpeechModel::BaseBalanced, small] {
            assert!(check(doc.clone(), model, SpeechAcceleration::Auto, 100));
        }
        let duplicate = doc["tiers"][0].clone();
        doc["tiers"].as_array_mut().unwrap().push(duplicate);
        assert!(!check(doc, small, SpeechAcceleration::Gpu, 100));
    }

}
