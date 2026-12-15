/*
 * SPDX-FileCopyrightText: 2026 Voice Following Project contributors
 * SPDX-License-Identifier: GPL-3.0-only
 */
#include "vf_acoustic.h"

#include "vf_test_prelude.h"

#include <assert.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static vf_feature_frame make_frame(uint64_t index, float energy_db) {
    vf_feature_frame frame;
    memset(&frame, 0, sizeof(frame));
    frame.frame_index = index;
    frame.timestamp_ns = index * 10000000ull; /* passo da 10 ms */
    frame.energy_db = energy_db;
    frame.mfcc_count = 13u;
    return frame;
}

int main(void) {
    vf_test_fail_loudly();
    void *memory = malloc(vf_acoustic_energy_query_memory());
    assert(memory != NULL);

    vf_acoustic_backend backend;
    memset(&backend, 0, sizeof(backend));
    assert(vf_acoustic_energy_create(&backend, memory, vf_acoustic_energy_query_memory(), -40.0f) ==
           VF_ACOUSTIC_OK);

    /* Una tabella incompleta non deve passare per buona. */
    assert(vf_acoustic_backend_is_valid(&backend) == 1);
    vf_acoustic_backend broken = backend;
    broken.poll = NULL;
    assert(vf_acoustic_backend_is_valid(&broken) == 0);
    assert(vf_acoustic_backend_is_valid(NULL) == 0);

    assert(backend.unit_count(backend.context) == 2u);
    assert(strcmp(backend.unit_name(backend.context, 0), "sil") == 0);
    assert(strcmp(backend.unit_name(backend.context, 1), "spk") == 0);
    assert(backend.describe(backend.context) != NULL);

    /* Sopra soglia la voce vince, sotto soglia vince il silenzio. */
    vf_acoustic_posterior posterior;
    vf_feature_frame loud = make_frame(7, -12.0f);
    assert(backend.push_frame(backend.context, &loud) == VF_ACOUSTIC_OK);
    assert(backend.poll(backend.context, &posterior) == 1);
    assert(posterior.frame_index == 7u);
    assert(posterior.timestamp_ns == 70000000ull);
    assert(posterior.unit_count == 2u);
    assert(posterior.scores[1] > posterior.scores[0]);

    vf_feature_frame quiet = make_frame(8, -80.0f);
    assert(backend.push_frame(backend.context, &quiet) == VF_ACOUSTIC_OK);
    assert(backend.poll(backend.context, &posterior) == 1);
    assert(posterior.scores[0] > posterior.scores[1]);

    /* Senza svuotare, il backend rifiuta invece di sovrascrivere in silenzio. */
    assert(backend.push_frame(backend.context, &loud) == VF_ACOUSTIC_OK);
    assert(backend.push_frame(backend.context, &loud) == VF_ACOUSTIC_ERR_STATE);
    assert(backend.reset(backend.context) == VF_ACOUSTIC_OK);
    assert(backend.poll(backend.context, &posterior) == 0);

    assert(backend.push_frame(backend.context, NULL) == VF_ACOUSTIC_ERR_ARGUMENT);
    assert(backend.poll(backend.context, NULL) == 0);

    free(memory);
    puts("vf_acoustic_tests: OK");
    return 0;
}
