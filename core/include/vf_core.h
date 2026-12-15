/*
 * SPDX-FileCopyrightText: 2026 Voice Following Project contributors
 * SPDX-License-Identifier: GPL-3.0-only
 */
#ifndef VF_CORE_H
#define VF_CORE_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

#define VF_MAX_TEXT_BYTES 32768
#define VF_MAX_LINES 256
#define VF_MAX_WORDS 4096
#define VF_MAX_LINE_BYTES 512
#define VF_TRANSCRIPT_HISTORY 32

typedef enum vf_status {
    VF_STATUS_EMPTY = 0,
    VF_STATUS_HOLD,
    VF_STATUS_TRACKING,
    VF_STATUS_LOST,
    VF_STATUS_MANUAL
} vf_status;

typedef enum vf_command {
    VF_COMMAND_START = 0,
    VF_COMMAND_HOLD,
    VF_COMMAND_NEXT_WORD,
    VF_COMMAND_PREVIOUS_WORD,
    VF_COMMAND_NEXT_LINE,
    VF_COMMAND_PREVIOUS_LINE,
    VF_COMMAND_RESET,
    VF_COMMAND_MARK_LOST,
    VF_COMMAND_REACQUIRE
} vf_command;

typedef struct vf_word_ref {
    uint32_t offset;
    uint16_t length;
    uint16_t line;
    uint16_t word_in_line;
} vf_word_ref;

typedef struct vf_line_ref {
    uint32_t offset;
    uint16_t length;
    uint16_t first_word;
    uint16_t word_count;
} vf_line_ref;

typedef struct vf_engine {
    char text[VF_MAX_TEXT_BYTES];
    vf_line_ref lines[VF_MAX_LINES];
    vf_word_ref words[VF_MAX_WORDS];
    uint16_t line_count;
    uint16_t word_count;
    uint16_t current_word;
    vf_status status;
    float confidence;
    uint64_t revision;
    uint64_t processed_ticks;
    uint64_t transcript_hash;
    size_t transcript_length;
    uint16_t transcript_word;
    int transcript_valid;
    /* Bounded acoustic-hypothesis history, not serialized in snapshot JSON.
     * A word mapping >=0 is already consumed at that lyric position; -2 is
     * consumed ASR noise; -1 is a new token. Corrections can retain old context
     * without spending those words again on a repeated line. */
    uint64_t heard_token_hash[VF_TRANSCRIPT_HISTORY];
    int16_t heard_token_word[VF_TRANSCRIPT_HISTORY];
    uint64_t heard_hash;
    size_t heard_length;
    size_t heard_token_count;
    size_t heard_consumed_count;
    uint16_t transcript_matches;
    uint8_t heard_count;
    uint8_t heard_final;
} vf_engine;

void vf_engine_init(vf_engine *engine);
int vf_engine_load_text(vf_engine *engine, const char *text, size_t length);
int vf_engine_command(vf_engine *engine, vf_command command);
int vf_engine_tick(vf_engine *engine, float confidence);

/* Begin genuinely NEW, non-overlapping acoustic evidence after host-side epoch,
 * time and duplicate checks. Clears only ASR history, never position/status,
 * confidence, revision or ticks. Do not call for revisions, duplicate results or
 * delayed last-word timers. The host owns invalidation of its pending timers. */
void vf_engine_begin_transcript_segment(vf_engine *engine);

/*
 * Applica un'ipotesi testuale prodotta da un modello acustico reale al testo
 * noto. Allineamento locale esatto con omissioni/errori limitati: una parola
 * informativa univoca puo' recuperare entro 4 posizioni; sequenze robuste entro
 * 24 parole e due righe. Parole brevi/comuni richiedono contesto. I token gia'
 * consumati delle partial cumulative possono confermare solo la loro posizione
 * precedente, mai una ripetizione futura. Ritorna 1 se la posizione e'
 * cambiata, 0 se non c'e' un match applicabile, negativo per input invalido.
 * La confidenza esposta e' confidenza del match testo/ipotesi, non una metrica
 * acustica validata sul cantato.
 */
int vf_engine_follow_transcript(vf_engine *engine, const char *transcript,
                                size_t length, int is_final);

/*
 * Variante usata dall'host realtime: se allow_early_line_rollover e' zero,
 * un match sull'ultima parola resta su quella parola e segnala in
 * pending_line_rollover che la riga e' pronta al passaggio temporizzato.
 * Parziale e finale rispettano la stessa decisione dell'host.
 * Una revisione mantiene il timer solo se l'ultimo token conserva il mapping
 * della stessa ultima parola gia' riconosciuta; non e' nuova evidenza acustica.
 */
int vf_engine_follow_transcript_policy(vf_engine *engine, const char *transcript,
                                       size_t length, int is_final,
                                       int allow_early_line_rollover,
                                       int *pending_line_rollover);

const char *vf_status_name(vf_status status);
size_t vf_engine_snapshot_json(const vf_engine *engine, char *out, size_t capacity);

#ifdef __cplusplus
}
#endif

#endif
