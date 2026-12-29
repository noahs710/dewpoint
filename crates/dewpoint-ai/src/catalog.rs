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

/// Exact members of the pinned whisper.cpp b5907 Windows x64 archive (SHA-256 above).
pub const WHISPER_MEMBER_HASHES: &[(&str, &str)] = &[
    ("whisper-cli.exe", "5d6dfed3346283b7deda6059540903c9fcffb438bdb9691dbbef8703215e74ab"),
    ("whisper.dll", "9b97c86cc0980bf630c673916b2ab7a3f8f591bc8ed59361210d21d111b61e79"),
    ("ggml.dll", "854b3c776bf7b5dfe12dc64206a81fece241582d49adff87346b934e1f006361"),
    ("ggml-base.dll", "8d39c07aa87336605b9f635a620dca54717a05ee469a0a8360a98548c13f79f0"),
    ("ggml-cpu-alderlake.dll", "ad8f82b0844638d32ae3430164253c2959c6ced3df91dfe537bf4a4659a78192"),
    ("ggml-cpu-cannonlake.dll", "ee77279108cabd969f343d59e1b276cd4865e253fd9a95ff2964a3ffc8deb1e1"),
    ("ggml-cpu-cascadelake.dll", "5fc36128c3fd4bdd9695a15a6fb107f0ddae8dfdfff5ebeb2c164cb86fab6c44"),
    ("ggml-cpu-haswell.dll", "4f73242546d21ac9d969d7f0b65b59425b6735f200a282217e4bcdb1241b7412"),
    ("ggml-cpu-icelake.dll", "0c81fb0c1eb667d16704db6769746452204765948e0acccf5a4ac0c24d48de87"),
    ("ggml-cpu-sandybridge.dll", "7359322839c10611644a5f4905ae2bf94727f0d75199f7952c0156bbc07428a4"),
    ("ggml-cpu-skylakex.dll", "1677c24c9dfc47e78af1a23151c39d7275198bc6195c6d3c6b303ab845527d48"),
    ("ggml-cpu-sse42.dll", "12750ca1f363f89aac65897eec07e263f529fd4935d0ee12922663c7904b95e2"),
    ("ggml-cpu-x64.dll", "c693e520294a5c4c664676d32a5adbd4dd4afc737abd7f722299833d46807ad1"),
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

const VULKAN_MEMBERS: &[ArchiveMember] = &[
    ArchiveMember { archive_path: "ggml-vulkan.dll", installed_name: "ggml-vulkan.dll", installed_size: 8553984 },
    ArchiveMember { archive_path: "ggml-cpu-sapphirerapids.dll", installed_name: "ggml-cpu-sapphirerapids.dll", installed_size: 2041344 },
    ArchiveMember { archive_path: "ggml-cpu-piledriver.dll", installed_name: "ggml-cpu-piledriver.dll", installed_size: 1417216 },
    ArchiveMember { archive_path: "ggml-cpu-icelake.dll", installed_name: "ggml-cpu-icelake.dll", installed_size: 1762816 },
    ArchiveMember { archive_path: "ggml-cpu-skylakex.dll", installed_name: "ggml-cpu-skylakex.dll", installed_size: 1776128 },
    ArchiveMember { archive_path: "ggml-cpu-sse42.dll", installed_name: "ggml-cpu-sse42.dll", installed_size: 1015808 },
    ArchiveMember { archive_path: "llama-mtmd-cli.exe", installed_name: "llama-mtmd-cli.exe", installed_size: 99840 },
    ArchiveMember { archive_path: "ggml-cpu-alderlake.dll", installed_name: "ggml-cpu-alderlake.dll", installed_size: 1547264 },
    ArchiveMember { archive_path: "ggml-cpu-haswell.dll", installed_name: "ggml-cpu-haswell.dll", installed_size: 1555968 },
    ArchiveMember { archive_path: "ggml-cpu-cascadelake.dll", installed_name: "ggml-cpu-cascadelake.dll", installed_size: 1752576 },
    ArchiveMember { archive_path: "ggml-cpu-x64.dll", installed_name: "ggml-cpu-x64.dll", installed_size: 1003520 },
    ArchiveMember { archive_path: "ggml.dll", installed_name: "ggml.dll", installed_size: 78848 },
    ArchiveMember { archive_path: "llama-common.dll", installed_name: "llama-common.dll", installed_size: 8960000 },
    ArchiveMember { archive_path: "libomp.dll", installed_name: "libomp.dll", installed_size: 856064 },
    ArchiveMember { archive_path: "ggml-base.dll", installed_name: "ggml-base.dll", installed_size: 892416 },
    ArchiveMember { archive_path: "ggml-cpu-zen4.dll", installed_name: "ggml-cpu-zen4.dll", installed_size: 1772032 },
    ArchiveMember { archive_path: "ggml-cpu-cannonlake.dll", installed_name: "ggml-cpu-cannonlake.dll", installed_size: 1784832 },
    ArchiveMember { archive_path: "mtmd.dll", installed_name: "mtmd.dll", installed_size: 3519488 },
    ArchiveMember { archive_path: "llama.dll", installed_name: "llama.dll", installed_size: 4723200 },
    ArchiveMember { archive_path: "ggml-cpu-sandybridge.dll", installed_name: "ggml-cpu-sandybridge.dll", installed_size: 1393664 },
    ArchiveMember { archive_path: "ggml-cpu-ivybridge.dll", installed_name: "ggml-cpu-ivybridge.dll", installed_size: 1421824 },
    ArchiveMember { archive_path: "ggml-cpu-cooperlake.dll", installed_name: "ggml-cpu-cooperlake.dll", installed_size: 1761280 },
];

pub const VULKAN_MEMBER_HASHES: &[(&str, &str)] = &[
    ("ggml-vulkan.dll", "460591e81e1878bc1b09173400bb3ebfd3fdc29c6827e7a41ba0e3dbc44830ef"),
    ("ggml-cpu-sapphirerapids.dll", "04a23fcbe35dc3527265bec3c22ed448a86112d615cd97e66c2ba480f97a9be1"),
    ("ggml-cpu-piledriver.dll", "22e5efd1ca9addd1a243a47bae2d25c6dcb9a2473ef42317932a4726060a3c06"),
    ("ggml-cpu-icelake.dll", "e7343d80e8f892bbe19ba2706b265919d1dc41b6bb80c180ba6891cba80cc52c"),
    ("ggml-cpu-skylakex.dll", "7f07e423489a3749039dca4940a6fdb2d6de8deeccd43d07848d735a15159fb4"),
    ("ggml-cpu-sse42.dll", "0977136e6aceb6e958d36fa6dd6a1d0b3fe6f16f4eaf81ff9148219d64f0c062"),
    ("llama-mtmd-cli.exe", "8e4375502926263e0fe34ce35bb14fcdb238db4c7c2820281e0e6c4dda2c2e6e"),
    ("ggml-cpu-alderlake.dll", "94c2e35cc4258440ac0608a726f1a6f1fdafb8b372ee69edff9263973cf39f81"),
    ("ggml-cpu-haswell.dll", "048437cc22fdd1bdacb121e9cfe61494a2e2b03e4bd61ad0b012f4d8067f5656"),
    ("ggml-cpu-cascadelake.dll", "b84b7b147c1e2d4e63b948aaa6e04205625b3b841ac65277692649db04eb1d08"),
    ("ggml-cpu-x64.dll", "a49d9aafc545b538b3910d51dc3ff6757c50326fe203b0430e3466be2a39e758"),
    ("ggml.dll", "d295d5ece3609a7e367e7467567444cee30f4b8b7aed58d9e97d9a188aff9e46"),
    ("llama-common.dll", "527915275e0ec0db2d9161c32c24bebc27bf16cd54f09c8af5e98f9130f98cb6"),
    ("libomp.dll", "1e4222f195d84e7355109d778e751dfe3c085e42c947f7fe3d7853181329dd40"),
    ("ggml-base.dll", "e92f297a7157d3e6bb9d9deaf872f510c649aa46e1e85242690a8318f7fc2322"),
    ("ggml-cpu-zen4.dll", "8e7e4900e7e6018d1bdd4568a948351304d0c449f1cd782f3490aec773c3a852"),
    ("ggml-cpu-cannonlake.dll", "e1b7bf7fae63670282d94b726816554a0bfd1630a90029eea3ba2d064b729bc4"),
    ("mtmd.dll", "f0380c8b61e255e0fac4b6b1b9d9be125c88cf9635dbff1d41f632749dc91e31"),
    ("llama.dll", "0997c78fe85e9a6fdc6368347f04b753f783e19a440387d19d2543d1c3f24e2c"),
    ("ggml-cpu-sandybridge.dll", "386c7ab6b2b921810caf43bd34f5b1c8702540154a6d610b7999635d5afbd6be"),
    ("ggml-cpu-ivybridge.dll", "e8e3b2e665677d79a3f3504007fe097c0f599ed8a7bbb43d41d0c4d3916547a3"),
    ("ggml-cpu-cooperlake.dll", "57b9e7e7b983369e1afe1839517035d4b8d7f0803a5eb2097d8a52a92e4c3a3b"),
];

pub const VISION_VULKAN_RUNTIME: &str = "vision-vulkan-runtime";
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum VisionBackend {
    #[default] Cpu,
    Vulkan,
}
impl VisionBackend {
    pub const ALL: [Self; 2] = [Self::Cpu, Self::Vulkan];
    pub fn id(self) -> &'static str { match self { Self::Cpu => "cpu", Self::Vulkan => "vulkan-radeon" } }
    // Keep the persisted legacy ID for compatibility with existing installs.
    pub fn from_id(id: &str) -> Option<Self> { if id == "vulkan" { Some(Self::Vulkan) } else { Self::ALL.into_iter().find(|b| b.id() == id) } }
    pub fn label(self) -> &'static str { match self { Self::Cpu => "CPU (default)", Self::Vulkan => "Vulkan (single compatible GPU, experimental)" } }
    pub fn runtime_id(self) -> &'static str { match self { Self::Cpu => VISION_RUNTIME, Self::Vulkan => VISION_VULKAN_RUNTIME } }
}
const WHISPER_BIN: &str = "bin/whisper";
const LLAMA_BIN: &str = "bin/llama";

pub const WHISPER_RUNTIME: &str = "whisper-runtime";
pub const WHISPER_MODEL: &str = "whisper-model";
pub const WHISPER_BASE_MODEL: &str = "whisper-base-en";
pub const WHISPER_SMALL_MODEL: &str = "whisper-small-en";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SpeechModel {
    #[default] TinyFast,
    BaseBalanced,
    SmallAccuracy,
}
impl SpeechModel {
    pub const ALL: [Self; 3] = [Self::TinyFast, Self::BaseBalanced, Self::SmallAccuracy];
    pub fn id(self) -> &'static str { match self { Self::TinyFast => "tiny-fast", Self::BaseBalanced => "base-balanced", Self::SmallAccuracy => "small-accuracy" } }
    pub fn from_id(id: &str) -> Option<Self> { Self::ALL.into_iter().find(|m| m.id() == id) }
    pub fn label(self) -> &'static str { match self { Self::TinyFast => "Tiny Fast (tiny.en Q8)", Self::BaseBalanced => "Base Balanced (base.en F16)", Self::SmallAccuracy => "Small Accuracy (small.en F16)" } }
    pub fn required_ids(self) -> &'static [&'static str] {
        match self { Self::TinyFast => &[WHISPER_RUNTIME, WHISPER_MODEL], Self::BaseBalanced => &[WHISPER_RUNTIME, WHISPER_BASE_MODEL], Self::SmallAccuracy => &[WHISPER_RUNTIME, WHISPER_SMALL_MODEL] }
    }
    pub fn model_id(self) -> &'static str { self.required_ids()[1] }
    pub fn model_dest(self) -> &'static str { match self { Self::TinyFast => "models/whisper/ggml-tiny.en-q8_0.bin", Self::BaseBalanced => "models/whisper/ggml-base.en.bin", Self::SmallAccuracy => "models/whisper/ggml-small.en.bin" } }
}
pub const VISION_RUNTIME: &str = "vision-runtime";
pub const VISION_MODEL: &str = "vision-model";
pub const VISION_MMPROJ: &str = "vision-mmproj";
pub const VISION_DETAILED_MODEL: &str = "vision-detailed-model";
pub const VISION_DETAILED_MMPROJ: &str = "vision-detailed-mmproj";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum VisionModel {
    #[default] CompactExperimental,
    DetailedExperimental,
}
impl VisionModel {
    pub const ALL: [Self; 2] = [Self::CompactExperimental, Self::DetailedExperimental];
    pub fn id(self) -> &'static str { match self { Self::CompactExperimental => "compact-experimental", Self::DetailedExperimental => "detailed-experimental" } }
    pub fn from_id(id: &str) -> Option<Self> { Self::ALL.into_iter().find(|m| m.id() == id) }
    pub fn label(self) -> &'static str { match self { Self::CompactExperimental => "Compact Experimental (256M Q8)", Self::DetailedExperimental => "Detailed Experimental (SmolVLM2 2.2B Q4_K_M)" } }
    pub fn required_ids(self) -> &'static [&'static str] {
        match self {
            Self::CompactExperimental => &[VISION_RUNTIME, VISION_MODEL, VISION_MMPROJ],
            Self::DetailedExperimental => &[VISION_RUNTIME, VISION_DETAILED_MODEL, VISION_DETAILED_MMPROJ],
        }
    }
    pub fn model_id(self) -> &'static str { self.required_ids()[1] }
    pub fn projector_id(self) -> &'static str { self.required_ids()[2] }
    pub fn pair_ids(self) -> &'static [&'static str] { &self.required_ids()[1..] }
    pub fn required_ids_for(self, backend: VisionBackend) -> &'static [&'static str] {
        match (self, backend) {
            (_, VisionBackend::Cpu) => self.required_ids(),
            (Self::CompactExperimental, VisionBackend::Vulkan) => &[VISION_VULKAN_RUNTIME, VISION_MODEL, VISION_MMPROJ],
            (Self::DetailedExperimental, VisionBackend::Vulkan) => &[VISION_VULKAN_RUNTIME, VISION_DETAILED_MODEL, VISION_DETAILED_MMPROJ],
        }
    }
}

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

/// Optional immutable artifacts. Not part of the default five-component bundle.
/// Exact bytes and SHA256 verified against the upstream repository's LFS pointers.
pub const OPTIONAL_SPEECH_MODELS: &[Component] = &[
    Component {
        id: WHISPER_BASE_MODEL, label: "Whisper base.en F16",
        url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/c521a4b02f422512d734391fdf08bb08c0862f68/ggml-base.en.bin",
        size: 147_964_211, sha256: "a03779c86df3323075f5e796cb2ce5029f00ec8869eee3fdfb897afe36c6d002",
        kind: ComponentKind::Model, dest: "models/whisper/ggml-base.en.bin", members: &[],
    },
    Component {
        id: WHISPER_SMALL_MODEL, label: "Whisper small.en F16",
        url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/c521a4b02f422512d734391fdf08bb08c0862f68/ggml-small.en.bin",
        size: 487_614_201, sha256: "c6138d6d58ecc8322097e0f987c32f1be8bb0a18532a3f88f734d1bbf9c41e5d",
        kind: ComponentKind::Model, dest: "models/whisper/ggml-small.en.bin", members: &[],
    },
];

pub const OPTIONAL_VISION_MODELS: &[Component] = &[
    Component {
        id: VISION_DETAILED_MODEL, label: "SmolVLM2 2.2B Q4_K_M",
        url: "https://huggingface.co/ggml-org/SmolVLM2-2.2B-Instruct-GGUF/resolve/1bc3c9f74ceafd4c8d4411cc9cf188bba3798f91/SmolVLM2-2.2B-Instruct-Q4_K_M.gguf",
        size: 1_112_602_656, sha256: "0cf76814555b8665149075b74ab6b5c1d428ea1d3d01c1918c12012e8d7c9f58",
        kind: ComponentKind::Model, dest: "models/vision/SmolVLM2-2.2B-Instruct-Q4_K_M.gguf", members: &[],
    },
    Component {
        id: VISION_DETAILED_MMPROJ, label: "SmolVLM2 2.2B Q8 projector",
        url: "https://huggingface.co/ggml-org/SmolVLM2-2.2B-Instruct-GGUF/resolve/1bc3c9f74ceafd4c8d4411cc9cf188bba3798f91/mmproj-SmolVLM2-2.2B-Instruct-Q8_0.gguf",
        size: 592_523_200, sha256: "ae07ea1facd07dd3230c4483b63e8cda96c6944ad2481f33d531f79e892dd024",
        kind: ComponentKind::Model, dest: "models/vision/mmproj-SmolVLM2-2.2B-Instruct-Q8_0.gguf", members: &[],
    },
];

pub const OPTIONAL_VISION_RUNTIMES: &[Component] = &[
    Component {
        id: VISION_VULKAN_RUNTIME, label: "llama.cpp Vulkan vision runtime",
        url: "https://github.com/ggml-org/llama.cpp/releases/download/b13731/llama-b13731-bin-win-vulkan-x64.zip",
        size: 31_194_984, sha256: "6491e2f8e19dd9f1f6acf2c5944e01a6ff76cb9330ce0b915489d0b8aba68d19",
        kind: ComponentKind::Runtime, dest: "bin/llama-vulkan", members: VULKAN_MEMBERS,
    },
];
pub fn all_components() -> impl Iterator<Item = &'static Component> { COMPONENTS.iter().chain(OPTIONAL_SPEECH_MODELS).chain(OPTIONAL_VISION_MODELS).chain(OPTIONAL_VISION_RUNTIMES) }

pub fn component(id: &str) -> Option<&'static Component> {
    all_components().find(|c| c.id == id)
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
    for comp in all_components() {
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
    for comp in all_components() {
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
    vision_cli_for(dir, VisionBackend::Cpu)
}
pub fn vision_cli_for(dir: &std::path::Path, backend: VisionBackend) -> std::path::PathBuf {
    dir.join(component(backend.runtime_id()).expect("static runtime catalog").dest).join("llama-mtmd-cli.exe")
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
    fn vulkan_runtime_pin_has_distinct_directory_and_exact_members() {
        let runtime = component(VISION_VULKAN_RUNTIME).unwrap();
        assert_eq!(runtime.size, 31_194_984);
        assert_eq!(runtime.members.len(), 22);
        assert_eq!(runtime.members.len(), VULKAN_MEMBER_HASHES.len());
        for member in runtime.members {
            assert_eq!(member.archive_path, member.installed_name);
            let pin = VULKAN_MEMBER_HASHES.iter().find(|(name, _)| *name == member.installed_name).unwrap();
            assert_eq!(pin.1.len(), 64);
        }
        assert_ne!(vision_cli_for(std::path::Path::new("fixture"), VisionBackend::Cpu), vision_cli_for(std::path::Path::new("fixture"), VisionBackend::Vulkan));
        assert_eq!(VisionBackend::default(), VisionBackend::Cpu);
    }

    #[test]
    fn vision_tiers_require_complete_distinct_pinned_pairs() {
        let mut paths = std::collections::BTreeSet::new();
        for tier in VisionModel::ALL {
            assert_eq!(VisionModel::from_id(tier.id()), Some(tier));
            assert_eq!(tier.required_ids()[0], VISION_RUNTIME);
            for id in [tier.model_id(), tier.projector_id()] {
                let artifact = component(id).unwrap();
                assert!(paths.insert(artifact.dest));
                assert!(!artifact.url.contains("/resolve/main/"));
            }
        }
        assert_eq!(component(VISION_DETAILED_MODEL).unwrap().size + component(VISION_DETAILED_MMPROJ).unwrap().size, 1_705_125_856);
        assert_eq!(VisionModel::default(), VisionModel::CompactExperimental);
    }

    #[test]
    fn speech_tiers_have_immutable_distinct_model_paths_and_shared_runtime() {
        let mut paths = std::collections::BTreeSet::new();
        for model in SpeechModel::ALL {
            assert_eq!(SpeechModel::from_id(model.id()), Some(model));
            assert_eq!(model.required_ids()[0], WHISPER_RUNTIME);
            let artifact = component(model.model_id()).unwrap();
            assert_eq!(artifact.dest, model.model_dest());
            assert!(paths.insert(artifact.dest));
            assert!(!artifact.url.contains("/resolve/main/"));
        }
        assert_eq!(total_download_bytes(), 359_335_858);
        assert_eq!(component(WHISPER_BASE_MODEL).unwrap().size, 147_964_211);
        assert_eq!(component(WHISPER_SMALL_MODEL).unwrap().size, 487_614_201);
        assert_eq!(SpeechModel::default(), SpeechModel::TinyFast);
    }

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
