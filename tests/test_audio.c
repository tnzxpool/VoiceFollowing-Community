/*
 * SPDX-FileCopyrightText: 2026 Voice Following Project contributors
 * SPDX-License-Identifier: GPL-3.0-only
 */
#include "vf_audio.h"

#include "vf_test_prelude.h"

#include <assert.h>
#include <math.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define SAMPLE_RATE 16000u
#define TONE_SAMPLES 16000u

static void fill_tone(int16_t *pcm, size_t count, float hz, float amplitude, uint32_t rate) {
    for (size_t i = 0; i < count; ++i) {
        float value = amplitude * sinf(2.0f * 3.14159265358979323846f * hz * (float)i / (float)rate);
        pcm[i] = (int16_t)lrintf(value * 32767.0f);
    }
}

/* Spinge tutto il buffer estraendo i frame man mano; ritorna quanti frame ha prodotto. */
static size_t run_stream(vf_frontend *frontend, const int16_t *pcm, size_t count,
                         vf_feature_frame *last) {
    size_t consumed = 0;
    size_t frames = 0;
    vf_feature_frame frame;
    while (consumed < count) {
        size_t taken = vf_frontend_push_i16(frontend, pcm + consumed, count - consumed, 0);
        if (taken == 0) {
            if (!vf_frontend_poll(frontend, &frame)) break;
            ++frames;
            if (last != NULL) *last = frame;
            continue;
        }
        consumed += taken;
        while (vf_frontend_poll(frontend, &frame)) {
            ++frames;
            if (last != NULL) *last = frame;
        }
    }
    return frames;
}

static vf_frontend *make_frontend(void **memory_out) {
    vf_frontend_config config;
    vf_frontend_default_config(&config, SAMPLE_RATE);
    size_t needed = vf_frontend_query_memory(&config);
    assert(needed > 0);
    void *memory = malloc(needed);
    assert(memory != NULL);
    vf_frontend *frontend = NULL;
    assert(vf_frontend_init(&frontend, memory, needed, &config) == VF_AUDIO_OK);
    assert(frontend != NULL);
    *memory_out = memory;
    return frontend;
}

static void test_memory_contract(void) {
    vf_frontend_config config;
    vf_frontend_default_config(&config, SAMPLE_RATE);
    size_t needed = vf_frontend_query_memory(&config);
    assert(needed > 0);

    void *memory = malloc(needed);
    assert(memory != NULL);
    vf_frontend *frontend = NULL;
    assert(vf_frontend_init(&frontend, memory, needed - 1u, &config) == VF_AUDIO_ERR_MEMORY);
    assert(vf_frontend_init(&frontend, memory, needed, &config) == VF_AUDIO_OK);
    assert(vf_frontend_frame_samples(frontend) == 400u);
    assert(vf_frontend_hop_samples(frontend) == 160u);
    free(memory);

    vf_frontend_config broken = config;
    broken.sample_rate = 100u;
    assert(vf_frontend_query_memory(&broken) == 0);
    broken = config;
    broken.mfcc_count = VF_MAX_MFCC + 1u;
    assert(vf_frontend_query_memory(&broken) == 0);
    broken = config;
    broken.hop_ms = (uint16_t)(config.frame_ms + 1u);
    assert(vf_frontend_query_memory(&broken) == 0);
}

static void test_frame_count_and_timestamps(void) {
    void *memory = NULL;
    vf_frontend *frontend = make_frontend(&memory);
    int16_t *pcm = (int16_t *)malloc(sizeof(int16_t) * TONE_SAMPLES);
    assert(pcm != NULL);
    fill_tone(pcm, TONE_SAMPLES, 1000.0f, 0.5f, SAMPLE_RATE);

    vf_feature_frame last;
    memset(&last, 0, sizeof(last));
    size_t frames = run_stream(frontend, pcm, TONE_SAMPLES, &last);

    /* 1 finestra iniziale da 400 campioni, poi una ogni 160. */
    size_t expected = 1u + (TONE_SAMPLES - 400u) / 160u;
    assert(frames == expected);
    assert(last.frame_index == expected - 1u);
    assert(last.mfcc_count == 13u);

    /* Il tempo del frame k è k * hop / sample_rate: 10 ms esatti di passo. */
    uint64_t expected_ns = ((uint64_t)(expected - 1u) * 160ull * 1000000000ull) / SAMPLE_RATE;
    assert(last.timestamp_ns == expected_ns);

    free(pcm);
    free(memory);
}

static void test_energy_scale(void) {
    void *memory = NULL;
    vf_frontend *frontend = make_frontend(&memory);
    int16_t *pcm = (int16_t *)malloc(sizeof(int16_t) * TONE_SAMPLES);
    assert(pcm != NULL);

    /* Sinusoide di ampiezza 0.5: potenza media 0.125 -> -9.03 dBFS. */
    fill_tone(pcm, TONE_SAMPLES, 1000.0f, 0.5f, SAMPLE_RATE);
    vf_feature_frame loud;
    memset(&loud, 0, sizeof(loud));
    run_stream(frontend, pcm, TONE_SAMPLES, &loud);
    assert(fabsf(loud.energy_db - (-9.03f)) < 0.5f);

    /* Silenzio: sotto il fondo scala, non NaN e non zero positivo. */
    vf_frontend_reset(frontend);
    memset(pcm, 0, sizeof(int16_t) * TONE_SAMPLES);
    vf_feature_frame silence;
    memset(&silence, 0, sizeof(silence));
    run_stream(frontend, pcm, TONE_SAMPLES, &silence);
    assert(silence.energy_db < -90.0f);
    assert(silence.energy_db == silence.energy_db);

    free(pcm);
    free(memory);
}

static void test_spectral_discrimination(void) {
    void *memory = NULL;
    vf_frontend *frontend = make_frontend(&memory);
    int16_t *pcm = (int16_t *)malloc(sizeof(int16_t) * TONE_SAMPLES);
    assert(pcm != NULL);

    vf_feature_frame low, high, low_again;
    memset(&low, 0, sizeof(low));
    memset(&high, 0, sizeof(high));
    memset(&low_again, 0, sizeof(low_again));

    fill_tone(pcm, TONE_SAMPLES, 500.0f, 0.5f, SAMPLE_RATE);
    run_stream(frontend, pcm, TONE_SAMPLES, &low);

    vf_frontend_reset(frontend);
    fill_tone(pcm, TONE_SAMPLES, 4000.0f, 0.5f, SAMPLE_RATE);
    run_stream(frontend, pcm, TONE_SAMPLES, &high);

    vf_frontend_reset(frontend);
    fill_tone(pcm, TONE_SAMPLES, 500.0f, 0.5f, SAMPLE_RATE);
    run_stream(frontend, pcm, TONE_SAMPLES, &low_again);

    /* c1 pesa positivamente i mel bassi e negativamente gli alti: deve calare. */
    assert(low.mfcc[1] > high.mfcc[1]);

    /* Stesso ingresso, stessa uscita: il front-end è deterministico. */
    for (uint16_t k = 0; k < low.mfcc_count; ++k) {
        assert(fabsf(low.mfcc[k] - low_again.mfcc[k]) < 1e-5f);
    }

    /* Due toni diversi non devono collassare sullo stesso vettore. */
    float distance = 0.0f;
    for (uint16_t k = 0; k < low.mfcc_count; ++k) {
        float delta = low.mfcc[k] - high.mfcc[k];
        distance += delta * delta;
    }
    assert(sqrtf(distance) > 1.0f);

    free(pcm);
    free(memory);
}

static void test_partial_push(void) {
    void *memory = NULL;
    vf_frontend *frontend = make_frontend(&memory);
    int16_t pcm[64];
    fill_tone(pcm, 64, 1000.0f, 0.5f, SAMPLE_RATE);

    /* Meno di una finestra: nessun frame, e push non deve mai eccedere lo spazio. */
    vf_feature_frame frame;
    size_t taken = vf_frontend_push_i16(frontend, pcm, 64, 0);
    assert(taken == 64);
    assert(vf_frontend_poll(frontend, &frame) == 0);

    /* Argomenti nulli non devono scrivere né esplodere. */
    assert(vf_frontend_push_i16(NULL, pcm, 64, 0) == 0);
    assert(vf_frontend_push_i16(frontend, NULL, 64, 0) == 0);
    assert(vf_frontend_poll(frontend, NULL) == 0);

    free(memory);
}

int main(void) {
    vf_test_fail_loudly();
    test_memory_contract();
    test_frame_count_and_timestamps();
    test_energy_scale();
    test_spectral_discrimination();
    test_partial_push();
    puts("vf_audio_tests: OK");
    return 0;
}
