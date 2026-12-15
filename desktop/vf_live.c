/*
 * SPDX-FileCopyrightText: 2026 Voice Following Project contributors
 * SPDX-License-Identifier: GPL-3.0-only
 */
#include "vf_live.h"

#include <ctype.h>
#include <math.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#ifdef _WIN32

#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <mmsystem.h>

#define VF_LIVE_BUFFER_COUNT 6
#define VF_LIVE_BUFFER_SAMPLES 320
#define VF_LIVE_BUFFER_MS 20
#define VF_LIVE_PATH_CAPACITY 1024
#define VF_LIVE_GRAMMAR_CAPACITY 65536
#define VF_LIVE_GRAMMAR_PHRASES 320
#define VF_LIVE_GRAMMAR_LINE_CAPACITY 1024

typedef struct VoskModel VoskModel;
typedef struct VoskRecognizer VoskRecognizer;

typedef VoskModel *(__cdecl *vf_vosk_model_new_fn)(const char *path);
typedef void (__cdecl *vf_vosk_model_free_fn)(VoskModel *model);
typedef VoskRecognizer *(__cdecl *vf_vosk_recognizer_new_fn)(VoskModel *model,
                                                             float sample_rate);
typedef void (__cdecl *vf_vosk_recognizer_free_fn)(VoskRecognizer *recognizer);
typedef int (__cdecl *vf_vosk_accept_short_fn)(VoskRecognizer *recognizer,
                                               const short *data, int length);
typedef const char *(__cdecl *vf_vosk_result_fn)(VoskRecognizer *recognizer);
typedef void (__cdecl *vf_vosk_reset_fn)(VoskRecognizer *recognizer);
typedef void (__cdecl *vf_vosk_set_words_fn)(VoskRecognizer *recognizer, int words);
typedef void (__cdecl *vf_vosk_set_partial_words_fn)(VoskRecognizer *recognizer, int words);
typedef void (__cdecl *vf_vosk_set_grm_fn)(VoskRecognizer *recognizer, const char *grammar);
typedef void (__cdecl *vf_vosk_set_log_level_fn)(int level);

struct vf_live {
    HMODULE vosk_module;
    vf_vosk_model_new_fn model_new;
    vf_vosk_model_free_fn model_free;
    vf_vosk_recognizer_new_fn recognizer_new;
    vf_vosk_recognizer_free_fn recognizer_free;
    vf_vosk_accept_short_fn accept_short;
    vf_vosk_result_fn result;
    vf_vosk_result_fn partial_result;
    vf_vosk_result_fn final_result;
    vf_vosk_reset_fn recognizer_reset;
    vf_vosk_set_words_fn set_words;
    vf_vosk_set_partial_words_fn set_partial_words;
    vf_vosk_set_grm_fn set_grm;
    vf_vosk_set_log_level_fn set_log_level;

    VoskModel *model;
    VoskRecognizer *recognizer;
    HWAVEIN wave;
    HANDLE audio_event;
    HANDLE stop_event;
    HANDLE worker;
    WAVEHDR headers[VF_LIVE_BUFFER_COUNT];
    short pcm[VF_LIVE_BUFFER_COUNT][VF_LIVE_BUFFER_SAMPLES];

    CRITICAL_SECTION state_lock;
    vf_live_snapshot state;
    vf_live_transcript_callback callback;
    void *callback_user;
    char last_dispatched[256];
    int last_dispatched_final;
    LARGE_INTEGER performance_frequency;
};

static void copy_text(char *out, size_t capacity, const char *text) {
    if (out == NULL || capacity == 0u) return;
    if (text == NULL) text = "";
    size_t length = strlen(text);
    if (length >= capacity) length = capacity - 1u;
    memcpy(out, text, length);
    out[length] = '\0';
}

static void set_error(vf_live *live, const char *message) {
    if (live == NULL) return;
    EnterCriticalSection(&live->state_lock);
    copy_text(live->state.error, sizeof(live->state.error), message);
    LeaveCriticalSection(&live->state_lock);
}

static int join_path(char *out, size_t capacity, const char *directory, const char *name) {
    if (out == NULL || capacity == 0u || directory == NULL || name == NULL) return 0;
    size_t length = strlen(directory);
    const char *separator = length > 0u && (directory[length - 1u] == '\\' ||
                                           directory[length - 1u] == '/') ? "" : "\\";
    int written = snprintf(out, capacity, "%s%s%s", directory, separator, name);
    return written > 0 && (size_t)written < capacity;
}

static int load_symbol(HMODULE module, const char *name, void *out, size_t out_size) {
    FARPROC symbol = GetProcAddress(module, name);
    if (symbol == NULL || out == NULL || out_size != sizeof(symbol)) return 0;
    memcpy(out, &symbol, sizeof(symbol));
    return 1;
}

#define VF_LOAD_SYMBOL(live, field, exported_name) \
    load_symbol((live)->vosk_module, (exported_name), &(live)->field, sizeof((live)->field))

static int extract_json_string(const char *json, const char *key,
                               char *out, size_t capacity) {
    if (json == NULL || key == NULL || out == NULL || capacity == 0u) return 0;
    out[0] = '\0';
    char needle[64];
    int n = snprintf(needle, sizeof(needle), "\"%s\"", key);
    if (n <= 0 || (size_t)n >= sizeof(needle)) return 0;
    const char *cursor = strstr(json, needle);
    if (cursor == NULL) return 0;
    cursor += (size_t)n;
    while (*cursor == ' ' || *cursor == '\t' || *cursor == '\r' || *cursor == '\n') ++cursor;
    if (*cursor++ != ':') return 0;
    while (*cursor == ' ' || *cursor == '\t' || *cursor == '\r' || *cursor == '\n') ++cursor;
    if (*cursor++ != '"') return 0;

    size_t used = 0;
    while (*cursor != '\0' && *cursor != '"') {
        unsigned char value = (unsigned char)*cursor++;
        if (value == '\\' && *cursor != '\0') {
            unsigned char escaped = (unsigned char)*cursor++;
            if (escaped == 'n' || escaped == 'r' || escaped == 't') value = ' ';
            else if (escaped == '"' || escaped == '\\' || escaped == '/') value = escaped;
            else return 0;
        }
        if (used + 1u >= capacity) break;
        out[used++] = (char)value;
    }
    out[used] = '\0';
    return used > 0u;
}

static float level_db(const short *samples, size_t count) {
    if (samples == NULL || count == 0u) return -100.0f;
    double sum = 0.0;
    for (size_t i = 0; i < count; ++i) {
        double value = (double)samples[i] / 32768.0;
        sum += value * value;
    }
    double mean = sum / (double)count;
    if (mean < 1e-10) mean = 1e-10;
    return (float)(10.0 * log10(mean));
}

static uint64_t performance_us(vf_live *live) {
    LARGE_INTEGER now;
    if (live == NULL || live->performance_frequency.QuadPart <= 0 ||
        !QueryPerformanceCounter(&now)) return 0u;
    uint64_t frequency = (uint64_t)live->performance_frequency.QuadPart;
    uint64_t ticks = (uint64_t)now.QuadPart;
    return (ticks / frequency) * 1000000u +
           ((ticks % frequency) * 1000000u) / frequency;
}

static int append_grammar_phrase(char *json, size_t capacity, size_t *used,
                                 const char *phrase, size_t length,
                                 uint32_t *phrase_count) {
    if (json == NULL || used == NULL || phrase == NULL || phrase_count == NULL ||
        length == 0u || *phrase_count >= VF_LIVE_GRAMMAR_PHRASES) return 0;
    size_t required = length + (*phrase_count > 0u ? 3u : 2u);
    if (*used + required + 2u >= capacity) return 0;
    if (*phrase_count > 0u) json[(*used)++] = ',';
    json[(*used)++] = '"';
    memcpy(json + *used, phrase, length);
    *used += length;
    json[(*used)++] = '"';
    *phrase_count += 1u;
    return 1;
}

static size_t normalize_grammar_line(const char *text, size_t length,
                                     char *out, size_t capacity) {
    if (text == NULL || out == NULL || capacity == 0u) return 0u;
    size_t used = 0u;
    int pending_space = 0;
    for (size_t i = 0u; i < length && used + 1u < capacity; ++i) {
        unsigned char value = (unsigned char)text[i];
        if (value == '[') {
            size_t close = i + 1u;
            while (close < length && text[close] != ']') ++close;
            if (close < length) {
                i = close;
                pending_space = used > 0u;
                continue;
            }
        }
        int keep = value >= 0x80u || isalnum(value) || value == '\'';
        if (!keep) {
            pending_space = used > 0u;
            continue;
        }
        if (pending_space && used + 1u < capacity) out[used++] = ' ';
        pending_space = 0;
        out[used++] = value < 0x80u ? (char)tolower(value) : (char)value;
    }
    out[used] = '\0';
    return used;
}

static void publish_result(vf_live *live, const char *json, int is_final) {
    char text[256];
    if (!extract_json_string(json, is_final ? "text" : "partial", text, sizeof(text))) return;

    int dispatch = 0;
    EnterCriticalSection(&live->state_lock);
    if (strcmp(text, live->last_dispatched) != 0 || (is_final && !live->last_dispatched_final)) {
        copy_text(live->last_dispatched, sizeof(live->last_dispatched), text);
        live->last_dispatched_final = is_final;
        if (is_final) copy_text(live->state.final_text, sizeof(live->state.final_text), text);
        else copy_text(live->state.partial, sizeof(live->state.partial), text);
        live->state.model_results += 1u;
        dispatch = 1;
    }
    LeaveCriticalSection(&live->state_lock);

    if (dispatch && live->callback != NULL) {
        live->callback(live->callback_user, text, strlen(text), is_final);
    }
}

static DWORD WINAPI capture_worker(LPVOID parameter) {
    vf_live *live = (vf_live *)parameter;
    HANDLE events[2] = { live->stop_event, live->audio_event };
    for (;;) {
        DWORD wait = WaitForMultipleObjects(2, events, FALSE, INFINITE);
        if (wait == WAIT_OBJECT_0) break;
        if (wait != WAIT_OBJECT_0 + 1u) {
            set_error(live, "attesa microfono fallita");
            break;
        }

        for (size_t i = 0; i < VF_LIVE_BUFFER_COUNT; ++i) {
            WAVEHDR *header = &live->headers[i];
            if ((header->dwFlags & WHDR_DONE) == 0u) continue;
            int sample_count = (int)(header->dwBytesRecorded / sizeof(short));
            if (sample_count > 0) {
                float db = level_db((const short *)header->lpData, (size_t)sample_count);
                uint64_t processing_start = performance_us(live);
                int complete = live->accept_short(live->recognizer,
                                                  (const short *)header->lpData,
                                                  sample_count);
                const char *json = complete != 0
                    ? live->result(live->recognizer)
                    : live->partial_result(live->recognizer);
                uint64_t processing_end = performance_us(live);
                uint64_t processing_us = processing_end >= processing_start
                    ? processing_end - processing_start : 0u;
                EnterCriticalSection(&live->state_lock);
                live->state.pcm_samples += (uint64_t)sample_count;
                live->state.audio_chunks += 1u;
                live->state.model_processing_us += processing_us;
                if (processing_us > live->state.model_peak_us) {
                    live->state.model_peak_us = processing_us;
                }
                live->state.input_level_db = db;
                LeaveCriticalSection(&live->state_lock);
                publish_result(live, json, complete != 0);
            }
            header->dwBytesRecorded = 0u;
            if (waveInAddBuffer(live->wave, header, sizeof(*header)) != MMSYSERR_NOERROR) {
                set_error(live, "riaccodamento buffer microfono fallito");
                SetEvent(live->stop_event);
                break;
            }
        }
    }
    return 0;
}

int vf_live_create(vf_live **out, const char *runtime_directory,
                   const char *model_directory,
                   vf_live_transcript_callback callback, void *callback_user,
                   char *error, size_t error_capacity) {
    if (out == NULL || runtime_directory == NULL || model_directory == NULL) return -1;
    *out = NULL;
    if (error != NULL && error_capacity > 0u) error[0] = '\0';

    vf_live *live = (vf_live *)calloc(1u, sizeof(*live));
    if (live == NULL) return -1;
    InitializeCriticalSection(&live->state_lock);
    live->callback = callback;
    live->callback_user = callback_user;
    (void)QueryPerformanceFrequency(&live->performance_frequency);
    live->state.input_level_db = -100.0f;
    live->state.audio_buffer_ms = VF_LIVE_BUFFER_MS;
    live->state.audio_device_available = waveInGetNumDevs() > 0u ? 1 : 0;
    copy_text(live->state.description, sizeof(live->state.description),
              "Vosk 0.3.45 + vosk-model-small-it-0.22 (Apache-2.0, baseline parlato)");

    char dll_path[VF_LIVE_PATH_CAPACITY];
    if (!join_path(dll_path, sizeof(dll_path), runtime_directory, "libvosk.dll")) {
        copy_text(error, error_capacity, "percorso runtime Vosk troppo lungo");
        vf_live_destroy(live);
        return -1;
    }
    live->vosk_module = LoadLibraryExA(dll_path, NULL, LOAD_WITH_ALTERED_SEARCH_PATH);
    if (live->vosk_module == NULL) {
        copy_text(error, error_capacity, "libvosk.dll o dipendenze non caricabili");
        vf_live_destroy(live);
        return -1;
    }

    if (!VF_LOAD_SYMBOL(live, model_new, "vosk_model_new") ||
        !VF_LOAD_SYMBOL(live, model_free, "vosk_model_free") ||
        !VF_LOAD_SYMBOL(live, recognizer_new, "vosk_recognizer_new") ||
        !VF_LOAD_SYMBOL(live, recognizer_free, "vosk_recognizer_free") ||
        !VF_LOAD_SYMBOL(live, accept_short, "vosk_recognizer_accept_waveform_s") ||
        !VF_LOAD_SYMBOL(live, result, "vosk_recognizer_result") ||
        !VF_LOAD_SYMBOL(live, partial_result, "vosk_recognizer_partial_result") ||
        !VF_LOAD_SYMBOL(live, final_result, "vosk_recognizer_final_result") ||
        !VF_LOAD_SYMBOL(live, recognizer_reset, "vosk_recognizer_reset") ||
        !VF_LOAD_SYMBOL(live, set_words, "vosk_recognizer_set_words") ||
        !VF_LOAD_SYMBOL(live, set_partial_words, "vosk_recognizer_set_partial_words") ||
        !VF_LOAD_SYMBOL(live, set_grm, "vosk_recognizer_set_grm") ||
        !VF_LOAD_SYMBOL(live, set_log_level, "vosk_set_log_level")) {
        copy_text(error, error_capacity, "ABI Vosk 0.3.45 incompleta");
        vf_live_destroy(live);
        return -1;
    }

    live->set_log_level(-1);
    live->model = live->model_new(model_directory);
    if (live->model == NULL) {
        copy_text(error, error_capacity, "modello Vosk italiano non caricabile");
        vf_live_destroy(live);
        return -1;
    }
    live->recognizer = live->recognizer_new(live->model, 16000.0f);
    if (live->recognizer == NULL) {
        copy_text(error, error_capacity, "riconoscitore Vosk non inizializzabile");
        vf_live_destroy(live);
        return -1;
    }
    /* Il prodotto usa soltanto text/partial: le liste temporizzate aumentano JSON e CPU. */
    live->set_words(live->recognizer, 0);
    live->set_partial_words(live->recognizer, 0);
    live->state.model_loaded = 1;
    *out = live;
    return 0;
}

static void release_wave(vf_live *live) {
    if (live == NULL) return;
    if (live->wave != NULL) {
        for (size_t i = 0; i < VF_LIVE_BUFFER_COUNT; ++i) {
            if ((live->headers[i].dwFlags & WHDR_PREPARED) != 0u) {
                (void)waveInUnprepareHeader(live->wave, &live->headers[i],
                                            sizeof(live->headers[i]));
            }
        }
        (void)waveInClose(live->wave);
        live->wave = NULL;
    }
    if (live->worker != NULL) { CloseHandle(live->worker); live->worker = NULL; }
    if (live->audio_event != NULL) { CloseHandle(live->audio_event); live->audio_event = NULL; }
    if (live->stop_event != NULL) { CloseHandle(live->stop_event); live->stop_event = NULL; }
}

int vf_live_start_capture(vf_live *live) {
    if (live == NULL || live->model == NULL || live->recognizer == NULL) return -1;
    EnterCriticalSection(&live->state_lock);
    int already_active = live->state.capture_active;
    live->state.error[0] = '\0';
    LeaveCriticalSection(&live->state_lock);
    if (already_active) return 0;
    if (waveInGetNumDevs() == 0u) { set_error(live, "nessun microfono disponibile"); return -1; }

    live->audio_event = CreateEventA(NULL, FALSE, FALSE, NULL);
    live->stop_event = CreateEventA(NULL, TRUE, FALSE, NULL);
    if (live->audio_event == NULL || live->stop_event == NULL) {
        set_error(live, "creazione eventi audio fallita");
        release_wave(live);
        return -1;
    }

    WAVEFORMATEX format;
    memset(&format, 0, sizeof(format));
    format.wFormatTag = WAVE_FORMAT_PCM;
    format.nChannels = 1u;
    format.nSamplesPerSec = 16000u;
    format.wBitsPerSample = 16u;
    format.nBlockAlign = (WORD)(format.nChannels * format.wBitsPerSample / 8u);
    format.nAvgBytesPerSec = format.nSamplesPerSec * format.nBlockAlign;

    MMRESULT opened = waveInOpen(&live->wave, WAVE_MAPPER, &format,
                                 (DWORD_PTR)live->audio_event, 0u, CALLBACK_EVENT);
    if (opened != MMSYSERR_NOERROR) {
        set_error(live, "apertura microfono predefinito fallita");
        release_wave(live);
        return -1;
    }

    memset(live->headers, 0, sizeof(live->headers));
    for (size_t i = 0; i < VF_LIVE_BUFFER_COUNT; ++i) {
        live->headers[i].lpData = (LPSTR)live->pcm[i];
        live->headers[i].dwBufferLength = sizeof(live->pcm[i]);
        if (waveInPrepareHeader(live->wave, &live->headers[i], sizeof(live->headers[i])) != MMSYSERR_NOERROR ||
            waveInAddBuffer(live->wave, &live->headers[i], sizeof(live->headers[i])) != MMSYSERR_NOERROR) {
            set_error(live, "preparazione buffer microfono fallita");
            (void)waveInReset(live->wave);
            release_wave(live);
            return -1;
        }
    }

    live->worker = CreateThread(NULL, 0u, capture_worker, live, 0u, NULL);
    if (live->worker == NULL || waveInStart(live->wave) != MMSYSERR_NOERROR) {
        set_error(live, "avvio cattura microfono fallito");
        if (live->stop_event != NULL) SetEvent(live->stop_event);
        (void)waveInReset(live->wave);
        if (live->worker != NULL) (void)WaitForSingleObject(live->worker, 5000u);
        release_wave(live);
        return -1;
    }
    EnterCriticalSection(&live->state_lock);
    live->state.capture_active = 1;
    LeaveCriticalSection(&live->state_lock);
    return 0;
}

void vf_live_stop_capture(vf_live *live) {
    if (live == NULL) return;
    EnterCriticalSection(&live->state_lock);
    int active = live->state.capture_active;
    LeaveCriticalSection(&live->state_lock);
    if (!active && live->wave == NULL) return;

    if (live->stop_event != NULL) SetEvent(live->stop_event);
    if (live->wave != NULL) {
        (void)waveInStop(live->wave);
        (void)waveInReset(live->wave);
    }
    if (live->worker != NULL) (void)WaitForSingleObject(live->worker, 5000u);
    release_wave(live);
    EnterCriticalSection(&live->state_lock);
    live->state.capture_active = 0;
    live->state.input_level_db = -100.0f;
    LeaveCriticalSection(&live->state_lock);
}

int vf_live_set_grammar(vf_live *live, const char *text, size_t length) {
    if (live == NULL || live->recognizer == NULL || live->set_grm == NULL ||
        text == NULL || length == 0u) return -1;
    vf_live_stop_capture(live);

    char *json = (char *)malloc(VF_LIVE_GRAMMAR_CAPACITY);
    if (json == NULL) return -1;
    size_t used = 0u;
    uint32_t phrases = 0u;
    json[used++] = '[';

    size_t cursor = 0u;
    while (cursor < length && phrases + 1u < VF_LIVE_GRAMMAR_PHRASES) {
        size_t line_start = cursor;
        while (cursor < length && text[cursor] != '\n' && text[cursor] != '\r') ++cursor;
        size_t line_length = cursor - line_start;
        while (cursor < length && (text[cursor] == '\n' || text[cursor] == '\r')) ++cursor;

        char normalized[VF_LIVE_GRAMMAR_LINE_CAPACITY];
        size_t normalized_length = normalize_grammar_line(text + line_start, line_length,
                                                          normalized, sizeof(normalized));
        if (normalized_length == 0u) continue;
        if (!append_grammar_phrase(json, VF_LIVE_GRAMMAR_CAPACITY, &used,
                                   normalized, normalized_length, &phrases)) break;

        size_t word_cursor = 0u;
        while (word_cursor < normalized_length && phrases + 1u < VF_LIVE_GRAMMAR_PHRASES) {
            while (word_cursor < normalized_length && normalized[word_cursor] == ' ') ++word_cursor;
            size_t word_start = word_cursor;
            while (word_cursor < normalized_length && normalized[word_cursor] != ' ') ++word_cursor;
            if (word_cursor > word_start &&
                !append_grammar_phrase(json, VF_LIVE_GRAMMAR_CAPACITY, &used,
                                       normalized + word_start, word_cursor - word_start,
                                       &phrases)) break;
        }
    }
    (void)append_grammar_phrase(json, VF_LIVE_GRAMMAR_CAPACITY, &used,
                                "[unk]", 5u, &phrases);
    if (used + 2u >= VF_LIVE_GRAMMAR_CAPACITY) { free(json); return -1; }
    json[used++] = ']';
    json[used] = '\0';

    live->recognizer_reset(live->recognizer);
    live->set_grm(live->recognizer, json);
    free(json);
    EnterCriticalSection(&live->state_lock);
    live->state.grammar_active = 1;
    live->state.grammar_phrases = phrases;
    live->state.partial[0] = '\0';
    live->state.final_text[0] = '\0';
    live->last_dispatched[0] = '\0';
    live->last_dispatched_final = 0;
    LeaveCriticalSection(&live->state_lock);
    return 0;
}

void vf_live_reset(vf_live *live) {
    if (live == NULL || live->recognizer == NULL) return;
    vf_live_stop_capture(live);
    live->recognizer_reset(live->recognizer);
    EnterCriticalSection(&live->state_lock);
    live->state.partial[0] = '\0';
    live->state.final_text[0] = '\0';
    live->last_dispatched[0] = '\0';
    live->last_dispatched_final = 0;
    LeaveCriticalSection(&live->state_lock);
}

void vf_live_get_snapshot(vf_live *live, vf_live_snapshot *out) {
    if (out == NULL) return;
    memset(out, 0, sizeof(*out));
    if (live == NULL) return;
    EnterCriticalSection(&live->state_lock);
    *out = live->state;
    LeaveCriticalSection(&live->state_lock);
}

void vf_live_destroy(vf_live *live) {
    if (live == NULL) return;
    vf_live_stop_capture(live);
    if (live->recognizer != NULL && live->recognizer_free != NULL) {
        live->recognizer_free(live->recognizer);
        live->recognizer = NULL;
    }
    if (live->model != NULL && live->model_free != NULL) {
        live->model_free(live->model);
        live->model = NULL;
    }
    if (live->vosk_module != NULL) {
        FreeLibrary(live->vosk_module);
        live->vosk_module = NULL;
    }
    DeleteCriticalSection(&live->state_lock);
    free(live);
}

#else

struct vf_live { int unused; };

int vf_live_create(vf_live **out, const char *runtime_directory,
                   const char *model_directory,
                   vf_live_transcript_callback callback, void *callback_user,
                   char *error, size_t error_capacity) {
    (void)runtime_directory; (void)model_directory; (void)callback; (void)callback_user;
    if (out != NULL) *out = NULL;
    if (error != NULL && error_capacity > 0u) {
        const char *message = "cattura microfono MODEL disponibile solo nella build Windows";
        size_t length = strlen(message);
        if (length >= error_capacity) length = error_capacity - 1u;
        memcpy(error, message, length); error[length] = '\0';
    }
    return -1;
}

int vf_live_start_capture(vf_live *live) { (void)live; return -1; }
void vf_live_stop_capture(vf_live *live) { (void)live; }
int vf_live_set_grammar(vf_live *live, const char *text, size_t length) {
    (void)live; (void)text; (void)length; return -1;
}
void vf_live_reset(vf_live *live) { (void)live; }
void vf_live_get_snapshot(vf_live *live, vf_live_snapshot *out) {
    (void)live; if (out != NULL) memset(out, 0, sizeof(*out));
}
void vf_live_destroy(vf_live *live) { (void)live; }

#endif
