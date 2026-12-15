/*
 * SPDX-FileCopyrightText: 2026 Voice Following Project contributors
 * SPDX-License-Identifier: GPL-3.0-only
 *
 * Grafo fonetico del testo noto: la struttura contro cui si allinea la voce.
 * Non è un riconoscitore libero — è un percorso dichiarato, con permanenze,
 * silenzi opzionali e salti limitati (blueprint §3.1).
 */
#ifndef VF_GRAPH_H
#define VF_GRAPH_H

#include "vf_g2p.h"

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

#define VF_GRAPH_NO_WORD 0xFFFFu

typedef enum vf_graph_result {
    VF_GRAPH_OK = 0,
    VF_GRAPH_ERR_ARGUMENT = -1,
    VF_GRAPH_ERR_MEMORY = -2,
    VF_GRAPH_ERR_EMPTY = -3
} vf_graph_result;

typedef struct vf_graph_state {
    uint8_t phone;         /* vf_phone atteso in questo punto            */
    uint8_t min_frames;    /* permanenza minima prima di poter avanzare  */
    uint8_t optional;      /* 1 = attraversabile senza consumare audio   */
    uint16_t word_index;   /* VF_GRAPH_NO_WORD per silenzi e pause       */
    uint16_t line_index;
} vf_graph_state;

typedef struct vf_graph vf_graph;

/* Limite superiore di memoria per un testo di questa lunghezza. */
size_t vf_graph_query_memory(size_t text_length);

/*
 * Costruisce il grafo dal testo (UTF-8, righe separate da '\n') sulla memoria
 * fornita. Il testo viene copiato: il chiamante può liberare il suo.
 */
vf_graph_result vf_graph_build_lang(vf_graph **out, void *memory, size_t memory_size,
                                    const char *text, size_t length, vf_lang lang);

/* Come sopra con VF_LANG_IT: la forma storica, mantenuta per i chiamanti. */
vf_graph_result vf_graph_build(vf_graph **out, void *memory, size_t memory_size,
                               const char *text, size_t length);

uint32_t vf_graph_state_count(const vf_graph *graph);
uint16_t vf_graph_word_count(const vf_graph *graph);
uint16_t vf_graph_line_count(const vf_graph *graph);
const vf_graph_state *vf_graph_state_at(const vf_graph *graph, uint32_t index);

/* Primo stato non opzionale della parola: dove "essere su questa parola" inizia. */
uint32_t vf_graph_word_first_state(const vf_graph *graph, uint16_t word);
uint16_t vf_graph_word_line(const vf_graph *graph, uint16_t word);

/* Testo della parola/riga, senza copia: puntatore dentro il grafo. */
const char *vf_graph_word_text(const vf_graph *graph, uint16_t word, uint16_t *length);
const char *vf_graph_line_text(const vf_graph *graph, uint16_t line, uint16_t *length);

#ifdef __cplusplus
}
#endif

#endif
