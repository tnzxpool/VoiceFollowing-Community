/*
 * SPDX-FileCopyrightText: 2026 Voice Following Project contributors
 * SPDX-License-Identifier: GPL-3.0-only
 *
 * Lettore WAV PCM 16 bit, condiviso dagli strumenti di sviluppo.
 * Non fa parte del core né del binario distribuito.
 */
#ifndef VF_WAV_H
#define VF_WAV_H

#include <stdint.h>
#include <stdio.h>
#include <stddef.h>

typedef struct vf_wav_reader {
    FILE *file;
    uint32_t sample_rate;
    uint16_t channels;
    uint16_t bits;
    uint32_t data_bytes;
    uint32_t data_read;
} vf_wav_reader;

/* 0 se aperto; scrive il motivo su stderr altrimenti. */
int vf_wav_open(vf_wav_reader *reader, const char *path);

/* Legge fino a max_frames campioni mono; i file stereo vengono mediati. */
size_t vf_wav_read_mono(vf_wav_reader *reader, int16_t *out, size_t max_frames);

void vf_wav_close(vf_wav_reader *reader);

#endif
