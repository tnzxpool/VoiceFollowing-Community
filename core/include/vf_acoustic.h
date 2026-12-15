/*
 * SPDX-FileCopyrightText: 2026 Voice Following Project contributors
 * SPDX-License-Identifier: GPL-3.0-only
 *
 * Interfaccia del backend acustico: da frame di feature a punteggi per unità
 * fonetica. È il confine che rende il modello sostituibile — backend
 * sperimentale in E0/E1, modello proprietario in E2 — senza toccare grafo,
 * decoder, tracker e UI (blueprint §3.1, §3.2).
 *
 * Nessun tipo della piattaforma attraversa questa interfaccia, e nessuna
 * implementazione può allocare nel percorso audio.
 */
#ifndef VF_ACOUSTIC_H
#define VF_ACOUSTIC_H

#include "vf_audio.h"

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

#define VF_MAX_UNITS 128

typedef enum vf_acoustic_result {
    VF_ACOUSTIC_OK = 0,
    VF_ACOUSTIC_ERR_ARGUMENT = -1,
    VF_ACOUSTIC_ERR_STATE = -2,
    VF_ACOUSTIC_ERR_UNSUPPORTED = -3
} vf_acoustic_result;

/*
 * Natura del backend. Non è un'etichetta descrittiva: è il gate che impedisce
 * di scambiare un collaudo dell'impianto per una prova della capacità
 * differenziante del prodotto.
 *
 *   REFERENCE — nessun modello (es. silenzio/voce da energia). Collauda che i
 *               pezzi siano collegati. NON dimostra alcun allineamento: non
 *               distingue una parola dall'altra.
 *   SYNTHETIC — emette i fonemi attesi da uno spartito programmato. Prova
 *               deterministicamente token passing, salti, riaggancio. NON è
 *               una misura acustica: l'audio non lo tocca.
 *   MODEL     — modello acustico reale. Il solo ammesso per le metriche §3.3
 *               e il solo che può finire nel prodotto.
 */
typedef enum vf_acoustic_kind {
    VF_ACOUSTIC_KIND_REFERENCE = 0,
    VF_ACOUSTIC_KIND_SYNTHETIC = 1,
    VF_ACOUSTIC_KIND_MODEL = 2
} vf_acoustic_kind;

/*
 * Punteggi per unità, in log-dominio e non normalizzati: il decoder somma,
 * non moltiplica, e non deve assumere che siano probabilità.
 */
typedef struct vf_acoustic_posterior {
    uint64_t timestamp_ns;
    uint64_t frame_index;
    uint16_t unit_count;
    float scores[VF_MAX_UNITS];
} vf_acoustic_posterior;

/*
 * Un backend è una tabella di funzioni più un contesto opaco. L'host
 * costruisce il contesto (dove può allocare, caricare file, aprire modelli)
 * e da quel momento il core lo usa senza sapere cosa ci sia dietro.
 */
typedef struct vf_acoustic_backend {
    void *context;
    /* Natura del backend: decide dove è lecito usarlo. */
    vf_acoustic_kind kind;
    /* Numero di unità dell'inventario; deve restare costante dopo la creazione. */
    uint16_t (*unit_count)(void *context);
    /* Nome dell'unità i-esima, stabile e senza allocazione (per diagnostica e grafo). */
    const char *(*unit_name)(void *context, uint16_t unit);
    /* Riporta il backend allo stato iniziale senza rilasciare risorse. */
    vf_acoustic_result (*reset)(void *context);
    /* Consuma un frame di feature. Non blocca, non alloca. */
    vf_acoustic_result (*push_frame)(void *context, const vf_feature_frame *frame);
    /* 1 se ha prodotto punteggi in out, 0 se serve altro audio. */
    int (*poll)(void *context, vf_acoustic_posterior *out);
    /* Stringa di provenienza: nome, versione e licenza del modello caricato. */
    const char *(*describe)(void *context);
} vf_acoustic_backend;

int vf_acoustic_backend_is_valid(const vf_acoustic_backend *backend);

/* Nome leggibile della natura, per log e report di misura. */
const char *vf_acoustic_kind_name(vf_acoustic_kind kind);

/*
 * 1 solo se il backend può fondare una misura di allineamento (kind MODEL).
 * Ogni strumento che produce metriche §3.3 deve interrogarlo e rifiutare
 * altrimenti: un numero prodotto con REFERENCE o SYNTHETIC non è una misura
 * del prodotto, e non deve poter finire in un report per sbaglio.
 */
int vf_acoustic_backend_can_measure(const vf_acoustic_backend *backend);

/*
 * BASELINE TECNICA — kind REFERENCE. Mappa l'energia del frame su due unità,
 * "silenzio" e "voce". Non riconosce parole, non distingue posizioni nel
 * testo: serve a verificare che l'impianto sia collegato e a dare un fondo
 * scala. Non è una prova di allineamento e non entra nel prodotto.
 */
size_t vf_acoustic_energy_query_memory(void);
vf_acoustic_result vf_acoustic_energy_create(vf_acoustic_backend *out, void *memory,
                                             size_t memory_size, float threshold_db);

#ifdef __cplusplus
}
#endif

#endif
