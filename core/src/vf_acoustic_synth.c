/*
 * SPDX-FileCopyrightText: 2026 Voice Following Project contributors
 * SPDX-License-Identifier: GPL-3.0-only
 */
#include "vf_acoustic_synth.h"

#include <string.h>

#define VF_SYNTH_HIT 6.0f    /* punteggio del fonema atteso   */
#define VF_SYNTH_MISS -6.0f  /* punteggio di tutti gli altri  */

typedef struct synth_context {
    const vf_graph *graph;
    const vf_synth_step *script;
    uint16_t step_count;
    uint16_t step_index;
    uint16_t frames_per_phone;

    uint32_t state_cursor;      /* posizione nel grafo                    */
    uint16_t words_done;        /* parole completate nello step corrente  */
    uint16_t last_word_seen;

    uint8_t current_phone;
    uint16_t current_word;      /* verità del frame corrente              */
    uint16_t frames_left;       /* frame residui sul fonema corrente      */
    int flat;                   /* 1 = punteggi piatti (rumore)           */
    int finished;

    vf_acoustic_posterior pending;
    int has_pending;
} synth_context;

static uint16_t word_of_state(const vf_graph *graph, uint32_t index) {
    const vf_graph_state *state = vf_graph_state_at(graph, index);
    return state != NULL ? state->word_index : VF_GRAPH_NO_WORD;
}

/* Porta il cursore oltre `count` parole intere, senza emettere nulla. */
static void skip_words(synth_context *self, uint16_t count) {
    uint16_t skipped = 0;
    uint16_t current = word_of_state(self->graph, self->state_cursor);
    while (skipped < count && self->state_cursor < vf_graph_state_count(self->graph)) {
        uint16_t word = word_of_state(self->graph, self->state_cursor);
        if (word != VF_GRAPH_NO_WORD && word != current) {
            current = word;
            ++skipped;
            if (skipped >= count) break;
        }
        ++self->state_cursor;
    }
}

/* Sceglie cosa emettere adesso; imposta finished quando lo spartito è esaurito. */
static void pick_next(synth_context *self) {
    while (self->step_index < self->step_count) {
        const vf_synth_step *step = &self->script[self->step_index];
        switch (step->op) {
            case VF_SYNTH_SING: {
                if (self->state_cursor >= vf_graph_state_count(self->graph)) {
                    ++self->step_index;
                    self->words_done = 0;
                    continue;
                }
                const vf_graph_state *state = vf_graph_state_at(self->graph, self->state_cursor);
                uint16_t word = state->word_index;
                if (word != VF_GRAPH_NO_WORD && word != self->last_word_seen) {
                    if (self->words_done >= step->count) {
                        ++self->step_index;
                        self->words_done = 0;
                        continue;
                    }
                    self->last_word_seen = word;
                    self->words_done += 1u;
                }
                /* Le pause fra parole durano un frame, i fonemi la durata piena. */
                self->current_phone = state->phone;
                self->current_word = word;
                self->frames_left = state->optional ? 1u : self->frames_per_phone;
                self->flat = 0;
                self->state_cursor += 1u;
                return;
            }
            case VF_SYNTH_HOLD:
                self->current_word = self->current_word;
                self->frames_left = step->frames;
                self->flat = 0;
                ++self->step_index;
                return;
            case VF_SYNTH_SILENCE:
                self->current_phone = VF_PHONE_SIL;
                self->current_word = VF_GRAPH_NO_WORD;
                self->frames_left = step->frames;
                self->flat = 0;
                ++self->step_index;
                return;
            case VF_SYNTH_NOISE:
                self->current_word = VF_GRAPH_NO_WORD;
                self->frames_left = step->frames;
                self->flat = 1;
                ++self->step_index;
                return;
            case VF_SYNTH_SKIP:
                skip_words(self, step->count);
                self->last_word_seen = word_of_state(self->graph, self->state_cursor);
                ++self->step_index;
                continue;
            case VF_SYNTH_JUMP:
                self->state_cursor = vf_graph_word_first_state(self->graph, step->target);
                self->last_word_seen = VF_GRAPH_NO_WORD;
                ++self->step_index;
                continue;
            default:
                ++self->step_index;
                continue;
        }
    }
    self->finished = 1;
    self->frames_left = 0;
}

static uint16_t synth_unit_count(void *context) {
    (void)context;
    return (uint16_t)VF_PHONE_COUNT;
}

static const char *synth_unit_name(void *context, uint16_t unit) {
    (void)context;
    return vf_phone_name((uint8_t)unit);
}

static vf_acoustic_result synth_reset(void *context) {
    synth_context *self = (synth_context *)context;
    if (self == NULL) return VF_ACOUSTIC_ERR_ARGUMENT;
    self->step_index = 0;
    self->state_cursor = 0;
    self->words_done = 0;
    self->last_word_seen = VF_GRAPH_NO_WORD;
    self->current_phone = VF_PHONE_SIL;
    self->current_word = VF_GRAPH_NO_WORD;
    self->frames_left = 0;
    self->flat = 0;
    self->finished = 0;
    self->has_pending = 0;
    memset(&self->pending, 0, sizeof(self->pending));
    return VF_ACOUSTIC_OK;
}

static vf_acoustic_result synth_push_frame(void *context, const vf_feature_frame *frame) {
    synth_context *self = (synth_context *)context;
    if (self == NULL || frame == NULL) return VF_ACOUSTIC_ERR_ARGUMENT;
    if (self->has_pending) return VF_ACOUSTIC_ERR_STATE;

    if (self->frames_left == 0u && !self->finished) pick_next(self);

    self->pending.timestamp_ns = frame->timestamp_ns;
    self->pending.frame_index = frame->frame_index;
    self->pending.unit_count = (uint16_t)VF_PHONE_COUNT;
    for (uint16_t unit = 0; unit < (uint16_t)VF_PHONE_COUNT; ++unit) {
        self->pending.scores[unit] = self->flat ? 0.0f : VF_SYNTH_MISS;
    }
    for (uint16_t unit = (uint16_t)VF_PHONE_COUNT; unit < VF_MAX_UNITS; ++unit) {
        self->pending.scores[unit] = 0.0f;
    }
    if (!self->flat) {
        uint8_t phone = self->finished ? (uint8_t)VF_PHONE_SIL : self->current_phone;
        self->pending.scores[phone] = VF_SYNTH_HIT;
    }
    if (self->frames_left > 0u) self->frames_left -= 1u;
    self->has_pending = 1;
    return VF_ACOUSTIC_OK;
}

static int synth_poll(void *context, vf_acoustic_posterior *out) {
    synth_context *self = (synth_context *)context;
    if (self == NULL || out == NULL || !self->has_pending) return 0;
    *out = self->pending;
    self->has_pending = 0;
    return 1;
}

static const char *synth_describe(void *context) {
    (void)context;
    return "phoneme-synthetic/1 — SPARTITO PROGRAMMATO: non guarda l'audio, "
           "prova il decoder e non misura nulla di acustico";
}

size_t vf_acoustic_synth_query_memory(void) {
    return (sizeof(synth_context) + 7u) & ~(size_t)7u;
}

vf_acoustic_result vf_acoustic_synth_create(vf_acoustic_backend *out, void *memory,
                                            size_t memory_size, const vf_graph *graph,
                                            const vf_synth_step *script, uint16_t step_count,
                                            uint16_t frames_per_phone) {
    if (out == NULL || memory == NULL || graph == NULL || script == NULL) return VF_ACOUSTIC_ERR_ARGUMENT;
    if (step_count == 0u || frames_per_phone == 0u) return VF_ACOUSTIC_ERR_ARGUMENT;
    if (memory_size < vf_acoustic_synth_query_memory()) return VF_ACOUSTIC_ERR_ARGUMENT;

    synth_context *self = (synth_context *)memory;
    memset(self, 0, sizeof(*self));
    self->graph = graph;
    self->script = script;
    self->step_count = step_count;
    self->frames_per_phone = frames_per_phone;
    (void)synth_reset(self);

    out->context = self;
    out->kind = VF_ACOUSTIC_KIND_SYNTHETIC;
    out->unit_count = synth_unit_count;
    out->unit_name = synth_unit_name;
    out->reset = synth_reset;
    out->push_frame = synth_push_frame;
    out->poll = synth_poll;
    out->describe = synth_describe;
    return VF_ACOUSTIC_OK;
}

uint16_t vf_acoustic_synth_truth_word(const vf_acoustic_backend *backend) {
    if (backend == NULL || backend->kind != VF_ACOUSTIC_KIND_SYNTHETIC) return VF_GRAPH_NO_WORD;
    const synth_context *self = (const synth_context *)backend->context;
    return self != NULL ? self->current_word : VF_GRAPH_NO_WORD;
}

int vf_acoustic_synth_finished(const vf_acoustic_backend *backend) {
    if (backend == NULL || backend->kind != VF_ACOUSTIC_KIND_SYNTHETIC) return 1;
    const synth_context *self = (const synth_context *)backend->context;
    return self != NULL ? self->finished : 1;
}
