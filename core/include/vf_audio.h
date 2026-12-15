/*
 * SPDX-FileCopyrightText: 2026 Voice Following Project contributors
 * SPDX-License-Identifier: GPL-3.0-only
 *
 * Front-end acustico: PCM mono -> frame di feature (MFCC + energia).
 * Contratto blueprint §2.1: memoria fornita dall'host, nessuna allocazione
 * nel percorso audio, nessun I/O, nessuna rete.
 */
#ifndef VF_AUDIO_H
#define VF_AUDIO_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

#define VF_MAX_MFCC 20
#define VF_MAX_MEL 64

typedef enum vf_audio_result {
    VF_AUDIO_OK = 0,
    VF_AUDIO_ERR_ARGUMENT = -1,
    VF_AUDIO_ERR_CONFIG = -2,
    VF_AUDIO_ERR_MEMORY = -3
} vf_audio_result;

typedef struct vf_frontend_config {
    uint32_t sample_rate;   /* Hz; 8000..48000                        */
    uint16_t frame_ms;      /* durata finestra; default 25            */
    uint16_t hop_ms;        /* passo fra finestre; default 10         */
    uint16_t mel_count;     /* filtri mel; 1..VF_MAX_MEL, default 40  */
    uint16_t mfcc_count;    /* coefficienti; 1..VF_MAX_MFCC, def. 13  */
    float preemphasis;      /* 0..1; default 0.97                     */
    float mel_low_hz;       /* default 20                             */
    float mel_high_hz;      /* 0 = sample_rate/2                      */
} vf_frontend_config;

typedef struct vf_feature_frame {
    uint64_t timestamp_ns;  /* inizio finestra, monotono dal primo push */
    uint64_t frame_index;   /* progressivo dall'init                    */
    float energy_db;        /* energia della finestra, dBFS             */
    float mfcc[VF_MAX_MFCC];
    uint16_t mfcc_count;
} vf_feature_frame;

typedef struct vf_frontend vf_frontend;

/* Configurazione di riferimento: 16 kHz, 25/10 ms, 40 mel, 13 MFCC. */
void vf_frontend_default_config(vf_frontend_config *config, uint32_t sample_rate);

/* Byte necessari per la configurazione data. 0 se la configurazione è invalida. */
size_t vf_frontend_query_memory(const vf_frontend_config *config);

/* Inizializza su memoria fornita dall'host (>= query_memory, allineata a 8). */
vf_audio_result vf_frontend_init(vf_frontend **out, void *memory, size_t memory_size,
                                 const vf_frontend_config *config);

/* Azzera lo stato di accumulo mantenendo tabelle e configurazione. */
void vf_frontend_reset(vf_frontend *frontend);

/*
 * Accoda PCM mono int16. Non alloca, non blocca. Restituisce quanti campioni
 * ha consumato: se < count, il chiamante deve estrarre i frame pronti con
 * vf_frontend_poll e richiamare push sul residuo.
 * timestamp_ns è usato solo al primo push, come origine dei tempi.
 */
size_t vf_frontend_push_i16(vf_frontend *frontend, const int16_t *pcm, size_t count,
                            uint64_t timestamp_ns);

/* 1 se ha prodotto un frame in out, 0 se serve altro audio. */
int vf_frontend_poll(vf_frontend *frontend, vf_feature_frame *out);

/* Lunghezza finestra e passo in campioni (utili a test e strumenti). */
uint32_t vf_frontend_frame_samples(const vf_frontend *frontend);
uint32_t vf_frontend_hop_samples(const vf_frontend *frontend);

#ifdef __cplusplus
}
#endif

#endif
