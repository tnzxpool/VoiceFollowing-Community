/*
 * SPDX-FileCopyrightText: 2026 Voice Following Project contributors
 * SPDX-License-Identifier: GPL-3.0-only
 *
 * Nota di transizione: la segmentazione in righe e parole vive qui perché il
 * grafo è la struttura nuova; quella dentro vf_engine (core/src/vf_core.c)
 * è il debito dichiarato in ADR-001 e verrà sostituita da questa, non
 * affiancata.
 */
#include "vf_graph.h"

#include <string.h>

#define VF_GRAPH_MAX_WORD_PHONES 64
#define VF_MIN_FRAMES_VOWEL 3u      /* ~30 ms a passo 10 ms */
#define VF_MIN_FRAMES_CONSONANT 2u
#define VF_MIN_FRAMES_GEMINATE_BONUS 2u
#define VF_MIN_FRAMES_PAUSE 1u

typedef struct vf_word_ref_g {
    uint32_t offset;
    uint16_t length;
    uint16_t line;
    uint32_t first_state;
} vf_word_ref_g;

typedef struct vf_line_ref_g {
    uint32_t offset;
    uint16_t length;
} vf_line_ref_g;

struct vf_graph {
    char *text;
    size_t text_length;
    vf_graph_state *states;
    uint32_t state_count;
    uint32_t state_capacity;
    vf_word_ref_g *words;
    uint16_t word_count;
    uint16_t word_capacity;
    vf_line_ref_g *lines;
    uint16_t line_count;
    uint16_t line_capacity;
};

static size_t align_up(size_t value) {
    return (value + 7u) & ~(size_t)7u;
}

/*
 * Limiti superiori: ogni byte di testo può produrre al più un fonema (le
 * regole del G2P non espandono mai oltre uno a uno, e spesso contraggono),
 * più una pausa opzionale per parola e i due silenzi di estremità.
 */
static void capacities_for(size_t text_length, uint32_t *states, uint16_t *words, uint16_t *lines) {
    size_t word_cap = text_length / 2u + 2u;
    size_t line_cap = text_length / 2u + 2u;
    if (word_cap > 0xFFFEu) word_cap = 0xFFFEu;
    if (line_cap > 0xFFFEu) line_cap = 0xFFFEu;
    size_t state_cap = text_length + word_cap + 4u;
    *states = (uint32_t)state_cap;
    *words = (uint16_t)word_cap;
    *lines = (uint16_t)line_cap;
}

size_t vf_graph_query_memory(size_t text_length) {
    if (text_length == 0u) return 0;
    uint32_t state_cap;
    uint16_t word_cap, line_cap;
    capacities_for(text_length, &state_cap, &word_cap, &line_cap);
    size_t total = align_up(sizeof(struct vf_graph));
    total += align_up(text_length + 1u);
    total += align_up(sizeof(vf_graph_state) * state_cap);
    total += align_up(sizeof(vf_word_ref_g) * word_cap);
    total += align_up(sizeof(vf_line_ref_g) * line_cap);
    return total;
}

static int is_space_byte(unsigned char c) {
    return c == ' ' || c == '\t' || c == '\r' || c == '\n';
}

static void push_state(vf_graph *graph, uint8_t phone, uint8_t min_frames, uint8_t optional,
                       uint16_t word_index, uint16_t line_index) {
    if (graph->state_count >= graph->state_capacity) return;
    vf_graph_state *state = &graph->states[graph->state_count++];
    state->phone = phone;
    state->min_frames = min_frames;
    state->optional = optional;
    state->word_index = word_index;
    state->line_index = line_index;
}

vf_graph_result vf_graph_build(vf_graph **out, void *memory, size_t memory_size,
                               const char *text, size_t length) {
    return vf_graph_build_lang(out, memory, memory_size, text, length, VF_LANG_IT);
}

vf_graph_result vf_graph_build_lang(vf_graph **out, void *memory, size_t memory_size,
                                    const char *text, size_t length, vf_lang lang) {
    if (out == NULL || memory == NULL || text == NULL || length == 0u) return VF_GRAPH_ERR_ARGUMENT;
    size_t required = vf_graph_query_memory(length);
    if (required == 0u || memory_size < required) return VF_GRAPH_ERR_MEMORY;

    uint32_t state_cap;
    uint16_t word_cap, line_cap;
    capacities_for(length, &state_cap, &word_cap, &line_cap);

    unsigned char *cursor = (unsigned char *)memory;
    vf_graph *graph = (vf_graph *)cursor;
    memset(graph, 0, sizeof(*graph));
    cursor += align_up(sizeof(struct vf_graph));
    graph->text = (char *)cursor;
    cursor += align_up(length + 1u);
    graph->states = (vf_graph_state *)cursor;
    cursor += align_up(sizeof(vf_graph_state) * state_cap);
    graph->words = (vf_word_ref_g *)cursor;
    cursor += align_up(sizeof(vf_word_ref_g) * word_cap);
    graph->lines = (vf_line_ref_g *)cursor;

    memcpy(graph->text, text, length);
    graph->text[length] = '\0';
    graph->text_length = length;
    graph->state_capacity = state_cap;
    graph->word_capacity = word_cap;
    graph->line_capacity = line_cap;

    /* Silenzio iniziale: opzionale, il cantante può attaccare subito. */
    push_state(graph, VF_PHONE_SIL, VF_MIN_FRAMES_PAUSE, 1, VF_GRAPH_NO_WORD, 0);

    size_t position = 0;
    while (position < length && graph->line_count < graph->line_capacity) {
        size_t line_end = position;
        while (line_end < length && graph->text[line_end] != '\n') ++line_end;

        uint16_t line_index = graph->line_count;
        vf_line_ref_g *line = &graph->lines[line_index];
        line->offset = (uint32_t)position;
        line->length = (uint16_t)(line_end - position);
        while (line->length > 0 && is_space_byte((unsigned char)graph->text[line->offset])) {
            ++line->offset;
            --line->length;
        }
        while (line->length > 0 &&
               is_space_byte((unsigned char)graph->text[line->offset + line->length - 1u])) {
            --line->length;
        }

        int line_has_words = 0;
        size_t scan = line->offset;
        size_t scan_end = (size_t)line->offset + line->length;
        while (scan < scan_end && graph->word_count < graph->word_capacity) {
            while (scan < scan_end && is_space_byte((unsigned char)graph->text[scan])) ++scan;
            if (scan >= scan_end) break;
            size_t word_start = scan;
            while (scan < scan_end && !is_space_byte((unsigned char)graph->text[scan])) ++scan;

            vf_phone_unit phones[VF_GRAPH_MAX_WORD_PHONES];
            size_t phone_count = vf_g2p_word_lang(lang, graph->text + word_start,
                                                  scan - word_start,
                                                  phones, VF_GRAPH_MAX_WORD_PHONES);
            if (phone_count == 0u) continue;

            uint16_t word_index = graph->word_count;
            vf_word_ref_g *word = &graph->words[word_index];
            word->offset = (uint32_t)word_start;
            word->length = (uint16_t)(scan - word_start);
            word->line = line_index;
            word->first_state = graph->state_count;

            for (size_t p = 0; p < phone_count; ++p) {
                uint8_t phone = phones[p].phone;
                uint8_t min_frames = vf_phone_is_vowel(phone) ? (uint8_t)VF_MIN_FRAMES_VOWEL
                                                              : (uint8_t)VF_MIN_FRAMES_CONSONANT;
                if (phones[p].geminate) min_frames = (uint8_t)(min_frames + VF_MIN_FRAMES_GEMINATE_BONUS);
                push_state(graph, phone, min_frames, 0, word_index, line_index);
            }
            graph->word_count += 1u;
            line_has_words = 1;

            /* Pausa breve fra parole: attraversabile senza consumare audio. */
            push_state(graph, VF_PHONE_SP, VF_MIN_FRAMES_PAUSE, 1, VF_GRAPH_NO_WORD, line_index);
        }

        if (line_has_words) graph->line_count += 1u;
        position = line_end < length ? line_end + 1u : line_end;
    }

    if (graph->word_count == 0u || graph->line_count == 0u) return VF_GRAPH_ERR_EMPTY;

    /* Silenzio finale. */
    push_state(graph, VF_PHONE_SIL, VF_MIN_FRAMES_PAUSE, 1, VF_GRAPH_NO_WORD,
               (uint16_t)(graph->line_count - 1u));

    *out = graph;
    return VF_GRAPH_OK;
}

uint32_t vf_graph_state_count(const vf_graph *graph) {
    return graph != NULL ? graph->state_count : 0u;
}

uint16_t vf_graph_word_count(const vf_graph *graph) {
    return graph != NULL ? graph->word_count : 0u;
}

uint16_t vf_graph_line_count(const vf_graph *graph) {
    return graph != NULL ? graph->line_count : 0u;
}

const vf_graph_state *vf_graph_state_at(const vf_graph *graph, uint32_t index) {
    if (graph == NULL || index >= graph->state_count) return NULL;
    return &graph->states[index];
}

uint32_t vf_graph_word_first_state(const vf_graph *graph, uint16_t word) {
    if (graph == NULL || word >= graph->word_count) return 0u;
    return graph->words[word].first_state;
}

uint16_t vf_graph_word_line(const vf_graph *graph, uint16_t word) {
    if (graph == NULL || word >= graph->word_count) return 0u;
    return graph->words[word].line;
}

const char *vf_graph_word_text(const vf_graph *graph, uint16_t word, uint16_t *length) {
    if (graph == NULL || word >= graph->word_count) {
        if (length != NULL) *length = 0;
        return NULL;
    }
    if (length != NULL) *length = graph->words[word].length;
    return graph->text + graph->words[word].offset;
}

const char *vf_graph_line_text(const vf_graph *graph, uint16_t line, uint16_t *length) {
    if (graph == NULL || line >= graph->line_count) {
        if (length != NULL) *length = 0;
        return NULL;
    }
    if (length != NULL) *length = graph->lines[line].length;
    return graph->text + graph->lines[line].offset;
}
