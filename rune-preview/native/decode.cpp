#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include "whisper.h"
#include <cstring>
#include <cmath>
#include <cstdint>
#include <string>

#define BIND(name) auto name = reinterpret_cast<decltype(&::name)>(GetProcAddress(dll, #name)); if (!name) return -1

// A worker process owns exactly one pinned runtime and resident context.
static whisper_context *ctx = nullptr;
static HMODULE dll = nullptr;

static int load_runtime(const wchar_t *runtime, const char *directory, bool explicit_path) {
    if (dll || !SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32 | LOAD_LIBRARY_SEARCH_USER_DIRS)
        || !AddDllDirectory(runtime)) return -1;
    if (explicit_path) {
        std::wstring path(runtime); path += L"\\whisper.dll";
        dll = LoadLibraryExW(path.c_str(), nullptr, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR |
            LOAD_LIBRARY_SEARCH_SYSTEM32 | LOAD_LIBRARY_SEARCH_USER_DIRS);
    } else {
        dll = LoadLibraryW(L"whisper.dll");
    }
    if (!dll) return -1;
    auto ggml = GetModuleHandleW(L"ggml.dll");
    if (!ggml) return -1;
    auto load = reinterpret_cast<void (*)(const char *)>(GetProcAddress(ggml, "ggml_backend_load_all_from_path"));
    if (!load) return -1;
    load(directory);
    return 0;
}

struct PlacementReceipt { bool weights = false; bool backend = false; bool conflict = false; };
static void placement_log(enum ggml_log_level, const char *text, void *userdata) {
    auto& r = *static_cast<PlacementReceipt *>(userdata);
    if (!text) return;
    if (std::strstr(text, "whisper_model_load:") && std::strstr(text, "total size =")) {
        if (std::strstr(text, "Vulkan0 total size =")) r.weights = true;
        else r.conflict = true;
    }
    if (std::strstr(text, "whisper_backend_init_gpu: using ")) {
        if (std::strstr(text, "whisper_backend_init_gpu: using Vulkan0 backend")) r.backend = true;
        else r.conflict = true;
    }
}

using Witness = int (*)(const char *, char *, size_t, uint64_t *, uint64_t *, uint64_t *);
static Witness gpu_witness = nullptr;
static char gpu_description[256]{};
static std::string gpu_key;
static uint64_t gpu_reserve = 0;
static uint64_t gpu_budget_divisor = 0;
static int gpu_expected_beam = 0;

// ABI values must match Rust's explicit vulkan_model_tier(SpeechModel).
// Beam width is a distinct decoding parameter, never used to choose reserve.
struct VulkanTierPolicy { uint64_t minimum; uint64_t budget_divisor; int beam; const char *filename; };
static constexpr VulkanTierPolicy vulkan_tier_policy(int tier) {
    switch (tier) {
    case 1: return {472880128,20,8,"ggml-tiny.en-q8_0.bin"};
    case 2: return {610178048,20,5,"ggml-base.en.bin"};
    // Small measured peak 882,511,872 bytes, reserve ceil(125%) + 128 MiB.
    case 3: return {1237357568,10,5,"ggml-small.en.bin"};
    default: return {0,0,0,nullptr};
    }
}
constexpr uint64_t gib = uint64_t{1024}*1024*1024;
static constexpr bool budget_admissible(uint64_t reserve, uint64_t divisor,
    uint64_t budget, uint64_t usage, uint64_t dedicated, bool after_warm) {
    // Division avoids overflow and subtraction happens only after bounds checks.
    if (!divisor || !dedicated || usage > budget || reserve > dedicated/divisor
        || reserve > budget/divisor || budget-usage < 2*gib) return false;
    return after_warm ? usage <= reserve : reserve <= budget-usage-2*gib;
}
static_assert(vulkan_tier_policy(1).budget_divisor == 20 && vulkan_tier_policy(2).budget_divisor == 20,
    "Tiny/Base remain limited to 5 percent budget");
static_assert(vulkan_tier_policy(3).minimum == (882511872ULL*125+99)/100+128ULL*1024*1024,
    "Small reserve must match measured peak and headroom");
static_assert(vulkan_tier_policy(2).beam == vulkan_tier_policy(3).beam &&
    vulkan_tier_policy(2).minimum != vulkan_tier_policy(3).minimum,
    "Base/Small beam cannot identify the model");
static_assert(vulkan_tier_policy(3).budget_divisor == 10 && vulkan_tier_policy(4).minimum == 0,
    "Small has explicit 10 percent budget and unknown tiers are denied");
static_assert(budget_admissible(1237357568,10,16168480768ULL,882511872,16*gib,true),
    "Small measured warm allocation fits reserve and headroom");
static_assert(!budget_admissible(1237357568,10,12373575679ULL,0,16*gib,false) &&
    !budget_admissible(1237357568,10,16*gib,0,12373575679ULL,false),
    "Both fresh budget and dedicated capacity must admit reserve");
static_assert(!budget_admissible(1237357568,10,16*gib,1237357569,16*gib,true) &&
    !budget_admissible(1237357568,10,16*gib,14*gib,16*gib,false),
    "Warm reserve and 2 GiB fresh headroom stay enforced");
static_assert(!budget_admissible(1237357568,20,16168480768ULL,0,16*gib,false),
    "Do not reinterpret Small reserve as a Tiny/Base selection");

static constexpr bool model_matches_policy(const char *model, VulkanTierPolicy policy) {
    if (!model || !policy.filename) return false;
    const char *basename = model;
    for (const char *p=model; *p; ++p) if (*p=='/' || *p=='\\') basename=p+1;
    const char *expected=policy.filename;
    while (*basename && *basename==*expected) { ++basename; ++expected; }
    return *basename==*expected;
}
static_assert(model_matches_policy("fixture/ggml-small.en.bin",vulkan_tier_policy(3)) &&
    model_matches_policy("fixture\\ggml-base.en.bin",vulkan_tier_policy(2)),
    "Exact model basename on either path separator");
static_assert(!model_matches_policy("fixture/ggml-base.en.bin",vulkan_tier_policy(3)) &&
    !model_matches_policy("fixture/ggml-small.en.bin.bak",vulkan_tier_policy(3)),
    "Reject mismatched tier and ambiguous model name before allocating");

static int check_vulkan_budget(bool after_warm) {
    char key[128]{};
    uint64_t budget=0, usage=0, dedicated=0;
    if (!gpu_witness || gpu_witness(gpu_description,key,sizeof(key),&budget,&usage,&dedicated) != 0 ||
        gpu_key != key || usage > budget || !dedicated) return -1;
    // Conservative measured-qualification reserve, never a nominal model size.
    // At startup reserve is incremental; after warmup current use must fit it.
    if (!budget_admissible(gpu_reserve,gpu_budget_divisor,budget,usage,dedicated,after_warm)) return -1;
    return 0;
}

extern "C" int prepare_vulkan_pcm(const wchar_t *runtime, const char *directory,
    const char *model, const char *expected_key, uint64_t reserve, int model_tier) {
    const auto policy = vulkan_tier_policy(model_tier);
    // Rust verifies and holds the exact model pin; the native boundary also
    // rejects tier/name mismatch before loading runtime or allocating VRAM.
    if (ctx || dll || !expected_key || !policy.minimum || reserve < policy.minimum
        || !model_matches_policy(model,policy) || load_runtime(runtime,directory,true) != 0) return -1;
    auto vk = GetModuleHandleW(L"ggml-vulkan.dll");
    if (!vk) return -1;
    auto count = reinterpret_cast<int (*)()>(GetProcAddress(vk,"ggml_backend_vk_get_device_count"));
    auto description = reinterpret_cast<void (*)(int,char*,size_t)>(GetProcAddress(vk,"ggml_backend_vk_get_device_description"));
    auto memory = reinterpret_cast<void (*)(int,size_t*,size_t*)>(GetProcAddress(vk,"ggml_backend_vk_get_device_memory"));
    if (!count || !description || !memory || count() != 1) return -1;
    description(0,gpu_description,sizeof(gpu_description));
    if (!gpu_description[0] || gpu_description[sizeof(gpu_description)-1]) return -1;
    size_t free=0,total=0; memory(0,&free,&total);
    if (!total || free >= total || free < 2*gib || reserve > free-2*gib) return -1;
    std::wstring path(runtime);path += L"\\dewpoint-whisper-vk-witness.dll";
    auto witness_dll = LoadLibraryExW(path.c_str(),nullptr,LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR |
        LOAD_LIBRARY_SEARCH_SYSTEM32 | LOAD_LIBRARY_SEARCH_USER_DIRS);
    if (!witness_dll) return -1;
    gpu_witness = reinterpret_cast<Witness>(GetProcAddress(witness_dll,"dewpoint_vk_witness"));
    gpu_key = expected_key;gpu_reserve = reserve;
    gpu_budget_divisor=policy.budget_divisor;gpu_expected_beam=policy.beam;
    if (check_vulkan_budget(false) != 0) return -1;
    BIND(whisper_context_default_params);
    BIND(whisper_init_from_file_with_params);
    BIND(whisper_log_set);
    BIND(whisper_free);
    auto opts = whisper_context_default_params();opts.use_gpu=true;opts.gpu_device=0;opts.flash_attn=true;
    PlacementReceipt receipt{};
    whisper_log_set(placement_log,&receipt);
    ctx = whisper_init_from_file_with_params(model,opts);
    whisper_log_set(nullptr,nullptr);
    if (!ctx || !receipt.backend || !receipt.weights || receipt.conflict) {
        if (ctx) whisper_free(ctx);ctx=nullptr;return -1;
    }
    return 0;
}

extern "C" int confirm_vulkan_prewarm() { return ctx && gpu_witness ? check_vulkan_budget(true) : -1; }

extern "C" int decode_pcm(const wchar_t *runtime, const char *directory, const char *model, const char *prompt,
    int threads, int beam_width, const float *samples, int count, char *out, int capacity, float *score_mean, float *score_min, int *score_count) {
    *score_mean = *score_min = 0;
    *score_count = 0;
    if ((beam_width != 5 && beam_width != 8) || (gpu_witness && beam_width != gpu_expected_beam)) return -1;
    if (!ctx) {
        if (load_runtime(runtime,directory,false) != 0) return -1;
        BIND(whisper_context_default_params);
        BIND(whisper_init_from_file_with_params);
        auto opts = whisper_context_default_params();
        opts.use_gpu = false;
        opts.flash_attn = true;
        ctx = whisper_init_from_file_with_params(model, opts);
        if (!ctx) return -1;
    }
    BIND(whisper_full_default_params);
    BIND(whisper_full);
    BIND(whisper_full_n_segments);
    BIND(whisper_full_get_segment_text);
    // Optional telemetry only. A missing export or invalid value never alters
    // the transcript or causes a second inference.
    auto n_tokens = reinterpret_cast<decltype(&::whisper_full_n_tokens)>(GetProcAddress(dll, "whisper_full_n_tokens"));
    auto token_id = reinterpret_cast<decltype(&::whisper_full_get_token_id)>(GetProcAddress(dll, "whisper_full_get_token_id"));
    auto token_p = reinterpret_cast<decltype(&::whisper_full_get_token_p)>(GetProcAddress(dll, "whisper_full_get_token_p"));
    auto token_eot = reinterpret_cast<decltype(&::whisper_token_eot)>(GetProcAddress(dll, "whisper_token_eot"));
    bool scores_valid = n_tokens && token_id && token_p && token_eot;
    const auto first_special = scores_valid ? token_eot(ctx) : 0;
    double total = 0.0;
    float minimum = 1.0f;
    int scored = 0;
    auto p = whisper_full_default_params(WHISPER_SAMPLING_BEAM_SEARCH);
    p.greedy.best_of = whisper_full_default_params(WHISPER_SAMPLING_GREEDY).greedy.best_of;
    p.beam_search.beam_size = beam_width;
    p.n_threads = threads;
    p.no_context = true;
    p.print_progress = p.print_realtime = p.print_timestamps = p.print_special = false;
    p.no_timestamps = true;
    p.language = "en";
    p.initial_prompt = prompt;
    if (whisper_full(ctx, p, samples, count)) return -1;
    int used = 0;
    for (int i = 0; i < whisper_full_n_segments(ctx); ++i) {
        const char *text = whisper_full_get_segment_text(ctx, i);
        if (!text) return -1;
        auto n = strlen(text);
        if (n >= static_cast<size_t>(capacity - used)) return -1;
        memcpy(out + used, text, n);
        used += static_cast<int>(n);
        out[used++] = '\n';
        if (scores_valid) {
            const int tokens = n_tokens(ctx, i);
            for (int j = 0; j < tokens; ++j) {
                const auto id = token_id(ctx, i, j);
                if (id >= first_special) continue; // not spoken text tokens
                const float probability = token_p(ctx, i, j);
                if (id < 0 || !std::isfinite(probability) || probability < 0 || probability > 1 || scored == 16384) {
                    scores_valid = false;
                    break;
                }
                total += probability;
                if (probability < minimum) minimum = probability;
                ++scored;
            }
        }
    }
    if (scores_valid && scored > 0) {
        *score_mean = static_cast<float>(total / scored);
        *score_min = minimum;
        *score_count = scored;
    }
    return used;
}
