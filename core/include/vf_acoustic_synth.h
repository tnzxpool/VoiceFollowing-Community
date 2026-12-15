/*
 * SPDX-FileCopyrightText: 2026 Voice Following Project contributors
 * SPDX-License-Identifier: GPL-3.0-only
 *
 * Backend SINTETICO (kind VF_ACOUSTIC_KIND_SYNTHETIC): emette i fonemi attesi
 * secondo uno spartito programmato, ignorando del tutto l'audio.
 *
 * A cosa serve: provare in modo deterministico e ripetibile ciò che il
 * backend di riferimento a energia non può provare — avanzamento parola per
 * parola, vocali tenute, silenzi, parole saltate, ritornelli, perdita del
 * segnale e riaggancio. A cosa NON serve: misurare alcunché di acustico.
 * Nessun numero prodotto con questo backend è una metrica del prodotto.
 */
#ifndef VF_ACOUSTIC_SYNTH_H
#define VF_ACOUSTIC_SYNTH_H

#include "vf_acoustic.h"
#include "vf_graph.h"

#ifdef __cplusplus
extern "C" {
#endif

typedef enum vf_synth_op {
    VF_SYNTH_SING = 0,    /* canta le prossime `count` parole                  */
    VF_SYNTH_HOLD,        /* tiene l'ultimo fonema per `frames` (vocale lunga) */
    VF_SYNTH_SILENCE,     /* silenzio per `frames`                             */
    VF_SYNTH_SKIP,        /* salta `count` parole senza cantarle               */
    VF_SYNTH_JUMP,        /* riparte dalla parola `target` (ritornello)        */
    VF_SYNTH_NOISE        /* punteggi piatti per `frames`: segnale perso       */
} vf_synth_op;

typedef struct vf_synth_step {
    vf_synth_op op;
    uint16_t count;       /* parole, per SING e SKIP        */
    uint16_t frames;      /* durata, per HOLD/SILENCE/NOISE */
    uint16_t target;      /* parola di destinazione, per JUMP */
} vf_synth_step;

size_t vf_acoustic_synth_query_memory(void);

/*
 * `frames_per_phone` è la durata di ogni fonema cantato; `script` deve
 * restare valido per tutta la vita del backend (non viene copiato).
 */
vf_acoustic_result vf_acoustic_synth_create(vf_acoustic_backend *out, void *memory,
                                            size_t memory_size, const vf_graph *graph,
                                            const vf_synth_step *script, uint16_t step_count,
                                            uint16_t frames_per_phone);

/*
 * Verità di riferimento del frame appena emesso: quale parola stava
 * effettivamente cantando. VF_GRAPH_NO_WORD in silenzio, rumore o salto.
 * È il metro contro cui si confronta l'uscita del decoder nei test.
 */
uint16_t vf_acoustic_synth_truth_word(const vf_acoustic_backend *backend);

/* 1 quando lo spartito è finito. */
int vf_acoustic_synth_finished(const vf_acoustic_backend *backend);

#ifdef __cplusplus
}
#endif

#endif
