/*
 * SPDX-FileCopyrightText: 2026 Voice Following Project contributors
 * SPDX-License-Identifier: GPL-3.0-only
 */
#include "vf_acoustic.h"

#include <string.h>

const char *vf_acoustic_kind_name(vf_acoustic_kind kind) {
    switch (kind) {
        case VF_ACOUSTIC_KIND_REFERENCE: return "reference";
        case VF_ACOUSTIC_KIND_SYNTHETIC: return "synthetic";
        case VF_ACOUSTIC_KIND_MODEL: return "model";
        default: return "unknown";
    }
}

int vf_acoustic_backend_can_measure(const vf_acoustic_backend *backend) {
    if (!vf_acoustic_backend_is_valid(backend)) return 0;
    return backend->kind == VF_ACOUSTIC_KIND_MODEL ? 1 : 0;
}

int vf_acoustic_backend_is_valid(const vf_acoustic_backend *backend) {
    if (backend == NULL) return 0;
    if (backend->unit_count == NULL || backend->unit_name == NULL) return 0;
    if (backend->reset == NULL || backend->push_frame == NULL) return 0;
    if (backend->poll == NULL || backend->describe == NULL) return 0;
    if (backend->unit_count(backend->context) == 0u) return 0;
    if (backend->unit_count(backend->context) > VF_MAX_UNITS) return 0;
    return 1;
}

/* ---------------------------------------------------------------------------
 * Backend di riferimento: silenzio contro voce, deciso dalla sola energia.
 * ------------------------------------------------------------------------ */

typedef struct energy_context {
    float threshold_db;
    vf_acoustic_posterior pending;
    int has_pending;
} energy_context;

static const char *const ENERGY_UNIT_NAMES[2] = { "sil", "spk" };

static uint16_t energy_unit_count(void *context) {
    (void)context;
    return 2u;
}

static const char *energy_unit_name(void *context, uint16_t unit) {
    (void)context;
    return unit < 2u ? ENERGY_UNIT_NAMES[unit] : "";
}

static vf_acoustic_result energy_reset(void *context) {
    energy_context *self = (energy_context *)context;
    if (self == NULL) return VF_ACOUSTIC_ERR_ARGUMENT;
    self->has_pending = 0;
    memset(&self->pending, 0, sizeof(self->pending));
    return VF_ACOUSTIC_OK;
}

static vf_acoustic_result energy_push_frame(void *context, const vf_feature_frame *frame) {
    energy_context *self = (energy_context *)context;
    if (self == NULL || frame == NULL) return VF_ACOUSTIC_ERR_ARGUMENT;
    if (self->has_pending) return VF_ACOUSTIC_ERR_STATE; /* il chiamante deve svuotare */

    /*
     * Margine rispetto alla soglia, in dB, usato come punteggio log-dominio:
     * sopra soglia favorisce "spk", sotto favorisce "sil". Nessuna pretesa di
     * essere una probabilità — è un fondo scala onesto.
     */
    float margin = frame->energy_db - self->threshold_db;
    self->pending.timestamp_ns = frame->timestamp_ns;
    self->pending.frame_index = frame->frame_index;
    self->pending.unit_count = 2u;
    self->pending.scores[0] = -margin;
    self->pending.scores[1] = margin;
    for (uint16_t i = 2; i < VF_MAX_UNITS; ++i) self->pending.scores[i] = 0.0f;
    self->has_pending = 1;
    return VF_ACOUSTIC_OK;
}

static int energy_poll(void *context, vf_acoustic_posterior *out) {
    energy_context *self = (energy_context *)context;
    if (self == NULL || out == NULL || !self->has_pending) return 0;
    *out = self->pending;
    self->has_pending = 0;
    return 1;
}

static const char *energy_describe(void *context) {
    (void)context;
    return "energy-reference/1 — BASELINE TECNICA: due unità da energia, "
           "non riconosce parole e non prova alcun allineamento";
}

size_t vf_acoustic_energy_query_memory(void) {
    return (sizeof(energy_context) + 7u) & ~(size_t)7u;
}

vf_acoustic_result vf_acoustic_energy_create(vf_acoustic_backend *out, void *memory,
                                             size_t memory_size, float threshold_db) {
    if (out == NULL || memory == NULL) return VF_ACOUSTIC_ERR_ARGUMENT;
    if (memory_size < vf_acoustic_energy_query_memory()) return VF_ACOUSTIC_ERR_ARGUMENT;

    energy_context *self = (energy_context *)memory;
    memset(self, 0, sizeof(*self));
    self->threshold_db = threshold_db;

    out->context = self;
    out->kind = VF_ACOUSTIC_KIND_REFERENCE;
    out->unit_count = energy_unit_count;
    out->unit_name = energy_unit_name;
    out->reset = energy_reset;
    out->push_frame = energy_push_frame;
    out->poll = energy_poll;
    out->describe = energy_describe;
    return VF_ACOUSTIC_OK;
}
