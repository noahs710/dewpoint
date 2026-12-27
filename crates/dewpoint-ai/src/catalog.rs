//! Pinned local-AI artifacts. Nothing is bundled: models and runtimes are downloaded on demand
//! from immutable URLs and verified against the sizes and SHA-256 digests below.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ComponentKind {
    Runtime,
    Model,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ArchiveMember {
    pub archive_path: &'static str,
    pub installed_name: &'static str,
    pub installed_size: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Component {
    pub id: &'static str,
    pub label: &'static str,
    pub url: &'static str,
    pub size: u64,
    pub sha256: &'static str,
    pub kind: ComponentKind,
    pub dest: &'static str,
    pub members: &'static [ArchiveMember],
}

// Flattened member tables (archive path prefix differs per release zip).
const WHISPER_MEMBERS: &[ArchiveMember] = &[
    ArchiveMember { archive_path: "Release/whisper-cli.exe", installed_name: "whisper-cli.exe", installed_size: 500_736 },
    ArchiveMember { archive_path: "Release/whisper.dll", installed_name: "whisper.dll", installed_size: 1_315_840 },
    ArchiveMember { archive_path: "Release/ggml.dll", installed_name: "ggml.dll", installed_size: 62_464 },
    ArchiveMember { archive_path: "Release/ggml-base.dll", installed_name: "ggml-base.dll", installed_size: 730_112 },
    ArchiveMember { archive_path: "Release/ggml-cpu-alderlake.dll", installed_name: "ggml-cpu-alderlake.dll", installed_size: 1_020_928 },
    ArchiveMember { archive_path: "Release/ggml-cpu-cannonlake.dll", installed_name: "ggml-cpu-cannonlake.dll", installed_size: 1_064_448 },
    ArchiveMember { archive_path: "Release/ggml-cpu-cascadelake.dll", installed_name: "ggml-cpu-cascadelake.dll", installed_size: 1_069_056 },
    ArchiveMember { archive_path: "Release/ggml-cpu-haswell.dll", installed_name: "ggml-cpu-haswell.dll", installed_size: 1_021_952 },
    ArchiveMember { archive_path: "Release/ggml-cpu-icelake.dll", installed_name: "ggml-cpu-icelake.dll", installed_size: 1_069_056 },
    ArchiveMember { archive_path: "Release/ggml-cpu-sandybridge.dll", installed_name: "ggml-cpu-sandybridge.dll", installed_size: 1_051_136 },
    ArchiveMember { archive_path: "Release/ggml-cpu-skylakex.dll", installed_name: "ggml-cpu-skylakex.dll", installed_size: 1_064_448 },
    ArchiveMember { archive_path: "Release/ggml-cpu-sse42.dll", installed_name: "ggml-cpu-sse42.dll", installed_size: 854_016 },
    ArchiveMember { archive_path: "Release/ggml-cpu-x64.dll", installed_name: "ggml-cpu-x64.dll", installed_size: 859_136 },
];

const LLAMA_MEMBERS: &[ArchiveMember] = &[
    ArchiveMember { archive_path: "llama-mtmd-cli.exe", installed_name: "llama-mtmd-cli.exe", installed_size: 99_840 },
    ArchiveMember { archive_path: "llama.dll", installed_name: "llama.dll", installed_size: 4_723_200 },
    ArchiveMember { archive_path: "mtmd.dll", installed_name: "mtmd.dll", installed_size: 3_519_488 },
    ArchiveMember { archive_path: "llama-common.dll", installed_name: "llama-common.dll", installed_size: 8_960_000 },
    ArchiveMember { archive_path: "libomp.dll", installed_name: "libomp.dll", installed_size: 856_064 },
    ArchiveMember { archive_path: "ggml.dll", installed_name: "ggml.dll", installed_size: 78_848 },
    ArchiveMember { archive_path: "ggml-base.dll", installed_name: "ggml-base.dll", installed_size: 892_416 },
    ArchiveMember { archive_path: "ggml-cpu-alderlake.dll", installed_name: "ggml-cpu-alderlake.dll", installed_size: 1_547_264 },
    ArchiveMember { archive_path: "ggml-cpu-cannonlake.dll", installed_name: "ggml-cpu-cannonlake.dll", installed_size: 1_784_832 },
    ArchiveMember { archive_path: "ggml-cpu-cascadelake.dll", installed_name: "ggml-cpu-cascadelake.dll", installed_size: 1_752_576 },
    ArchiveMember { archive_path: "ggml-cpu-cooperlake.dll", installed_name: "ggml-cpu-cooperlake.dll", installed_size: 1_761_280 },
    ArchiveMember { archive_path: "ggml-cpu-haswell.dll", installed_name: "ggml-cpu-haswell.dll", installed_size: 1_555_968 },
    ArchiveMember { archive_path: "ggml-cpu-icelake.dll", installed_name: "ggml-cpu-icelake.dll", installed_size: 1_762_816 },
    ArchiveMember { archive_path: "ggml-cpu-ivybridge.dll", installed_name: "ggml-cpu-ivybridge.dll", installed_size: 1_421_824 },
    ArchiveMember { archive_path: "ggml-cpu-piledriver.dll", installed_name: "ggml-cpu-piledriver.dll", installed_size: 1_417_216 },
    ArchiveMember { archive_path: "ggml-cpu-sandybridge.dll", installed_name: "ggml-cpu-sandybridge.dll", installed_size: 1_393_664 },
    ArchiveMember { archive_path: "ggml-cpu-sapphirerapids.dll", installed_name: "ggml-cpu-sapphirerapids.dll", installed_size: 2_041_344 },
    ArchiveMember { archive_path: "ggml-cpu-skylakex.dll", installed_name: "ggml-cpu-skylakex.dll", installed_size: 1_776_128 },
    ArchiveMember { archive_path: "ggml-cpu-sse42.dll", installed_name: "ggml-cpu-sse42.dll", installed_size: 1_015_808 },
    ArchiveMember { archive_path: "ggml-cpu-x64.dll", installed_name: "ggml-cpu-x64.dll", installed_size: 1_003_520 },
    ArchiveMember { archive_path: "ggml-cpu-zen4.dll", installed_name: "ggml-cpu-zen4.dll", installed_size: 1_772_032 },
];

const WHISPER_BIN: &str = "bin/whisper";
const LLAMA_BIN: &str = "bin/llama";

pub const WHISPER_RUNTIME: &str = "whisper-runtime";
pub const WHISPER_MODEL: &str = "whisper-model";
pub const VISION_RUNTIME: &str = "vision-runtime";
pub const VISION_MODEL: &str = "vision-model";
pub const VISION_MMPROJ: &str = "vision-mmproj";

pub const COMPONENTS: &[Component] = &[
    Component {
        id: WHISPER_RUNTIME,
        label: "Whisper speech runtime",
        url: "https://github.com/ggml-org/whisper.cpp/releases/download/b5907/whisper-bin-x64.zip",
        size: 9_168_428,
        sha256: "ecca07b277d943e9b9f4712856a144b857271a6b333104e511e1988e80db582b",
        kind: ComponentKind::Runtime,
        dest: WHISPER_BIN,
        members: WHISPER_MEMBERS,
    },
    Component {
        id: WHISPER_MODEL,
        label: "Whisper tiny.en speech model",
        url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/5359861c739e955e79d9a303bcbc70fb988958b1/ggml-tiny.en-q8_0.bin",
        size: 43_550_795,
        sha256: "5bc2b3860aa151a4c6e7bb095e1fcce7cf12c7b020ca08dcec0c6d018bb7dd94",
        kind: ComponentKind::Model,
        dest: "models/whisper/ggml-tiny.en-q8_0.bin",
        members: &[],
    },
    Component {
        id: VISION_RUNTIME,
        label: "llama.cpp vision runtime",
        url: "https://github.com/ggml-org/llama.cpp/releases/download/b13731/llama-b13731-bin-win-cpu-x64.zip",
        size: 27_792_251,
        sha256: "39f6c4a3ef813a31f9fab7a39aeead035d79f6e988ec7e0de18d0be23fe82d70",
        kind: ComponentKind::Runtime,
        dest: LLAMA_BIN,
        members: LLAMA_MEMBERS,
    },
    Component {
        id: VISION_MODEL,
        label: "SmolVLM-256M vision model",
        url: "https://huggingface.co/ggml-org/SmolVLM-256M-Instruct-GGUF/resolve/b9e4379657e1450d04d02eec8e345667265b0a00/SmolVLM-256M-Instruct-Q8_0.gguf",
        size: 175_054_528,
        sha256: "2a31195d3769c0b0fd0a4906201666108834848db768af11de1d2cef7cd35e65",
        kind: ComponentKind::Model,
        dest: "models/vision/SmolVLM-256M-Instruct-Q8_0.gguf",
        members: &[],
    },
    Component {
        id: VISION_MMPROJ,
        label: "SmolVLM-256M vision projector",
        url: "https://huggingface.co/ggml-org/SmolVLM-256M-Instruct-GGUF/resolve/b9e4379657e1450d04d02eec8e345667265b0a00/mmproj-SmolVLM-256M-Instruct-Q8_0.gguf",
        size: 103_769_856,
        sha256: "7e943f7c53f0382a6fc41b6ee0c2def63ba4fded9ab8ed039cc9e2ab905e0edd",
        kind: ComponentKind::Model,
        dest: "models/vision/mmproj-SmolVLM-256M-Instruct-Q8_0.gguf",
        members: &[],
    },
];

pub fn component(id: &str) -> Option<&'static Component> {
    COMPONENTS.iter().find(|c| c.id == id)
}

pub fn total_download_bytes() -> u64 {
    COMPONENTS.iter().map(|c| c.size).sum()
}

pub fn total_disk_bytes() -> u64 {
    COMPONENTS
        .iter()
        .map(|c| match c.kind {
            ComponentKind::Model => c.size,
            ComponentKind::Runtime => c.members.iter().map(|m| m.installed_size).sum(),
        })
        .sum()
}

pub fn validate_catalog() -> Result<(), String> {
    for comp in COMPONENTS {
        if comp.url.len() < 9 || !comp.url.starts_with("https://") {
            return Err(format!("{}: URL must be HTTPS", comp.id));
        }
        if comp.sha256.len() != 64 || !comp.sha256.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()) {
            return Err(format!("{}: sha256 must be 64 lowercase hex characters", comp.id));
        }
        if comp.size == 0 {
            return Err(format!("{}: size must be non-zero", comp.id));
        }
        if comp.dest.contains("..") || comp.dest.starts_with('/') || comp.dest.starts_with('\\') {
            return Err(format!("{}: invalid destination", comp.id));
        }
        match comp.kind {
            ComponentKind::Runtime => {
                if comp.members.is_empty() {
                    return Err(format!("{}: runtime has no archive members", comp.id));
                }
                let mut names = std::collections::BTreeSet::new();
                for m in comp.members {
                    if m.installed_name.contains(['/', '\\', ':']) || m.archive_path.contains("..") {
                        return Err(format!("{}: invalid member {}", comp.id, m.installed_name));
                    }
                    if !names.insert(m.installed_name) {
                        return Err(format!("{}: duplicate member {}", comp.id, m.installed_name));
                    }
                    if m.installed_size == 0 {
                        return Err(format!("{}: member {} has zero size", comp.id, m.installed_name));
                    }
                }
            }
            ComponentKind::Model => {
                if !comp.members.is_empty() {
                    return Err(format!("{}: model components carry no archive members", comp.id));
                }
            }
        }
    }
    let mut ids = std::collections::BTreeSet::new();
    for comp in COMPONENTS {
        if !ids.insert(comp.id) {
            return Err(format!("duplicate component id {}", comp.id));
        }
    }
    Ok(())
}

pub fn whisper_cli(dir: &std::path::Path) -> std::path::PathBuf {
    dir.join(WHISPER_BIN).join("whisper-cli.exe")
}

pub fn whisper_model(dir: &std::path::Path) -> std::path::PathBuf {
    dir.join(component(WHISPER_MODEL).map(|c| c.dest).unwrap_or_default())
}

pub fn vision_cli(dir: &std::path::Path) -> std::path::PathBuf {
    dir.join(LLAMA_BIN).join("llama-mtmd-cli.exe")
}

pub fn vision_model(dir: &std::path::Path) -> std::path::PathBuf {
    dir.join(component(VISION_MODEL).map(|c| c.dest).unwrap_or_default())
}

pub fn vision_mmproj(dir: &std::path::Path) -> std::path::PathBuf {
    dir.join(component(VISION_MMPROJ).map(|c| c.dest).unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_is_consistent_and_sizes_are_pinned() {
        validate_catalog().unwrap();
        assert_eq!(COMPONENTS.len(), 5);
        assert_eq!(total_download_bytes(), 359_335_858);
        assert_eq!(total_disk_bytes(), 375_194_635);
        let whisper: u64 = component(WHISPER_RUNTIME).unwrap().members.iter().map(|m| m.installed_size).sum();
        assert_eq!(whisper, 11_683_328);
        let llama: u64 = component(VISION_RUNTIME).unwrap().members.iter().map(|m| m.installed_size).sum();
        assert_eq!(llama, 41_136_128);
        assert_eq!(component(WHISPER_RUNTIME).unwrap().members.len(), 13);
        assert_eq!(component(VISION_RUNTIME).unwrap().members.len(), 21);
        assert_eq!(component("missing"), None);
        for comp in COMPONENTS {
            if comp.kind == ComponentKind::Runtime {
                assert!(comp.members.iter().any(|m| m.installed_name.ends_with(".exe")));
            }
        }
    }
}
