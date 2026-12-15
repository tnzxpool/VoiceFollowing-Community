/*
 * SPDX-FileCopyrightText: 2026 Voice Following Project contributors
 * SPDX-License-Identifier: GPL-3.0-only
 */
#include "vf_audio.h"

#include <math.h>
#include <string.h>

#define VF_PI 3.14159265358979323846f
#define VF_EPSILON 1e-10f

struct vf_frontend {
    vf_frontend_config config;
    uint32_t frame_samples;
    uint32_t hop_samples;
    uint32_t fft_size;
    uint32_t bin_count;      /* fft_size / 2 + 1 */

    float *window;           /* frame_samples            */
    float *accumulator;      /* frame_samples            */
    float *real;             /* fft_size                 */
    float *imag;             /* fft_size                 */
    float *power;            /* bin_count                */
    float *mel_bank;         /* mel_count * bin_count    */
    float *mel_energy;       /* mel_count                */
    float *dct;              /* mfcc_count * mel_count   */
    float *twiddle_cos;      /* fft_size / 2             */
    float *twiddle_sin;      /* fft_size / 2             */
    uint32_t *bit_reverse;   /* fft_size                 */

    uint32_t filled;         /* campioni già nell'accumulatore */
    int primed;              /* 1 dopo il primo frame: servono solo hop campioni */
    uint64_t frame_index;
    uint64_t sample_origin;  /* indice del primo campione della finestra corrente */
    uint64_t sample_total;
    uint64_t timestamp_origin_ns;
    int has_origin;
    float previous_sample;   /* continuità della pre-enfasi fra le finestre */
};

static size_t align_up(size_t value) {
    return (value + 7u) & ~(size_t)7u;
}

static uint32_t next_power_of_two(uint32_t value) {
    uint32_t result = 1;
    while (result < value) result <<= 1;
    return result;
}

static float hz_to_mel(float hz) {
    return 2595.0f * log10f(1.0f + hz / 700.0f);
}

static float mel_to_hz(float mel) {
    return 700.0f * (powf(10.0f, mel / 2595.0f) - 1.0f);
}

static int config_is_valid(const vf_frontend_config *config) {
    if (config == NULL) return 0;
    if (config->sample_rate < 8000u || config->sample_rate > 48000u) return 0;
    if (config->frame_ms == 0u || config->hop_ms == 0u) return 0;
    if (config->hop_ms > config->frame_ms) return 0;
    if (config->mel_count == 0u || config->mel_count > VF_MAX_MEL) return 0;
    if (config->mfcc_count == 0u || config->mfcc_count > VF_MAX_MFCC) return 0;
    if (config->mfcc_count > config->mel_count) return 0;
    if (config->preemphasis < 0.0f || config->preemphasis >= 1.0f) return 0;
    if (config->mel_low_hz < 0.0f) return 0;
    return 1;
}

static void derive_sizes(const vf_frontend_config *config, uint32_t *frame_samples,
                         uint32_t *hop_samples, uint32_t *fft_size, uint32_t *bin_count) {
    uint32_t frame = (uint32_t)(((uint64_t)config->sample_rate * config->frame_ms) / 1000u);
    uint32_t hop = (uint32_t)(((uint64_t)config->sample_rate * config->hop_ms) / 1000u);
    if (frame < 2u) frame = 2u;
    if (hop < 1u) hop = 1u;
    if (hop > frame) hop = frame;
    uint32_t fft = next_power_of_two(frame);
    *frame_samples = frame;
    *hop_samples = hop;
    *fft_size = fft;
    *bin_count = fft / 2u + 1u;
}

void vf_frontend_default_config(vf_frontend_config *config, uint32_t sample_rate) {
    if (config == NULL) return;
    config->sample_rate = sample_rate != 0u ? sample_rate : 16000u;
    config->frame_ms = 25u;
    config->hop_ms = 10u;
    config->mel_count = 40u;
    config->mfcc_count = 13u;
    config->preemphasis = 0.97f;
    config->mel_low_hz = 20.0f;
    config->mel_high_hz = 0.0f;
}

size_t vf_frontend_query_memory(const vf_frontend_config *config) {
    if (!config_is_valid(config)) return 0;
    uint32_t frame_samples, hop_samples, fft_size, bin_count;
    derive_sizes(config, &frame_samples, &hop_samples, &fft_size, &bin_count);
    size_t total = align_up(sizeof(struct vf_frontend));
    total += align_up(sizeof(float) * frame_samples);                       /* window      */
    total += align_up(sizeof(float) * frame_samples);                       /* accumulator */
    total += align_up(sizeof(float) * fft_size);                            /* real        */
    total += align_up(sizeof(float) * fft_size);                            /* imag        */
    total += align_up(sizeof(float) * bin_count);                           /* power       */
    total += align_up(sizeof(float) * config->mel_count * bin_count);       /* mel_bank    */
    total += align_up(sizeof(float) * config->mel_count);                   /* mel_energy  */
    total += align_up(sizeof(float) * config->mfcc_count * config->mel_count); /* dct      */
    total += align_up(sizeof(float) * (fft_size / 2u));                     /* twiddle cos */
    total += align_up(sizeof(float) * (fft_size / 2u));                     /* twiddle sin */
    total += align_up(sizeof(uint32_t) * fft_size);                         /* bit reverse */
    return total;
}

typedef struct bump_allocator {
    unsigned char *base;
    size_t used;
    size_t capacity;
    int overflow;
} bump_allocator;

static void *bump_take(bump_allocator *allocator, size_t bytes) {
    size_t chunk = align_up(bytes);
    if (allocator->used + chunk > allocator->capacity) {
        allocator->overflow = 1;
        return NULL;
    }
    void *pointer = allocator->base + allocator->used;
    allocator->used += chunk;
    return pointer;
}

static void build_window(float *window, uint32_t length) {
    if (length == 1u) { window[0] = 1.0f; return; }
    for (uint32_t i = 0; i < length; ++i) {
        window[i] = 0.54f - 0.46f * cosf(2.0f * VF_PI * (float)i / (float)(length - 1u));
    }
}

static void build_bit_reverse(uint32_t *table, uint32_t size) {
    uint32_t bits = 0;
    while ((1u << bits) < size) ++bits;
    for (uint32_t i = 0; i < size; ++i) {
        uint32_t value = 0;
        for (uint32_t bit = 0; bit < bits; ++bit) {
            if (i & (1u << bit)) value |= 1u << (bits - 1u - bit);
        }
        table[i] = value;
    }
}

static void build_twiddles(float *cos_table, float *sin_table, uint32_t size) {
    for (uint32_t i = 0; i < size / 2u; ++i) {
        float angle = -2.0f * VF_PI * (float)i / (float)size;
        cos_table[i] = cosf(angle);
        sin_table[i] = sinf(angle);
    }
}

static void build_mel_bank(float *bank, const vf_frontend_config *config, uint32_t fft_size,
                           uint32_t bin_count) {
    float high = config->mel_high_hz > 0.0f ? config->mel_high_hz : (float)config->sample_rate * 0.5f;
    float nyquist = (float)config->sample_rate * 0.5f;
    if (high > nyquist) high = nyquist;
    float low = config->mel_low_hz < high ? config->mel_low_hz : 0.0f;

    float mel_low = hz_to_mel(low);
    float mel_high = hz_to_mel(high);
    uint32_t mel_count = config->mel_count;
    float bin_width = (float)config->sample_rate / (float)fft_size;

    memset(bank, 0, sizeof(float) * mel_count * bin_count);
    for (uint32_t m = 0; m < mel_count; ++m) {
        float mel_left = mel_low + (mel_high - mel_low) * (float)m / (float)(mel_count + 1u);
        float mel_center = mel_low + (mel_high - mel_low) * (float)(m + 1u) / (float)(mel_count + 1u);
        float mel_right = mel_low + (mel_high - mel_low) * (float)(m + 2u) / (float)(mel_count + 1u);
        float hz_left = mel_to_hz(mel_left);
        float hz_center = mel_to_hz(mel_center);
        float hz_right = mel_to_hz(mel_right);
        float *row = bank + (size_t)m * bin_count;
        for (uint32_t bin = 0; bin < bin_count; ++bin) {
            float hz = (float)bin * bin_width;
            float weight = 0.0f;
            if (hz > hz_left && hz < hz_center && hz_center > hz_left) {
                weight = (hz - hz_left) / (hz_center - hz_left);
            } else if (hz >= hz_center && hz < hz_right && hz_right > hz_center) {
                weight = (hz_right - hz) / (hz_right - hz_center);
            }
            row[bin] = weight;
        }
    }
}

static void build_dct(float *matrix, uint16_t mfcc_count, uint16_t mel_count) {
    float scale = sqrtf(2.0f / (float)mel_count);
    for (uint16_t k = 0; k < mfcc_count; ++k) {
        float factor = k == 0u ? scale * (1.0f / sqrtf(2.0f)) : scale;
        for (uint16_t n = 0; n < mel_count; ++n) {
            matrix[(size_t)k * mel_count + n] =
                factor * cosf(VF_PI * (float)k * ((float)n + 0.5f) / (float)mel_count);
        }
    }
}

vf_audio_result vf_frontend_init(vf_frontend **out, void *memory, size_t memory_size,
                                 const vf_frontend_config *config) {
    if (out == NULL || memory == NULL) return VF_AUDIO_ERR_ARGUMENT;
    if (!config_is_valid(config)) return VF_AUDIO_ERR_CONFIG;
    size_t required = vf_frontend_query_memory(config);
    if (required == 0u || memory_size < required) return VF_AUDIO_ERR_MEMORY;

    uint32_t frame_samples, hop_samples, fft_size, bin_count;
    derive_sizes(config, &frame_samples, &hop_samples, &fft_size, &bin_count);

    bump_allocator allocator = { (unsigned char *)memory, 0, memory_size, 0 };
    struct vf_frontend *frontend = (struct vf_frontend *)bump_take(&allocator, sizeof(struct vf_frontend));
    if (frontend == NULL) return VF_AUDIO_ERR_MEMORY;
    memset(frontend, 0, sizeof(*frontend));
    frontend->config = *config;
    frontend->frame_samples = frame_samples;
    frontend->hop_samples = hop_samples;
    frontend->fft_size = fft_size;
    frontend->bin_count = bin_count;

    frontend->window = (float *)bump_take(&allocator, sizeof(float) * frame_samples);
    frontend->accumulator = (float *)bump_take(&allocator, sizeof(float) * frame_samples);
    frontend->real = (float *)bump_take(&allocator, sizeof(float) * fft_size);
    frontend->imag = (float *)bump_take(&allocator, sizeof(float) * fft_size);
    frontend->power = (float *)bump_take(&allocator, sizeof(float) * bin_count);
    frontend->mel_bank = (float *)bump_take(&allocator, sizeof(float) * config->mel_count * bin_count);
    frontend->mel_energy = (float *)bump_take(&allocator, sizeof(float) * config->mel_count);
    frontend->dct = (float *)bump_take(&allocator, sizeof(float) * config->mfcc_count * config->mel_count);
    frontend->twiddle_cos = (float *)bump_take(&allocator, sizeof(float) * (fft_size / 2u));
    frontend->twiddle_sin = (float *)bump_take(&allocator, sizeof(float) * (fft_size / 2u));
    frontend->bit_reverse = (uint32_t *)bump_take(&allocator, sizeof(uint32_t) * fft_size);
    if (allocator.overflow) return VF_AUDIO_ERR_MEMORY;

    build_window(frontend->window, frame_samples);
    build_bit_reverse(frontend->bit_reverse, fft_size);
    build_twiddles(frontend->twiddle_cos, frontend->twiddle_sin, fft_size);
    build_mel_bank(frontend->mel_bank, config, fft_size, bin_count);
    build_dct(frontend->dct, config->mfcc_count, config->mel_count);
    vf_frontend_reset(frontend);

    *out = frontend;
    return VF_AUDIO_OK;
}

void vf_frontend_reset(vf_frontend *frontend) {
    if (frontend == NULL) return;
    memset(frontend->accumulator, 0, sizeof(float) * frontend->frame_samples);
    frontend->filled = 0;
    frontend->primed = 0;
    frontend->frame_index = 0;
    frontend->sample_origin = 0;
    frontend->sample_total = 0;
    frontend->timestamp_origin_ns = 0;
    frontend->has_origin = 0;
    frontend->previous_sample = 0.0f;
}

uint32_t vf_frontend_frame_samples(const vf_frontend *frontend) {
    return frontend != NULL ? frontend->frame_samples : 0u;
}

uint32_t vf_frontend_hop_samples(const vf_frontend *frontend) {
    return frontend != NULL ? frontend->hop_samples : 0u;
}

size_t vf_frontend_push_i16(vf_frontend *frontend, const int16_t *pcm, size_t count,
                            uint64_t timestamp_ns) {
    if (frontend == NULL || pcm == NULL || count == 0u) return 0;
    if (!frontend->has_origin) {
        frontend->timestamp_origin_ns = timestamp_ns;
        frontend->has_origin = 1;
    }
    uint32_t room = frontend->frame_samples - frontend->filled;
    if (room == 0u) return 0; /* un frame è pronto: il chiamante deve chiamare poll */
    size_t taken = count < (size_t)room ? count : (size_t)room;
    for (size_t i = 0; i < taken; ++i) {
        frontend->accumulator[frontend->filled + i] = (float)pcm[i] / 32768.0f;
    }
    frontend->filled += (uint32_t)taken;
    frontend->sample_total += taken;
    return taken;
}

static void fft_in_place(const vf_frontend *frontend, float *real, float *imag) {
    uint32_t size = frontend->fft_size;
    for (uint32_t i = 0; i < size; ++i) {
        uint32_t j = frontend->bit_reverse[i];
        if (j > i) {
            float tr = real[i]; real[i] = real[j]; real[j] = tr;
            float ti = imag[i]; imag[i] = imag[j]; imag[j] = ti;
        }
    }
    for (uint32_t length = 2; length <= size; length <<= 1) {
        uint32_t half = length >> 1;
        uint32_t step = size / length;
        for (uint32_t start = 0; start < size; start += length) {
            uint32_t angle = 0;
            for (uint32_t k = 0; k < half; ++k) {
                float wr = frontend->twiddle_cos[angle];
                float wi = frontend->twiddle_sin[angle];
                uint32_t even = start + k;
                uint32_t odd = even + half;
                float tr = real[odd] * wr - imag[odd] * wi;
                float ti = real[odd] * wi + imag[odd] * wr;
                real[odd] = real[even] - tr;
                imag[odd] = imag[even] - ti;
                real[even] += tr;
                imag[even] += ti;
                angle += step;
            }
        }
    }
}

int vf_frontend_poll(vf_frontend *frontend, vf_feature_frame *out) {
    if (frontend == NULL || out == NULL) return 0;
    if (frontend->filled < frontend->frame_samples) return 0;

    uint32_t frame_samples = frontend->frame_samples;
    uint32_t fft_size = frontend->fft_size;
    const vf_frontend_config *config = &frontend->config;

    double energy_sum = 0.0;
    float previous = frontend->previous_sample;
    memset(frontend->real, 0, sizeof(float) * fft_size);
    memset(frontend->imag, 0, sizeof(float) * fft_size);
    for (uint32_t i = 0; i < frame_samples; ++i) {
        float sample = frontend->accumulator[i];
        energy_sum += (double)sample * (double)sample;
        float emphasized = sample - config->preemphasis * previous;
        previous = sample;
        frontend->real[i] = emphasized * frontend->window[i];
    }

    fft_in_place(frontend, frontend->real, frontend->imag);
    for (uint32_t bin = 0; bin < frontend->bin_count; ++bin) {
        float re = frontend->real[bin];
        float im = frontend->imag[bin];
        frontend->power[bin] = re * re + im * im;
    }

    uint16_t mel_count = config->mel_count;
    for (uint16_t m = 0; m < mel_count; ++m) {
        const float *row = frontend->mel_bank + (size_t)m * frontend->bin_count;
        float sum = 0.0f;
        for (uint32_t bin = 0; bin < frontend->bin_count; ++bin) sum += row[bin] * frontend->power[bin];
        frontend->mel_energy[m] = logf(sum > VF_EPSILON ? sum : VF_EPSILON);
    }

    uint16_t mfcc_count = config->mfcc_count;
    for (uint16_t k = 0; k < mfcc_count; ++k) {
        const float *row = frontend->dct + (size_t)k * mel_count;
        float sum = 0.0f;
        for (uint16_t m = 0; m < mel_count; ++m) sum += row[m] * frontend->mel_energy[m];
        out->mfcc[k] = sum;
    }
    for (uint16_t k = mfcc_count; k < VF_MAX_MFCC; ++k) out->mfcc[k] = 0.0f;
    out->mfcc_count = mfcc_count;

    double mean_energy = energy_sum / (double)frame_samples;
    out->energy_db = 10.0f * log10f((float)mean_energy > VF_EPSILON ? (float)mean_energy : VF_EPSILON);
    out->frame_index = frontend->frame_index;
    out->timestamp_ns = frontend->timestamp_origin_ns +
        (frontend->sample_origin * 1000000000ull) / (uint64_t)config->sample_rate;

    /* Scorrimento di un hop: la coda della finestra diventa la testa della prossima. */
    uint32_t hop = frontend->hop_samples;
    uint32_t keep = frame_samples - hop;
    frontend->previous_sample = frontend->accumulator[hop - 1u];
    if (keep > 0u) memmove(frontend->accumulator, frontend->accumulator + hop, sizeof(float) * keep);
    frontend->filled = keep;
    frontend->sample_origin += hop;
    frontend->frame_index += 1u;
    frontend->primed = 1;
    return 1;
}
