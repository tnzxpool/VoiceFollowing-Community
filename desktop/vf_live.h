/*
 * SPDX-FileCopyrightText: 2026 Voice Following Project contributors
 * SPDX-License-Identifier: GPL-3.0-only
 */
#ifndef VF_LIVE_H
#define VF_LIVE_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct vf_live vf_live;

typedef void (*vf_live_transcript_callback)(void *user, const char *text,
                                            size_t length, int is_final);

typedef struct vf_live_snapshot {
    int model_loaded;
    int audio_device_available;
    int capture_active;
    uint64_t pcm_samples;
    uint64_t audio_chunks;
    uint64_t model_results;
    uint64_t model_processing_us;
    uint64_t model_peak_us;
    uint32_t audio_buffer_ms;
    uint32_t grammar_phrases;
    int grammar_active;
    float input_level_db;
    char partial[256];
    char final_text[256];
    char description[192];
    char error[256];
} vf_live_snapshot;

/*
 * Carica libvosk e il modello dal disco. runtime_directory deve contenere
 * libvosk.dll e le sue DLL di supporto; model_directory e' la radice del
 * modello Vosk. Nessuna rete viene contattata a runtime.
 */
int vf_live_create(vf_live **out, const char *runtime_directory,
                   const char *model_directory,
                   vf_live_transcript_callback callback, void *callback_user,
                   char *error, size_t error_capacity);

/* Apre/chiude il microfono predefinito. Il modello resta caricato fra le sessioni. */
int vf_live_start_capture(vf_live *live);
void vf_live_stop_capture(vf_live *live);

/* Azzera ipotesi e stato del riconoscitore; chiamare a cattura ferma. */
void vf_live_reset(vf_live *live);

/* Restringe il decoder alle righe/parole del brano; chiamare a cattura ferma. */
int vf_live_set_grammar(vf_live *live, const char *text, size_t length);

void vf_live_get_snapshot(vf_live *live, vf_live_snapshot *out);
void vf_live_destroy(vf_live *live);

#ifdef __cplusplus
}
#endif

#endif
