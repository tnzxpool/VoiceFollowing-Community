/*
 * SPDX-FileCopyrightText: 2026 Voice Following Project contributors
 * SPDX-License-Identifier: GPL-3.0-only
 */
#include "vf_wav.h"

#include <string.h>

static uint32_t read_u32(const unsigned char *p) {
    return (uint32_t)p[0] | ((uint32_t)p[1] << 8) | ((uint32_t)p[2] << 16) | ((uint32_t)p[3] << 24);
}

static uint16_t read_u16(const unsigned char *p) {
    return (uint16_t)((uint16_t)p[0] | ((uint16_t)p[1] << 8));
}

int vf_wav_open(vf_wav_reader *reader, const char *path) {
    if (reader == NULL || path == NULL) return -1;
    memset(reader, 0, sizeof(*reader));
    reader->file = fopen(path, "rb");
    if (reader->file == NULL) {
        fprintf(stderr, "Impossibile aprire %s\n", path);
        return -1;
    }
    unsigned char header[12];
    if (fread(header, 1, sizeof(header), reader->file) != sizeof(header) ||
        memcmp(header, "RIFF", 4) != 0 || memcmp(header + 8, "WAVE", 4) != 0) {
        fprintf(stderr, "Non è un file WAV RIFF: %s\n", path);
        return -1;
    }
    int have_format = 0;
    for (;;) {
        unsigned char chunk[8];
        if (fread(chunk, 1, sizeof(chunk), reader->file) != sizeof(chunk)) break;
        uint32_t size = read_u32(chunk + 4);
        if (memcmp(chunk, "fmt ", 4) == 0) {
            unsigned char format[16];
            if (size < sizeof(format) || fread(format, 1, sizeof(format), reader->file) != sizeof(format)) {
                fprintf(stderr, "Blocco fmt illeggibile\n");
                return -1;
            }
            uint16_t tag = read_u16(format);
            reader->channels = read_u16(format + 2);
            reader->sample_rate = read_u32(format + 4);
            reader->bits = read_u16(format + 14);
            if (tag != 1 && tag != 0xFFFE) {
                fprintf(stderr, "Formato non PCM (tag %u): converti in PCM 16 bit\n", tag);
                return -1;
            }
            if (size > sizeof(format)) fseek(reader->file, (long)(size - sizeof(format)), SEEK_CUR);
            have_format = 1;
        } else if (memcmp(chunk, "data", 4) == 0) {
            reader->data_bytes = size;
            break;
        } else {
            fseek(reader->file, (long)(size + (size & 1u)), SEEK_CUR);
        }
    }
    if (!have_format || reader->data_bytes == 0) {
        fprintf(stderr, "WAV senza blocco fmt o data utilizzabile\n");
        return -1;
    }
    if (reader->bits != 16) {
        fprintf(stderr, "Sono supportati solo 16 bit per campione (trovati %u)\n", reader->bits);
        return -1;
    }
    if (reader->channels < 1 || reader->channels > 2) {
        fprintf(stderr, "Sono supportati 1 o 2 canali (trovati %u)\n", reader->channels);
        return -1;
    }
    return 0;
}

size_t vf_wav_read_mono(vf_wav_reader *reader, int16_t *out, size_t max_frames) {
    if (reader == NULL || reader->file == NULL || out == NULL) return 0;
    size_t produced = 0;
    while (produced < max_frames && reader->data_read < reader->data_bytes) {
        int16_t interleaved[2];
        size_t want = reader->channels;
        if (fread(interleaved, sizeof(int16_t), want, reader->file) != want) break;
        reader->data_read += (uint32_t)(sizeof(int16_t) * want);
        out[produced++] = reader->channels == 1
            ? interleaved[0]
            : (int16_t)(((int32_t)interleaved[0] + (int32_t)interleaved[1]) / 2);
    }
    return produced;
}

void vf_wav_close(vf_wav_reader *reader) {
    if (reader != NULL && reader->file != NULL) {
        fclose(reader->file);
        reader->file = NULL;
    }
}
