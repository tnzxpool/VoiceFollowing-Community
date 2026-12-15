/*
 * SPDX-FileCopyrightText: 2026 Voice Following Project contributors
 * SPDX-License-Identifier: GPL-3.0-only
 *
 * Prove deterministiche del percorso testo -> grafo -> decoder, con il backend
 * SINTETICO. Non misurano nulla di acustico: verificano che token passing,
 * permanenze, salti, ritornello, perdita e riaggancio facciano ciò che è
 * dichiarato. Il metro è la verità dello spartito, non un'aspettativa scritta
 * a mano frame per frame.
 */
#include "vf_acoustic_synth.h"
#include "vf_decode.h"

#include "vf_test_prelude.h"

#include <assert.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

/* La terza riga ripete la prima: serve a provare l'ambiguità dei ritornelli. */
static const char *const SONG =
    "la luna splende\n"
    "sopra il mare calmo\n"
    "la luna splende";

typedef struct harness {
    void *graph_memory;
    void *synth_memory;
    void *decoder_memory;
    vf_graph *graph;
    vf_acoustic_backend synth;
    vf_decoder *decoder;
    uint64_t frame_index;
    uint32_t frames_off_truth;
    uint32_t frames_compared;
} harness;

static void harness_open(harness *h, const vf_synth_step *script, uint16_t steps,
                         uint16_t frames_per_phone) {
    memset(h, 0, sizeof(*h));
    size_t song_length = strlen(SONG);

    h->graph_memory = malloc(vf_graph_query_memory(song_length));
    assert(h->graph_memory != NULL);
    assert(vf_graph_build(&h->graph, h->graph_memory, vf_graph_query_memory(song_length),
                          SONG, song_length) == VF_GRAPH_OK);

    h->synth_memory = malloc(vf_acoustic_synth_query_memory());
    assert(h->synth_memory != NULL);
    assert(vf_acoustic_synth_create(&h->synth, h->synth_memory, vf_acoustic_synth_query_memory(),
                                    h->graph, script, steps, frames_per_phone) == VF_ACOUSTIC_OK);

    h->decoder_memory = malloc(vf_decoder_query_memory(h->graph));
    assert(h->decoder_memory != NULL);
    assert(vf_decoder_init(&h->decoder, h->decoder_memory, vf_decoder_query_memory(h->graph),
                           h->graph, NULL) == VF_DECODE_OK);
}

static void harness_close(harness *h) {
    free(h->graph_memory);
    free(h->synth_memory);
    free(h->decoder_memory);
}

/*
 * Fa scorrere `frames` frame. Quando `compare_truth` è attivo, conta i frame
 * in cui la posizione del decoder non coincide con quella dello spartito.
 */
static vf_decode_state run_frames(harness *h, uint32_t frames, int compare_truth) {
    vf_decode_state state;
    memset(&state, 0, sizeof(state));
    state.word_index = VF_GRAPH_NO_WORD;
    for (uint32_t i = 0; i < frames; ++i) {
        vf_feature_frame frame;
        memset(&frame, 0, sizeof(frame));
        frame.frame_index = h->frame_index;
        frame.timestamp_ns = h->frame_index * 10000000ull;
        frame.energy_db = -20.0f;
        frame.mfcc_count = 13u;
        h->frame_index += 1u;

        assert(h->synth.push_frame(h->synth.context, &frame) == VF_ACOUSTIC_OK);
        uint16_t truth = vf_acoustic_synth_truth_word(&h->synth);
        vf_acoustic_posterior posterior;
        if (!h->synth.poll(h->synth.context, &posterior)) continue;
        assert(vf_decoder_push(h->decoder, &posterior) == VF_DECODE_OK);
        vf_decoder_get(h->decoder, &state);

        if (compare_truth && truth != VF_GRAPH_NO_WORD) {
            h->frames_compared += 1u;
            if (state.word_index != truth) h->frames_off_truth += 1u;
        }
    }
    return state;
}

static void test_natura_dei_backend(void) {
    harness h;
    vf_synth_step script[] = { { VF_SYNTH_SING, 3, 0, 0 } };
    harness_open(&h, script, 1, 4);

    /* Il gate che impedisce di spacciare un collaudo per una misura. */
    assert(h.synth.kind == VF_ACOUSTIC_KIND_SYNTHETIC);
    assert(vf_acoustic_backend_is_valid(&h.synth) == 1);
    assert(vf_acoustic_backend_can_measure(&h.synth) == 0);
    assert(strcmp(vf_acoustic_kind_name(h.synth.kind), "synthetic") == 0);

    void *memory = malloc(vf_acoustic_energy_query_memory());
    vf_acoustic_backend energy;
    assert(vf_acoustic_energy_create(&energy, memory, vf_acoustic_energy_query_memory(), -40.0f) ==
           VF_ACOUSTIC_OK);
    assert(energy.kind == VF_ACOUSTIC_KIND_REFERENCE);
    assert(vf_acoustic_backend_can_measure(&energy) == 0);
    free(memory);
    harness_close(&h);
}

static void test_grafo(void) {
    size_t length = strlen(SONG);
    void *memory = malloc(vf_graph_query_memory(length));
    vf_graph *graph = NULL;
    assert(vf_graph_build(&graph, memory, vf_graph_query_memory(length), SONG, length) == VF_GRAPH_OK);

    assert(vf_graph_line_count(graph) == 3u);
    assert(vf_graph_word_count(graph) == 10u);
    assert(vf_graph_word_line(graph, 0) == 0u);
    assert(vf_graph_word_line(graph, 3) == 1u);
    assert(vf_graph_word_line(graph, 7) == 2u);

    uint16_t length_out = 0;
    const char *word = vf_graph_word_text(graph, 1, &length_out);
    assert(length_out == 4 && memcmp(word, "luna", 4) == 0);
    const char *line = vf_graph_line_text(graph, 1, &length_out);
    assert(length_out == 19 && memcmp(line, "sopra il mare calmo", 19) == 0);

    /* Si entra da un silenzio opzionale: il cantante può attaccare subito. */
    const vf_graph_state *first = vf_graph_state_at(graph, 0);
    assert(first->optional == 1 && first->word_index == VF_GRAPH_NO_WORD);

    /* La geminata è una sola unità, tenuta più a lungo. */
    void *memory2 = malloc(vf_graph_query_memory(5));
    vf_graph *graph2 = NULL;
    assert(vf_graph_build(&graph2, memory2, vf_graph_query_memory(5), "palla", 5) == VF_GRAPH_OK);
    uint32_t start = vf_graph_word_first_state(graph2, 0);
    const vf_graph_state *doubled = vf_graph_state_at(graph2, start + 2u); /* p a l: a */
    assert(doubled->phone == VF_PHONE_L);
    assert(doubled->min_frames > vf_graph_state_at(graph2, start)->min_frames);

    free(memory2);
    free(memory);
}

static void test_avanzamento_segue_la_verita(void) {
    harness h;
    vf_synth_step script[] = { { VF_SYNTH_SING, 10, 0, 0 } };
    harness_open(&h, script, 1, 4);

    vf_decode_state end = run_frames(&h, 400, 1);

    /* Arriva in fondo... */
    assert(end.word_index == 9u);
    assert(end.line_index == 2u);
    assert(end.is_lost == 0);

    /* ...e lungo tutta la canzone non si stacca mai dalla parola cantata. */
    assert(h.frames_compared > 150u);
    assert(h.frames_off_truth == 0u);
    harness_close(&h);
}

static void test_vocale_tenuta_e_silenzio(void) {
    harness h;
    vf_synth_step script[] = {
        { VF_SYNTH_SING, 2, 0, 0 },
        { VF_SYNTH_HOLD, 0, 60, 0 },     /* vocale tenuta      */
        { VF_SYNTH_SILENCE, 0, 40, 0 },  /* respiro            */
        { VF_SYNTH_SING, 8, 0, 0 }
    };
    harness_open(&h, script, 4, 4);

    vf_decode_state parked_state = run_frames(&h, 30, 0);
    uint16_t parked = parked_state.word_index;
    assert(parked == 1u); /* seconda parola: "luna" */

    /*
     * Né la vocale tenuta né il silenzio devono far scappare la posizione.
     * Le finestre restano dentro i due passi (che finiscono al frame 128):
     * il test misura l'immobilità, non il momento della ripresa.
     */
    vf_decode_state held = run_frames(&h, 55, 0);
    assert(held.word_index == parked);
    vf_decode_state quiet = run_frames(&h, 35, 0);
    assert(quiet.word_index == parked);
    assert(quiet.is_lost == 0); /* fermarsi non è perdersi */

    /* Alla ripresa riparte da lì e arriva in fondo. */
    vf_decode_state resumed = run_frames(&h, 400, 0);
    assert(resumed.word_index == 9u);
    harness_close(&h);
}

static void test_parola_saltata(void) {
    harness h;
    vf_synth_step script[] = {
        { VF_SYNTH_SING, 2, 0, 0 },
        { VF_SYNTH_SKIP, 1, 0, 0 },      /* "splende" non viene cantata */
        { VF_SYNTH_SING, 7, 0, 0 }
    };
    harness_open(&h, script, 3, 4);

    /*
     * Recupera in fretta: la parola saltata resta agganciata per pochi frame
     * e poi il decoder si riallinea da solo su quella che sta arrivando.
     */
    vf_decode_state recovered = run_frames(&h, 40, 0);
    assert(recovered.word_index == 3u);

    vf_decode_state end = run_frames(&h, 400, 0);
    assert(end.word_index == 9u);
    assert(end.is_lost == 0);
    harness_close(&h);
}

static void test_ritornello_ambiguo_preferisce_avanzare(void) {
    /*
     * Il cantante torna all'inizio, ma la terza riga è identica alla prima:
     * le due letture spiegano l'audio ugualmente bene. A parità di evidenza il
     * decoder resta avanti invece di tornare indietro — per un prompter è la
     * scelta giusta, e va dichiarata perché non è ovvia.
     */
    harness h;
    vf_synth_step script[] = {
        { VF_SYNTH_SING, 7, 0, 0 },
        { VF_SYNTH_JUMP, 0, 0, 0 },
        { VF_SYNTH_SING, 3, 0, 0 }
    };
    harness_open(&h, script, 3, 4);

    run_frames(&h, 124, 0);
    vf_decode_state after_jump = run_frames(&h, 120, 0);
    assert(after_jump.word_index >= 7u);
    assert(after_jump.is_lost == 0);
    harness_close(&h);
}

static void test_ritornello_torna_indietro(void) {
    /* Ripresa da un punto che il testo non ripete: qui deve tornare indietro. */
    harness h;
    vf_synth_step script[] = {
        { VF_SYNTH_SING, 10, 0, 0 },
        { VF_SYNTH_JUMP, 0, 0, 3 },      /* riparte da "sopra" */
        { VF_SYNTH_SING, 4, 0, 0 }
    };
    harness_open(&h, script, 3, 4);

    vf_decode_state end_of_song = run_frames(&h, 180, 0);
    assert(end_of_song.word_index == 9u);

    /* Riaggancio all'indietro entro pochi frame. */
    vf_decode_state jumped = run_frames(&h, 10, 0);
    assert(jumped.word_index <= 3u);
    /* E da lì riprende a scorrere in avanti lungo la seconda riga. */
    vf_decode_state following = run_frames(&h, 60, 0);
    assert(following.word_index > jumped.word_index);
    assert(following.word_index <= 6u);
    harness_close(&h);
}

static void test_perdita_e_riaggancio(void) {
    harness h;
    vf_synth_step script[] = {
        { VF_SYNTH_SING, 3, 0, 0 },
        { VF_SYNTH_NOISE, 0, 60, 0 },    /* segnale perso            */
        { VF_SYNTH_JUMP, 0, 0, 6 },      /* riprende da un altro punto */
        { VF_SYNTH_SING, 4, 0, 0 }
    };
    harness_open(&h, script, 4, 4);

    vf_decode_state singing = run_frames(&h, 55, 0);
    assert(singing.is_lost == 0);
    uint16_t last_known = singing.word_index;

    /* Punteggi piatti: la confidenza crolla e lo stato diventa perso... */
    vf_decode_state lost = run_frames(&h, 15, 0);
    assert(lost.is_lost == 1);
    assert(lost.confidence < 0.35f);
    /* ...ma la posizione resta ferma dov'era: fail-still, non fail-forward. */
    assert(lost.word_index == last_known);

    /* Riaggancio da solo, senza intervento manuale. */
    vf_decode_state reacquired = run_frames(&h, 200, 0);
    assert(reacquired.is_lost == 0);
    assert(reacquired.word_index >= 6u);
    assert(reacquired.confidence > 0.9f);
    harness_close(&h);
}

static void test_override_manuale(void) {
    harness h;
    vf_synth_step script[] = { { VF_SYNTH_SING, 10, 0, 0 } };
    harness_open(&h, script, 1, 4);

    run_frames(&h, 60, 0);
    vf_decoder_seek_word(h.decoder, 8u);
    vf_decode_state state;
    vf_decoder_get(h.decoder, &state);
    assert(state.word_index == 8u);
    assert(state.line_index == 2u);
    assert(state.is_lost == 0);
    harness_close(&h);
}

static void test_posterior_malformato_viene_respinto(void) {
    harness h;
    vf_synth_step script[] = { { VF_SYNTH_SING, 1, 0, 0 } };
    harness_open(&h, script, 1, 4);
    vf_acoustic_posterior posterior;
    memset(&posterior, 0, sizeof(posterior));
    posterior.unit_count = VF_MAX_UNITS + 1u;
    assert(vf_decoder_push(h.decoder, &posterior) == VF_DECODE_ERR_ARGUMENT);
    harness_close(&h);
}

int main(void) {
    vf_test_fail_loudly();
    test_natura_dei_backend();
    test_grafo();
    test_avanzamento_segue_la_verita();
    test_vocale_tenuta_e_silenzio();
    test_parola_saltata();
    test_ritornello_ambiguo_preferisce_avanzare();
    test_ritornello_torna_indietro();
    test_perdita_e_riaggancio();
    test_override_manuale();
    test_posterior_malformato_viene_respinto();
    puts("vf_decode_tests: OK");
    return 0;
}
