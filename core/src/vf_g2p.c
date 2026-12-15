/*
 * SPDX-FileCopyrightText: 2026 Voice Following Project contributors
 * SPDX-License-Identifier: GPL-3.0-only
 */
#include "vf_g2p.h"
#include "vf_g2p_internal.h"

#include <string.h>

static const char *const PHONE_NAMES[VF_PHONE_COUNT] = {
    "sil", "sp",
    "a", "e", "i", "o", "u",
    "j", "w",
    "p", "b", "t", "d", "k", "g",
    "f", "v", "s", "z",
    "sh", "ts", "dz", "ch", "jj",
    "m", "n", "ny",
    "l", "ly", "r",
    "th", "dh", "zh", "ng", "hh", "ae", "ah", "ao", "er"
};

const char *vf_phone_name(uint8_t phone) {
    return phone < VF_PHONE_COUNT ? PHONE_NAMES[phone] : "?";
}

int vf_phone_is_vowel(uint8_t phone) {
    /* Le cinque italiane più le quattro che servono all'inglese. Conta per il
       grafo, che dà alle vocali una permanenza minima maggiore. */
    if (phone >= VF_PHONE_A && phone <= VF_PHONE_U) return 1;
    return phone == VF_PHONE_AE || phone == VF_PHONE_AH ||
           phone == VF_PHONE_AO || phone == VF_PHONE_ER;
}

int vf_phone_is_silence(uint8_t phone) {
    return phone == VF_PHONE_SIL || phone == VF_PHONE_SP;
}

static int is_letter(unsigned char c) {
    return c >= 'a' && c <= 'z';
}

static int is_vowel_letter(unsigned char c) {
    return c == 'a' || c == 'e' || c == 'i' || c == 'o' || c == 'u';
}

/*
 * Normalizza in minuscolo ASCII: le accentate italiane (UTF-8 a due byte)
 * diventano la vocale corrispondente, il resto viene scartato. L'accento in
 * italiano segna la posizione tonica e l'apertura, non un fonema diverso di
 * per sé, e l'apertura non la distinguiamo (vedi vf_g2p.h).
 */
static size_t normalize(const char *word, size_t length, unsigned char *out, size_t capacity) {
    size_t written = 0;
    for (size_t i = 0; i < length && written < capacity; ++i) {
        unsigned char c = (unsigned char)word[i];
        if (c >= 'A' && c <= 'Z') { out[written++] = (unsigned char)(c - 'A' + 'a'); continue; }
        if (is_letter(c)) { out[written++] = c; continue; }
        if (c == 0xC3u && i + 1 < length) {
            unsigned char next = (unsigned char)word[++i];
            switch (next) {
                case 0xA0: case 0x80: out[written++] = 'a'; break;              /* à */
                case 0xA8: case 0xA9: case 0x88: case 0x89: out[written++] = 'e'; break; /* è é */
                case 0xAC: case 0xAD: case 0x8C: case 0x8D: out[written++] = 'i'; break; /* ì í */
                case 0xB2: case 0xB3: case 0x92: case 0x93: out[written++] = 'o'; break; /* ò ó */
                case 0xB9: case 0xBA: case 0x99: case 0x9A: out[written++] = 'u'; break; /* ù ú */
                default: break;
            }
            continue;
        }
        /* Apostrofi, trattini, punteggiatura e byte non italiani: ignorati. */
    }
    return written;
}

void vf_g2p_emit(vf_g2p_emitter *sink, uint8_t phone) {
    if (sink->count >= sink->capacity) return;
    /*
     * Consonante uguale alla precedente: è una doppia. In italiano la geminata
     * è la stessa articolazione tenuta più a lungo, quindi resta una sola
     * unità con durata minima maggiore — non due unità identiche di fila, che
     * il decoder non potrebbe distinguere. In inglese la doppia è solo
     * ortografica: l'unità si assorbe e la durata non cambia.
     */
    if (sink->count > 0 && !vf_phone_is_vowel(phone)) {
        vf_phone_unit *previous = &sink->out[sink->count - 1];
        if (previous->phone == phone) {
            if (sink->allow_geminate) previous->geminate = 1;
            sink->pending_geminate = 0;
            return;
        }
    }
    sink->out[sink->count].phone = phone;
    sink->out[sink->count].geminate =
        (uint8_t)((sink->pending_geminate && sink->allow_geminate) ? 1 : 0);
    sink->pending_geminate = 0;
    sink->count += 1;
}

size_t vf_g2p_word_lang(vf_lang lang, const char *word, size_t length,
                        vf_phone_unit *out, size_t capacity) {
    switch (lang) {
        case VF_LANG_IT: return vf_g2p_word_it(word, length, out, capacity);
        case VF_LANG_EN: return vf_g2p_word_en(word, length, out, capacity);
        default:         return 0;
    }
}

size_t vf_g2p_word(const char *word, size_t length, vf_phone_unit *out, size_t capacity) {
    return vf_g2p_word_it(word, length, out, capacity);
}

size_t vf_g2p_word_it(const char *word, size_t length, vf_phone_unit *out, size_t capacity) {
    if (word == NULL || out == NULL || capacity == 0u || length == 0u) return 0;

    unsigned char letters[VF_G2P_MAX_LETTERS];
    size_t count = normalize(word, length, letters, sizeof(letters));
    if (count == 0u) return 0;

    vf_g2p_emitter sink = { out, capacity, 0, 0, 1 };
    size_t i = 0;
    while (i < count && sink.count < capacity) {
        unsigned char c = letters[i];
        unsigned char n1 = i + 1 < count ? letters[i + 1] : 0;
        unsigned char n2 = i + 2 < count ? letters[i + 2] : 0;

        switch (c) {
            case 'c':
                if (n1 == 'c') { sink.pending_geminate = 1; i += 1; continue; }
                if (n1 == 'h') { vf_g2p_emit(&sink, VF_PHONE_K); i += 2; continue; }
                if (n1 == 'i' && is_vowel_letter(n2)) { vf_g2p_emit(&sink, VF_PHONE_CH); i += 2; continue; }
                if (n1 == 'e' || n1 == 'i') { vf_g2p_emit(&sink, VF_PHONE_CH); i += 1; continue; }
                vf_g2p_emit(&sink, VF_PHONE_K); i += 1; continue;

            case 'g':
                if (n1 == 'g') { sink.pending_geminate = 1; i += 1; continue; }
                if (n1 == 'h') { vf_g2p_emit(&sink, VF_PHONE_G); i += 2; continue; }
                if (n1 == 'n') { vf_g2p_emit(&sink, VF_PHONE_NY); i += 2; continue; }
                if (n1 == 'l' && n2 == 'i') {
                    vf_g2p_emit(&sink, VF_PHONE_LY);
                    i += 3;
                    /* "gli" isolato o finale vale /ʎi/: la i torna solo se non
                       la segue un'altra vocale (figlio -> ly+o, gli -> ly+i). */
                    if (i >= count || !is_vowel_letter(letters[i])) vf_g2p_emit(&sink, VF_PHONE_I);
                    continue;
                }
                if (n1 == 'i' && is_vowel_letter(n2)) { vf_g2p_emit(&sink, VF_PHONE_JJ); i += 2; continue; }
                if (n1 == 'e' || n1 == 'i') { vf_g2p_emit(&sink, VF_PHONE_JJ); i += 1; continue; }
                if (n1 == 'u' && is_vowel_letter(n2)) {
                    vf_g2p_emit(&sink, VF_PHONE_G); vf_g2p_emit(&sink, VF_PHONE_W); i += 2; continue;
                }
                vf_g2p_emit(&sink, VF_PHONE_G); i += 1; continue;

            case 's':
                if (n1 == 'c') {
                    if (n2 == 'h') { vf_g2p_emit(&sink, VF_PHONE_S); vf_g2p_emit(&sink, VF_PHONE_K); i += 3; continue; }
                    if (n2 == 'i' && i + 3 < count && is_vowel_letter(letters[i + 3])) {
                        vf_g2p_emit(&sink, VF_PHONE_SH); i += 3; continue;   /* sciare */
                    }
                    if (n2 == 'e' || n2 == 'i') { vf_g2p_emit(&sink, VF_PHONE_SH); i += 2; continue; }
                    vf_g2p_emit(&sink, VF_PHONE_S); vf_g2p_emit(&sink, VF_PHONE_K); i += 2; continue;
                }
                vf_g2p_emit(&sink, VF_PHONE_S); i += 1; continue;

            case 'q':
                vf_g2p_emit(&sink, VF_PHONE_K);
                if (n1 == 'u') { vf_g2p_emit(&sink, VF_PHONE_W); i += 2; continue; }
                i += 1; continue;

            case 'z': vf_g2p_emit(&sink, VF_PHONE_TS); i += 1; continue;
            case 'h': i += 1; continue;             /* sempre muta in italiano */
            case 'x': vf_g2p_emit(&sink, VF_PHONE_K); vf_g2p_emit(&sink, VF_PHONE_S); i += 1; continue;

            case 'i':
                if (is_vowel_letter(n1)) { vf_g2p_emit(&sink, VF_PHONE_J); i += 1; continue; }
                vf_g2p_emit(&sink, VF_PHONE_I); i += 1; continue;

            case 'u':
                if (is_vowel_letter(n1)) { vf_g2p_emit(&sink, VF_PHONE_W); i += 1; continue; }
                vf_g2p_emit(&sink, VF_PHONE_U); i += 1; continue;

            case 'a': vf_g2p_emit(&sink, VF_PHONE_A); i += 1; continue;
            case 'e': vf_g2p_emit(&sink, VF_PHONE_E); i += 1; continue;
            case 'o': vf_g2p_emit(&sink, VF_PHONE_O); i += 1; continue;
            case 'y': vf_g2p_emit(&sink, VF_PHONE_I); i += 1; continue;
            case 'j': vf_g2p_emit(&sink, VF_PHONE_J); i += 1; continue;
            case 'k': vf_g2p_emit(&sink, VF_PHONE_K); i += 1; continue;
            case 'w': vf_g2p_emit(&sink, VF_PHONE_W); i += 1; continue;

            case 'p': vf_g2p_emit(&sink, VF_PHONE_P); i += 1; continue;
            case 'b': vf_g2p_emit(&sink, VF_PHONE_B); i += 1; continue;
            case 't': vf_g2p_emit(&sink, VF_PHONE_T); i += 1; continue;
            case 'd': vf_g2p_emit(&sink, VF_PHONE_D); i += 1; continue;
            case 'f': vf_g2p_emit(&sink, VF_PHONE_F); i += 1; continue;
            case 'v': vf_g2p_emit(&sink, VF_PHONE_V); i += 1; continue;
            case 'm': vf_g2p_emit(&sink, VF_PHONE_M); i += 1; continue;
            case 'n': vf_g2p_emit(&sink, VF_PHONE_N); i += 1; continue;
            case 'l': vf_g2p_emit(&sink, VF_PHONE_L); i += 1; continue;
            case 'r': vf_g2p_emit(&sink, VF_PHONE_R); i += 1; continue;

            default: i += 1; continue;
        }
    }
    return sink.count;
}
