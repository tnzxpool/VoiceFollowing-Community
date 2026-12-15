/*
 * SPDX-FileCopyrightText: 2026 Voice Following Project contributors
 * SPDX-License-Identifier: GPL-3.0-only
 *
 * Strumento di sviluppo (classe C del blueprint §2.3): NON fa parte del
 * binario distribuito. Legge un WAV PCM16 e scrive una riga JSON per frame,
 * per ispezionare e confrontare il front-end fuori dal percorso realtime.
 */
#include "vf_audio.h"
#include "vf_wav.h"

#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define VF_CHUNK_FRAMES 4096

static void print_usage(void) {
    printf("Uso: vf_features <input.wav> [--out file.jsonl] [--frame-ms N] [--hop-ms N]\n"
           "                 [--mel N] [--mfcc N]\n");
}

int main(int argc, char **argv) {
    const char *input = NULL;
    const char *output = NULL;
    long frame_ms = 25, hop_ms = 10, mel = 40, mfcc = 13;

    for (int i = 1; i < argc; ++i) {
        if (strcmp(argv[i], "--help") == 0) { print_usage(); return 0; }
        else if (strcmp(argv[i], "--out") == 0 && i + 1 < argc) output = argv[++i];
        else if (strcmp(argv[i], "--frame-ms") == 0 && i + 1 < argc) frame_ms = strtol(argv[++i], NULL, 10);
        else if (strcmp(argv[i], "--hop-ms") == 0 && i + 1 < argc) hop_ms = strtol(argv[++i], NULL, 10);
        else if (strcmp(argv[i], "--mel") == 0 && i + 1 < argc) mel = strtol(argv[++i], NULL, 10);
        else if (strcmp(argv[i], "--mfcc") == 0 && i + 1 < argc) mfcc = strtol(argv[++i], NULL, 10);
        else if (argv[i][0] != '-' && input == NULL) input = argv[i];
        else { print_usage(); return 2; }
    }
    if (input == NULL) { print_usage(); return 2; }

    vf_wav_reader reader;
    if (vf_wav_open(&reader, input) != 0) return 3;

    vf_frontend_config config;
    vf_frontend_default_config(&config, reader.sample_rate);
    config.frame_ms = (uint16_t)frame_ms;
    config.hop_ms = (uint16_t)hop_ms;
    config.mel_count = (uint16_t)mel;
    config.mfcc_count = (uint16_t)mfcc;

    size_t needed = vf_frontend_query_memory(&config);
    if (needed == 0) {
        fprintf(stderr, "Configurazione non valida (sample rate %u, frame %ld ms, hop %ld ms, mel %ld, mfcc %ld)\n",
                reader.sample_rate, frame_ms, hop_ms, mel, mfcc);
        vf_wav_close(&reader);
        return 4;
    }
    void *memory = malloc(needed);
    vf_frontend *frontend = NULL;
    if (memory == NULL || vf_frontend_init(&frontend, memory, needed, &config) != VF_AUDIO_OK) {
        fprintf(stderr, "Inizializzazione del front-end fallita\n");
        free(memory);
        vf_wav_close(&reader);
        return 5;
    }

    FILE *sink = stdout;
    if (output != NULL) {
        sink = fopen(output, "wb");
        if (sink == NULL) {
            fprintf(stderr, "Impossibile scrivere %s\n", output);
            free(memory);
            vf_wav_close(&reader);
            return 6;
        }
    }

    int16_t block[VF_CHUNK_FRAMES];
    vf_feature_frame frame;
    uint64_t total_frames = 0;
    uint64_t total_samples = 0;
    for (;;) {
        size_t available = vf_wav_read_mono(&reader, block, VF_CHUNK_FRAMES);
        if (available == 0) break;
        total_samples += available;
        size_t consumed = 0;
        while (consumed < available) {
            size_t taken = vf_frontend_push_i16(frontend, block + consumed, available - consumed, 0);
            if (taken == 0 && !vf_frontend_poll(frontend, &frame)) break;
            if (taken == 0) {
                ++total_frames;
                continue;
            }
            consumed += taken;
            while (vf_frontend_poll(frontend, &frame)) {
                fprintf(sink, "{\"t_ms\":%.2f,\"index\":%llu,\"energyDb\":%.3f,\"mfcc\":[",
                        (double)frame.timestamp_ns / 1e6, (unsigned long long)frame.frame_index,
                        (double)frame.energy_db);
                for (uint16_t k = 0; k < frame.mfcc_count; ++k) {
                    fprintf(sink, "%s%.4f", k == 0 ? "" : ",", (double)frame.mfcc[k]);
                }
                fprintf(sink, "]}\n");
                ++total_frames;
            }
        }
    }

    if (sink != stdout) fclose(sink);
    fprintf(stderr, "%s: %u Hz, %u canali, %llu campioni mono, %llu frame\n", input,
            reader.sample_rate, reader.channels, (unsigned long long)total_samples,
            (unsigned long long)total_frames);
    free(memory);
    vf_wav_close(&reader);
    return 0;
}
