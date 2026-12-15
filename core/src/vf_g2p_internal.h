/*
 * SPDX-FileCopyrightText: 2026 Voice Following Project contributors
 * SPDX-License-Identifier: GPL-3.0-only
 *
 * Interno al core: quello che le due grammatiche G2P si dividono. Non è
 * un'interfaccia pubblica e non finisce in core/include.
 */
#ifndef VF_G2P_INTERNAL_H
#define VF_G2P_INTERNAL_H

#include "vf_g2p.h"

#define VF_G2P_MAX_LETTERS 128

typedef struct vf_g2p_emitter {
    vf_phone_unit *out;
    size_t capacity;
    size_t count;
    int pending_geminate;
    /*
     * L'italiano ha le geminate: "palla" è una l tenuta più a lungo, una sola
     * unità. L'inglese no: la doppia di "call" o "marching" è ortografica e si
     * pronuncia semplice. Con allow_geminate a 0 la consonante ripetuta viene
     * assorbita senza allungare nulla.
     */
    int allow_geminate;
} vf_g2p_emitter;

void vf_g2p_emit(vf_g2p_emitter *sink, uint8_t phone);

size_t vf_g2p_word_it(const char *word, size_t length, vf_phone_unit *out, size_t capacity);
size_t vf_g2p_word_en(const char *word, size_t length, vf_phone_unit *out, size_t capacity);

#endif
