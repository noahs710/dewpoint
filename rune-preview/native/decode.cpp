#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include "whisper.h"
#include <cstring>
#include <cmath>

#define BIND(name) auto name = reinterpret_cast<decltype(&::name)>(GetProcAddress(dll, #name)); if (!name) return -1

extern "C" int decode_pcm(const wchar_t *runtime, const char *directory, const char *model, const char *prompt,
    int threads, int beam_width, const float *samples, int count, char *out, int capacity, float *score_mean, float *score_min, int *score_count) {
    *score_mean = *score_min = 0;
    *score_count = 0;
    // Only the explicitly supported, tier-selected search widths are admitted.
    if (beam_width != 5 && beam_width != 8) return -1;
    static whisper_context *ctx = nullptr;
    static HMODULE dll = nullptr;
    if (!dll) {
        if (!SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32 | LOAD_LIBRARY_SEARCH_USER_DIRS)
            || !AddDllDirectory(runtime)) return -1;
        dll = LoadLibraryW(L"whisper.dll");
        if (!dll) return -1;
        auto ggml = GetModuleHandleW(L"ggml.dll");
        if (!ggml) return -1;
        auto load = reinterpret_cast<void (*)(const char *)>(GetProcAddress(ggml, "ggml_backend_load_all_from_path"));
        if (!load) return -1;
        load(directory);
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
