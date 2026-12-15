/*
 * SPDX-FileCopyrightText: 2026 Voice Following Project contributors
 * SPDX-License-Identifier: GPL-3.0-only
 */
#include "vf_decode.h"

#include <math.h>
#include <string.h>

#define VF_SCORE_FLOOR (-1e18f)

struct vf_decoder {
    const vf_graph *graph;
    vf_decoder_config config;
    uint32_t state_count;
    float *score;
    float *next_score;
    uint16_t *duration;
    uint16_t *next_duration;
    uint32_t best_state;
    uint8_t below_threshold;
    int has_position;
    vf_decode_state current;
};

static size_t align_up(size_t value) {
    return (value + 7u) & ~(size_t)7u;
}

void vf_decoder_default_config(vf_decoder_config *config) {
    if (config == NULL) return;
    config->max_skip_states = 4u;
    config->skip_penalty = 3.0f;
    config->reentry_penalty = 30.0f;
    config->confidence_center = 2.0f;
    config->lost_threshold = 0.35f;
    config->lost_frames = 8u;
}

size_t vf_decoder_query_memory(const vf_graph *graph) {
    uint32_t states = vf_graph_state_count(graph);
    if (states == 0u) return 0;
    size_t total = align_up(sizeof(struct vf_decoder));
    total += align_up(sizeof(float) * states) * 2u;
    total += align_up(sizeof(uint16_t) * states) * 2u;
    return total;
}

vf_decode_result_code vf_decoder_init(vf_decoder **out, void *memory, size_t memory_size,
                                      const vf_graph *graph, const vf_decoder_config *config) {
    if (out == NULL || memory == NULL || graph == NULL) return VF_DECODE_ERR_ARGUMENT;
    uint32_t states = vf_graph_state_count(graph);
    size_t required = vf_decoder_query_memory(graph);
    if (states == 0u || required == 0u || memory_size < required) return VF_DECODE_ERR_MEMORY;

    unsigned char *cursor = (unsigned char *)memory;
    vf_decoder *decoder = (vf_decoder *)cursor;
    memset(decoder, 0, sizeof(*decoder));
    cursor += align_up(sizeof(struct vf_decoder));
    decoder->score = (float *)cursor;
    cursor += align_up(sizeof(float) * states);
    decoder->next_score = (float *)cursor;
    cursor += align_up(sizeof(float) * states);
    decoder->duration = (uint16_t *)cursor;
    cursor += align_up(sizeof(uint16_t) * states);
    decoder->next_duration = (uint16_t *)cursor;

    decoder->graph = graph;
    decoder->state_count = states;
    if (config != NULL) decoder->config = *config;
    else vf_decoder_default_config(&decoder->config);

    vf_decoder_reset(decoder);
    *out = decoder;
    return VF_DECODE_OK;
}

void vf_decoder_reset(vf_decoder *decoder) {
    if (decoder == NULL) return;
    for (uint32_t i = 0; i < decoder->state_count; ++i) {
        decoder->score[i] = VF_SCORE_FLOOR;
        decoder->duration[i] = 0;
    }
    decoder->score[0] = 0.0f;
    decoder->best_state = 0;
    decoder->below_threshold = 0;
    decoder->has_position = 0;
    memset(&decoder->current, 0, sizeof(decoder->current));
    decoder->current.word_index = VF_GRAPH_NO_WORD;
    decoder->current.line_index = 0;
    decoder->current.confidence = 0.0f;
    decoder->current.is_lost = 0;
}

void vf_decoder_seek_word(vf_decoder *decoder, uint16_t word) {
    if (decoder == NULL || word >= vf_graph_word_count(decoder->graph)) return;
    uint32_t target = vf_graph_word_first_state(decoder->graph, word);
    for (uint32_t i = 0; i < decoder->state_count; ++i) {
        decoder->score[i] = VF_SCORE_FLOOR;
        decoder->duration[i] = 0;
    }
    decoder->score[target] = 0.0f;
    decoder->best_state = target;
    decoder->below_threshold = 0;
    decoder->has_position = 1;
    decoder->current.word_index = word;
    decoder->current.line_index = vf_graph_word_line(decoder->graph, word);
    decoder->current.is_lost = 0;
}

static void relax(vf_decoder *decoder, uint32_t state, float candidate, uint16_t duration) {
    if (candidate <= decoder->next_score[state]) return;
    decoder->next_score[state] = candidate;
    decoder->next_duration[state] = duration;
}

static float acoustic_of(const vf_acoustic_posterior *posterior, uint8_t phone) {
    return phone < posterior->unit_count ? posterior->scores[phone] : 0.0f;
}

vf_decode_result_code vf_decoder_push(vf_decoder *decoder, const vf_acoustic_posterior *posterior) {
    if (decoder == NULL || posterior == NULL) return VF_DECODE_ERR_ARGUMENT;
    if (posterior->unit_count == 0u || posterior->unit_count > VF_MAX_UNITS) {
        return VF_DECODE_ERR_ARGUMENT;
    }

    const vf_graph *graph = decoder->graph;
    uint32_t count = decoder->state_count;
    for (uint32_t i = 0; i < count; ++i) {
        decoder->next_score[i] = VF_SCORE_FLOOR;
        decoder->next_duration[i] = 0;
    }

    float best_previous = VF_SCORE_FLOOR;
    for (uint32_t s = 0; s < count; ++s) {
        if (decoder->score[s] > best_previous) best_previous = decoder->score[s];
    }

    for (uint32_t s = 0; s < count; ++s) {
        float current = decoder->score[s];
        if (current <= VF_SCORE_FLOOR) continue;
        const vf_graph_state *state = vf_graph_state_at(graph, s);

        /* Permanenza: la voce sta ancora su questo fonema. */
        relax(decoder, s, current + acoustic_of(posterior, state->phone),
              (uint16_t)(decoder->duration[s] + 1u));

        /* Avanzamento e salti: solo dopo la durata minima del fonema. */
        if (decoder->duration[s] + 1u < state->min_frames) continue;
        float penalty = 0.0f;
        for (uint8_t k = 1; k <= decoder->config.max_skip_states; ++k) {
            uint32_t target = s + k;
            if (target >= count) break;
            const vf_graph_state *next_state = vf_graph_state_at(graph, target);
            relax(decoder, target, current + acoustic_of(posterior, next_state->phone) - penalty, 1u);
            /* Attraversare una pausa opzionale non costa; scavalcare un fonema sì. */
            if (!next_state->optional) penalty += decoder->config.skip_penalty;
        }
    }

    /*
     * Rientro globale: da qualunque punto si può ripartire dall'inizio di una
     * parola qualsiasi, a caro prezzo. È ciò che permette il ritornello che
     * torna indietro e il riaggancio dopo una perdita, senza inventare un
     * meccanismo separato per ciascuno.
     */
    if (best_previous > VF_SCORE_FLOOR) {
        uint16_t words = vf_graph_word_count(graph);
        float entry = best_previous - decoder->config.reentry_penalty;
        for (uint16_t w = 0; w < words; ++w) {
            uint32_t target = vf_graph_word_first_state(graph, w);
            const vf_graph_state *state = vf_graph_state_at(graph, target);
            if (state == NULL) continue;
            relax(decoder, target, entry + acoustic_of(posterior, state->phone), 1u);
        }
    }

    /* Scambio dei piani e normalizzazione: i punteggi sono relativi. */
    float best = VF_SCORE_FLOOR;
    uint32_t best_state = decoder->best_state;
    for (uint32_t i = 0; i < count; ++i) {
        if (decoder->next_score[i] > best) {
            best = decoder->next_score[i];
            best_state = i;
        }
    }
    if (best <= VF_SCORE_FLOOR) return VF_DECODE_OK;
    for (uint32_t i = 0; i < count; ++i) {
        decoder->score[i] = decoder->next_score[i] > VF_SCORE_FLOOR
            ? decoder->next_score[i] - best : VF_SCORE_FLOOR;
        decoder->duration[i] = decoder->next_duration[i];
    }
    decoder->best_state = best_state;

    /*
     * Confidenza dal margine acustico sul fonema atteso: quanto il modello
     * preferisce ciò che il testo prevede rispetto alla sua alternativa
     * migliore. Con punteggi piatti il margine è zero e la confidenza crolla.
     */
    const vf_graph_state *winner = vf_graph_state_at(graph, best_state);
    float expected = acoustic_of(posterior, winner->phone);
    float rival = -INFINITY;
    for (uint16_t unit = 0; unit < posterior->unit_count; ++unit) {
        if (unit == winner->phone) continue;
        if (posterior->scores[unit] > rival) rival = posterior->scores[unit];
    }
    float margin = rival > -INFINITY ? expected - rival : 0.0f;
    float confidence = 1.0f / (1.0f + expf(-(margin - decoder->config.confidence_center)));

    decoder->current.timestamp_ns = posterior->timestamp_ns;
    decoder->current.confidence = confidence;
    if (winner->word_index != VF_GRAPH_NO_WORD) {
        decoder->current.word_index = winner->word_index;
        decoder->current.line_index = winner->line_index;
        decoder->has_position = 1;
    }

    if (confidence < decoder->config.lost_threshold) {
        if (decoder->below_threshold < 0xFFu) decoder->below_threshold += 1u;
    } else {
        decoder->below_threshold = 0;
    }
    decoder->current.is_lost = decoder->below_threshold >= decoder->config.lost_frames;
    return VF_DECODE_OK;
}

void vf_decoder_get(const vf_decoder *decoder, vf_decode_state *out) {
    if (decoder == NULL || out == NULL) return;
    *out = decoder->current;
}
