#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include "whisper.h"
#include <cstring>

#define BIND(name) auto name = reinterpret_cast<decltype(&::name)>(GetProcAddress(dll, #name)); if (!name) return -1

extern "C" int decode_pcm(const wchar_t *runtime, const char *directory, const char *model, const char *prompt,
    int threads, int beam_width, const float *samples, int count, char *out, int capacity) {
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
    }
    return used;
}
