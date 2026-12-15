/*
 * SPDX-FileCopyrightText: 2026 Voice Following Project contributors
 * SPDX-License-Identifier: GPL-3.0-only
 *
 * Strumento di sviluppo (classe C): fa attraversare al motore un ingresso
 * dichiarato e stampa la timeline della posizione nel testo, una riga JSON
 * per frame. È il posto dove si guarda cosa ha fatto il decoder, e la forma
 * che avrà l'allineamento quando l'ingresso sarà un WAV vero.
 *
 * Oggi l'ingresso è uno spartito sintetico: nessuna misura acustica esce da
 * qui, e lo strumento lo dichiara in testa all'uscita.
 */
#include "vf_acoustic_synth.h"
#include "vf_decode.h"
#include "vf_wav.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define VF_ALIGN_MAX_TEXT 32768
#define VF_ALIGN_MAX_STEPS 64

static size_t read_text_file(const char *path, char *out, size_t capacity) {
    FILE *file = fopen(path, "rb");
    if (file == NULL) {
        fprintf(stderr, "Impossibile aprire %s\n", path);
        return 0;
    }
    size_t length = fread(out, 1, capacity - 1u, file);
    fclose(file);
    out[length] = '\0';
    return length;
}

/*
 * Spartito: parole separate da virgola.
 *   sing:N  canta N parole      hold:F   tiene il fonema per F frame
 *   sil:F   silenzio            noise:F  segnale perso
 *   skip:N  salta N parole      jump:W   riparte dalla parola W
 */
static uint16_t parse_script(const char *text, vf_synth_step *steps, uint16_t capacity) {
    uint16_t count = 0;
    const char *cursor = text;
    while (*cursor != '\0' && count < capacity) {
        while (*cursor == ',' || *cursor == ' ') ++cursor;
        if (*cursor == '\0') break;
        long value = 0;
        const char *colon = strchr(cursor, ':');
        if (colon != NULL) value = strtol(colon + 1, NULL, 10);
        vf_synth_step *step = &steps[count];
        memset(step, 0, sizeof(*step));
        if (strncmp(cursor, "sing", 4) == 0) { step->op = VF_SYNTH_SING; step->count = (uint16_t)value; }
        else if (strncmp(cursor, "hold", 4) == 0) { step->op = VF_SYNTH_HOLD; step->frames = (uint16_t)value; }
        else if (strncmp(cursor, "sil", 3) == 0) { step->op = VF_SYNTH_SILENCE; step->frames = (uint16_t)value; }
        else if (strncmp(cursor, "noise", 5) == 0) { step->op = VF_SYNTH_NOISE; step->frames = (uint16_t)value; }
        else if (strncmp(cursor, "skip", 4) == 0) { step->op = VF_SYNTH_SKIP; step->count = (uint16_t)value; }
        else if (strncmp(cursor, "jump", 4) == 0) { step->op = VF_SYNTH_JUMP; step->target = (uint16_t)value; }
        else { fprintf(stderr, "Passo non riconosciuto: %s\n", cursor); return 0; }
        ++count;
        const char *comma = strchr(cursor, ',');
        if (comma == NULL) break;
        cursor = comma + 1;
    }
    return count;
}

int main(int argc, char **argv) {
    const char *text_path = NULL;
    const char *script_text = "sing:1000";
    const char *output_path = NULL;
    const char *wav_path = NULL;
    long frames_per_phone = 4;
    long max_frames = 4000;
    vf_lang lang = VF_LANG_IT;

    for (int i = 1; i < argc; ++i) {
        if (strcmp(argv[i], "--text") == 0 && i + 1 < argc) text_path = argv[++i];
        else if (strcmp(argv[i], "--script") == 0 && i + 1 < argc) script_text = argv[++i];
        else if (strcmp(argv[i], "--out") == 0 && i + 1 < argc) output_path = argv[++i];
        else if (strcmp(argv[i], "--wav") == 0 && i + 1 < argc) wav_path = argv[++i];
        else if (strcmp(argv[i], "--frames-per-phone") == 0 && i + 1 < argc)
            frames_per_phone = strtol(argv[++i], NULL, 10);
        else if (strcmp(argv[i], "--max-frames") == 0 && i + 1 < argc)
            max_frames = strtol(argv[++i], NULL, 10);
        else if (strcmp(argv[i], "--lang") == 0 && i + 1 < argc) {
            const char *value = argv[++i];
            if (strcmp(value, "it") == 0) lang = VF_LANG_IT;
            else if (strcmp(value, "en") == 0) lang = VF_LANG_EN;
            else { fprintf(stderr, "Lingua sconosciuta: %s (attese it, en)\n", value); return 2; }
        }
        else {
            printf("Uso: vf_align --text canzone.txt [--script \"sing:3,noise:40,jump:0,sing:5\"]\n"
                   "              [--lang it|en] [--frames-per-phone 4] [--max-frames 4000]\n"
                   "              [--out timeline.jsonl]\n");
            return 2;
        }
    }
    if (text_path == NULL) {
        fprintf(stderr, "Manca --text\n");
        return 2;
    }

    static char text[VF_ALIGN_MAX_TEXT];
    size_t text_length = read_text_file(text_path, text, sizeof(text));
    if (text_length == 0u) return 3;

    void *graph_memory = malloc(vf_graph_query_memory(text_length));
    vf_graph *graph = NULL;
    if (graph_memory == NULL ||
        vf_graph_build_lang(&graph, graph_memory, vf_graph_query_memory(text_length), text,
                            text_length, lang) != VF_GRAPH_OK) {
        fprintf(stderr, "Costruzione del grafo fallita\n");
        free(graph_memory);
        return 4;
    }

    vf_synth_step steps[VF_ALIGN_MAX_STEPS];
    uint16_t step_count = parse_script(script_text, steps, VF_ALIGN_MAX_STEPS);
    if (step_count == 0u) { free(graph_memory); return 5; }

    void *synth_memory = malloc(vf_acoustic_synth_query_memory());
    vf_acoustic_backend synth;
    if (synth_memory == NULL ||
        vf_acoustic_synth_create(&synth, synth_memory, vf_acoustic_synth_query_memory(), graph, steps,
                                 step_count, (uint16_t)frames_per_phone) != VF_ACOUSTIC_OK) {
        fprintf(stderr, "Creazione del backend sintetico fallita\n");
        free(synth_memory);
        free(graph_memory);
        return 6;
    }

    void *decoder_memory = malloc(vf_decoder_query_memory(graph));
    vf_decoder *decoder = NULL;
    if (decoder_memory == NULL ||
        vf_decoder_init(&decoder, decoder_memory, vf_decoder_query_memory(graph), graph, NULL) !=
            VF_DECODE_OK) {
        fprintf(stderr, "Inizializzazione del decoder fallita\n");
        free(decoder_memory);
        free(synth_memory);
        free(graph_memory);
        return 7;
    }

    FILE *sink = stdout;
    if (output_path != NULL) {
        sink = fopen(output_path, "wb");
        if (sink == NULL) { fprintf(stderr, "Impossibile scrivere %s\n", output_path); return 8; }
    }

    /*
     * Due sorgenti di punteggi, una sola catena a valle. Con --wav il replay è
     * deterministico: stesso file, stessa timeline, sempre.
     */
    vf_acoustic_backend *source = &synth;
    void *energy_memory = NULL;
    vf_acoustic_backend energy;
    vf_wav_reader wav;
    void *frontend_memory = NULL;
    vf_frontend *frontend = NULL;
    memset(&wav, 0, sizeof(wav));

    if (wav_path != NULL) {
        if (vf_wav_open(&wav, wav_path) != 0) return 9;
        vf_frontend_config audio_config;
        vf_frontend_default_config(&audio_config, wav.sample_rate);
        size_t audio_needed = vf_frontend_query_memory(&audio_config);
        frontend_memory = malloc(audio_needed);
        if (frontend_memory == NULL ||
            vf_frontend_init(&frontend, frontend_memory, audio_needed, &audio_config) != VF_AUDIO_OK) {
            fprintf(stderr, "Front-end audio non inizializzabile\n");
            return 10;
        }
        energy_memory = malloc(vf_acoustic_energy_query_memory());
        if (energy_memory == NULL ||
            vf_acoustic_energy_create(&energy, energy_memory, vf_acoustic_energy_query_memory(),
                                      -45.0f) != VF_ACOUSTIC_OK) {
            fprintf(stderr, "Backend a energia non creabile\n");
            return 11;
        }
        source = &energy;
    }

    fprintf(stderr, "grafo: %u parole, %u righe, %u stati (lingua: %s)\n",
            vf_graph_word_count(graph), vf_graph_line_count(graph), vf_graph_state_count(graph),
            lang == VF_LANG_EN ? "en" : "it");
    fprintf(stderr, "backend: %s — %s\n", vf_acoustic_kind_name(source->kind),
            source->describe(source->context));
    if (!vf_acoustic_backend_can_measure(source)) {
        fprintf(stderr, "ATTENZIONE: questa timeline NON è una misura di allineamento.\n"
                        "  Serve un backend di natura 'model'; qui la posizione non ha\n"
                        "  fondamento acustico. Vedi docs/adr/ADR-002-backend-acustico.md\n");
    }

    long emitted = 0;
    if (wav_path != NULL) {
        int16_t block[4096];
        vf_feature_frame frame;
        while (emitted < max_frames) {
            size_t available = vf_wav_read_mono(&wav, block, 4096);
            if (available == 0) break;
            size_t consumed = 0;
            while (consumed < available && emitted < max_frames) {
                size_t taken = vf_frontend_push_i16(frontend, block + consumed, available - consumed, 0);
                if (taken == 0 && !vf_frontend_poll(frontend, &frame)) break;
                if (taken > 0) consumed += taken;
                while (vf_frontend_poll(frontend, &frame) && emitted < max_frames) {
                    if (source->push_frame(source->context, &frame) != VF_ACOUSTIC_OK) break;
                    vf_acoustic_posterior posterior;
                    if (!source->poll(source->context, &posterior)) break;
                    if (vf_decoder_push(decoder, &posterior) != VF_DECODE_OK) break;
                    vf_decode_state state;
                    vf_decoder_get(decoder, &state);
                    uint16_t word_length = 0;
                    const char *word_text = state.word_index != VF_GRAPH_NO_WORD
                        ? vf_graph_word_text(graph, state.word_index, &word_length) : NULL;
                    fprintf(sink,
                            "{\"t_ms\":%.1f,\"word\":%d,\"line\":%d,\"text\":\"%.*s\","
                            "\"confidence\":%.3f,\"lost\":%s,\"energyDb\":%.2f,\"measured\":false}\n",
                            (double)state.timestamp_ns / 1e6,
                            state.word_index == VF_GRAPH_NO_WORD ? -1 : (int)state.word_index,
                            (int)state.line_index, (int)word_length, word_text != NULL ? word_text : "",
                            (double)state.confidence, state.is_lost ? "true" : "false",
                            (double)frame.energy_db);
                    ++emitted;
                }
            }
        }
    } else {
        for (long i = 0; i < max_frames; ++i) {
            vf_feature_frame frame;
            memset(&frame, 0, sizeof(frame));
            frame.frame_index = (uint64_t)i;
            frame.timestamp_ns = (uint64_t)i * 10000000ull;
            frame.energy_db = -20.0f;
            frame.mfcc_count = 13u;

            if (synth.push_frame(synth.context, &frame) != VF_ACOUSTIC_OK) break;
            uint16_t truth = vf_acoustic_synth_truth_word(&synth);
            vf_acoustic_posterior posterior;
            if (!synth.poll(synth.context, &posterior)) break;
            if (vf_decoder_push(decoder, &posterior) != VF_DECODE_OK) break;

            vf_decode_state state;
            vf_decoder_get(decoder, &state);
            uint16_t word_length = 0;
            const char *word_text = state.word_index != VF_GRAPH_NO_WORD
                ? vf_graph_word_text(graph, state.word_index, &word_length) : NULL;
            fprintf(sink,
                    "{\"t_ms\":%.1f,\"word\":%d,\"line\":%d,\"text\":\"%.*s\",\"confidence\":%.3f,"
                    "\"lost\":%s,\"truth\":%d,\"measured\":false}\n",
                    (double)state.timestamp_ns / 1e6,
                    state.word_index == VF_GRAPH_NO_WORD ? -1 : (int)state.word_index,
                    (int)state.line_index, (int)word_length, word_text != NULL ? word_text : "",
                    (double)state.confidence, state.is_lost ? "true" : "false",
                    truth == VF_GRAPH_NO_WORD ? -1 : (int)truth);
            ++emitted;
            if (vf_acoustic_synth_finished(&synth)) break;
        }
    }

    fprintf(stderr, "%ld frame emessi\n", emitted);
    if (sink != stdout) fclose(sink);
    vf_wav_close(&wav);
    free(frontend_memory);
    free(energy_memory);
    free(decoder_memory);
    free(synth_memory);
    free(graph_memory);
    return 0;
}
