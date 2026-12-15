/*
 * SPDX-FileCopyrightText: 2026 Voice Following Project contributors
 * SPDX-License-Identifier: GPL-3.0-only
 *
 * Decoder vincolato al testo: da punteggi acustici a posizione nel grafo.
 * Token passing con permanenza, avanzamento, salti limitati e rientro globale
 * a inizio parola — il rientro è ciò che copre insieme il ritornello ripetuto
 * e il riaggancio dopo una perdita (blueprint §3.1).
 */
#ifndef VF_DECODE_H
#define VF_DECODE_H

#include "vf_acoustic.h"
#include "vf_graph.h"

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef enum vf_decode_result_code {
    VF_DECODE_OK = 0,
    VF_DECODE_ERR_ARGUMENT = -1,
    VF_DECODE_ERR_MEMORY = -2
} vf_decode_result_code;

typedef struct vf_decoder_config {
    uint8_t max_skip_states;   /* quanti stati si possono scavalcare in un colpo */
    float skip_penalty;        /* costo per ogni stato non opzionale scavalcato  */
    float reentry_penalty;     /* costo del rientro a inizio di un'altra parola  */
    float confidence_center;   /* margine acustico che vale confidenza 0,5       */
    float lost_threshold;      /* sotto questa confidenza il segnale è perso     */
    uint8_t lost_frames;       /* frame consecutivi sotto soglia prima di LOST   */
} vf_decoder_config;

typedef struct vf_decode_state {
    uint64_t timestamp_ns;
    uint16_t word_index;       /* VF_GRAPH_NO_WORD se non ancora agganciato */
    uint16_t line_index;
    float confidence;
    int is_lost;
} vf_decode_state;

typedef struct vf_decoder vf_decoder;

void vf_decoder_default_config(vf_decoder_config *config);
size_t vf_decoder_query_memory(const vf_graph *graph);

vf_decode_result_code vf_decoder_init(vf_decoder **out, void *memory, size_t memory_size,
                                      const vf_graph *graph, const vf_decoder_config *config);

/* Riparte dall'inizio del testo senza rilasciare memoria. */
void vf_decoder_reset(vf_decoder *decoder);

/* Forza la posizione (override manuale: D-07). */
void vf_decoder_seek_word(vf_decoder *decoder, uint16_t word);

/* Consuma un frame di punteggi e aggiorna la posizione. */
vf_decode_result_code vf_decoder_push(vf_decoder *decoder, const vf_acoustic_posterior *posterior);

void vf_decoder_get(const vf_decoder *decoder, vf_decode_state *out);

#ifdef __cplusplus
}
#endif

#endif
