/*
 * SPDX-FileCopyrightText: 2026 Voice Following Project contributors
 * SPDX-License-Identifier: GPL-3.0-only
 */
#include "vf_core.h"

#include "vf_test_prelude.h"

#include <assert.h>
#include <math.h>
#include <stdio.h>
#include <string.h>

static vf_engine recovery_engine;

static void recovery_load(const char *song) {
    vf_engine_init(&recovery_engine);
    assert(vf_engine_load_text(&recovery_engine, song, strlen(song)) == 0);
    assert(vf_engine_command(&recovery_engine, VF_COMMAND_START) == 0);
}

static void recovery_follow(const char *heard, int final, uint16_t expected) {
    int result = vf_engine_follow_transcript(&recovery_engine, heard, strlen(heard), final);
    if (result < 0 || recovery_engine.current_word != expected) {
        fprintf(stderr, "recovery: [%s], expected %u got %u (result %d)\n",
                heard, expected, recovery_engine.current_word, result);
    }
    assert(result >= 0);
    assert(recovery_engine.current_word == expected);
}

static void test_local_recovery(void) {
    const char *song = "alba strada ponte lanterna calma\naltro tratto";
    recovery_load(song);
    recovery_follow("ponte", 0, 2u); /* One missing/wrong word must not freeze the next anchor. */
    recovery_follow("ponte lanterna", 0, 3u);
    assert(strcmp(recovery_engine.text, song) == 0);

    recovery_load(song);
    recovery_follow("alba detrito ponte", 0, 2u); /* Substitution inside the hypothesis. */
    recovery_follow("alba detrito ponte lanterna", 0, 3u);
    recovery_load(song);
    recovery_follow("alba ponte", 1, 2u); /* Omission inside the hypothesis. */
    recovery_load(song);
    recovery_follow("alba strada detrito", 1, 1u); /* Wrong terminal ASR token. */
    recovery_load(song);
    recovery_follow("alba strada detrito estraneo", 1, 1u);
    recovery_load(song);
    recovery_follow("alba strada detrito estraneo rumore", 1, 0u); /* Stale distant suffix is not enough. */

    recovery_load("alba strada ponte fiume\nriva prato bosco vento\nambra rame luce calma\nultima tappa");
    recovery_follow("ambra rame", 1, 9u); /* Two exact informative words recover two nearby lines. */
    recovery_load("alba strada ponte fiume riva prato bosco vento ramo\n"
                  "sasso fiore foglia neve grano ramo terra prato cielo\n"
                  "ambra rame lanterna luce calma\nultima tappa");
    recovery_follow("ambra rame lanterna", 1, 20u); /* Longer jump requires three new anchors. */
    recovery_load("alba strada ponte fiume riva prato bosco vento ramo\n"
                  "sasso fiore foglia neve grano ramo terra prato cielo\n"
                  "ambra rame lanterna luce calma\nultima tappa");
    recovery_follow("ambra rame", 1, 0u); /* A pair cannot authorize the >16-word jump. */

    const char *long_prefix = "alba strada ponte fiume riva prato bosco vento ramo\n"
                              "sasso fiore foglia neve grano ramo terra prato cielo\n";
    char distant[512];
    snprintf(distant, sizeof(distant), "%swith the lantern here calma", long_prefix);
    recovery_load(distant);
    recovery_follow("with the lantern here", 1, 21u); /* Four exact words with one informative anchor. */
    snprintf(distant, sizeof(distant), "%swith the and here calma", long_prefix);
    recovery_load(distant);
    recovery_follow("with the and here", 1, 0u); /* Four common words do not acquire a far position. */
    snprintf(distant, sizeof(distant), "%swith the lantern here calma", long_prefix);
    recovery_load(distant);
    recovery_follow("with the noise lantern here", 1, 0u); /* One-anchor fallback requires no ASR gaps. */
    snprintf(distant, sizeof(distant), "%swith the extra lantern here calma", long_prefix);
    recovery_load(distant);
    recovery_follow("with the lantern here", 1, 0u); /* Nor may it bridge a missing lyric token. */
    recovery_load("with the lantern here riva prato bosco vento ramo\n"
                  "sasso fiore foglia neve grano ramo terra prato cielo\n"
                  "with the lantern here calma");
    recovery_follow("with the lantern here", 0, 3u); /* The nearer identical phrase wins. */
    recovery_follow("with the lantern here noise", 0, 3u); /* Old phrase plus noise must not become fresh. */
    recovery_load("alba strada ponte fiume riva prato bosco vento ramo\n"
                  "sasso fiore foglia neve grano ramo terra prato\n"
                  "with the lantern here with the lantern here calma");
    recovery_follow("with the lantern here", 1, 0u); /* Ambiguous far phrases are rejected. */

    recovery_load("alba strada ponte fiume riva lanterna calma");
    recovery_follow("lanterna", 1, 0u); /* One unique word beyond four positions is insufficient. */
    recovery_load("alba ponte riva ponte calma");
    recovery_follow("ponte", 1, 0u); /* Repeated informative token is ambiguous. */
    recovery_load("alba strada con la riva calma");
    recovery_follow("con la", 1, 0u); /* Common words alone cannot reacquire after a gap. */
    recovery_load("alba strada\nponte fiume\nriva prato\nambra rame\nultima tappa");
    recovery_follow("ambra rame", 1, 0u); /* Never jump to a third future line. */
    recovery_load("alba strada ponte fiume riva prato bosco vento ramo sasso fiore foglia neve "
                  "grano terra prato cielo pietra erba campo valle monte strada fiume riva "
                  "ambra rame lanterna calma");
    recovery_follow("ambra rame lanterna", 1, 0u); /* Never search the distant chorus. */
    puts("vf_core_tests: local recovery and false-jump guards OK");
}

static void test_partial_history(void) {
    const char *repeat = "amber silver\namber copper\nsteady lantern";
    recovery_load(repeat);
    recovery_follow("amber silver", 0, 2u);
    recovery_follow("amber copper", 0, 2u); /* Changed consumed terminal word is a correction. */
    recovery_follow("amber copper", 1, 2u);

    recovery_load(repeat);
    recovery_follow("amber silver", 0, 2u);
    recovery_follow("amber", 0, 2u);
    recovery_follow("amber copper", 0, 2u); /* Shrink/regrow must retain the consumed extent. */
    recovery_follow("amber copper steady", 0, 4u); /* A genuinely appended informative token can recover. */
    recovery_follow("amber copper steady", 1, 4u);

    recovery_load(repeat);
    recovery_follow("amber silver", 0, 2u);
    recovery_follow("copper amber silver", 0, 2u); /* Retrospective insertion is not a new lyric anchor. */
    recovery_follow("copper amber", 0, 2u);
    recovery_follow("copper amber copper", 1, 2u);

    recovery_load(repeat);
    recovery_follow("amber silver", 1, 2u);
    recovery_follow("amber silver", 1, 2u); /* Duplicate final cannot consume another line. */
    recovery_follow("amber copper", 0, 4u); /* A different segment after final can start anew. */

    recovery_load("amber silver\namber silver\nsteady lantern");
    recovery_follow("amber silver", 0, 2u);
    recovery_follow("amber silver noise", 0, 2u);
    recovery_follow("amber silver amber", 0, 2u);
    recovery_follow("amber silver amber silver", 0, 4u); /* Fresh repetition is allowed, old context pinned. */
    recovery_follow("amber silver amber silver", 1, 4u);

    recovery_load("we go\nwere here\nsteady lantern");
    recovery_follow("we", 0, 0u);
    assert(recovery_engine.heard_consumed_count == 1u);
    recovery_follow("were", 0, 0u); /* Byte-prefix word extension is a revision, not a fresh word. */
    recovery_follow("were", 1, 0u);
    recovery_follow("we go", 1, 2u);
    recovery_follow("were here", 1, 4u);

    recovery_load("alba strada ponte lanterna calma");
    recovery_follow("alba detrito", 0, 0u);
    recovery_follow("alba strada", 0, 1u); /* Previously unconsumed ASR noise may be corrected. */
    assert(vf_engine_command(&recovery_engine, VF_COMMAND_HOLD) == 0);
    recovery_follow("alba strada ponte", 0, 1u);
    assert(recovery_engine.heard_count == 0u && recovery_engine.heard_consumed_count == 0u);
    assert(vf_engine_command(&recovery_engine, VF_COMMAND_RESET) == 0);
    assert(vf_engine_command(&recovery_engine, VF_COMMAND_START) == 0);
    recovery_follow("ponte", 1, 2u);
    assert(vf_engine_command(&recovery_engine, VF_COMMAND_PREVIOUS_WORD) == 0);
    assert(vf_engine_command(&recovery_engine, VF_COMMAND_START) == 0);
    recovery_follow("ponte", 1, 2u); /* Manual reposition clears old acoustic consumption. */
    puts("vf_core_tests: partial revisions, segments and controls OK");
}

static void test_fresh_audio_segment(void) {
    recovery_load("amber silver\namber silver\nsteady lantern");
    recovery_follow("amber silver", 1, 2u);
    recovery_follow("amber silver", 1, 2u); /* Legacy replay guard remains intact. */
    uint64_t revision = recovery_engine.revision, ticks = recovery_engine.processed_ticks;
    float confidence = recovery_engine.confidence;
    vf_engine_begin_transcript_segment(&recovery_engine); /* Host proved genuinely new audio. */
    assert(recovery_engine.current_word == 2u && recovery_engine.status == VF_STATUS_TRACKING);
    assert(recovery_engine.revision == revision && recovery_engine.processed_ticks == ticks);
    assert(recovery_engine.confidence == confidence && recovery_engine.heard_count == 0u);
    assert(recovery_engine.transcript_valid == 0 && recovery_engine.heard_consumed_count == 0u);
    recovery_follow("amber silver", 1, 4u); /* Same words may now denote the next real repetition. */

    assert(vf_engine_command(&recovery_engine, VF_COMMAND_HOLD) == 0);
    revision = recovery_engine.revision;
    vf_engine_begin_transcript_segment(&recovery_engine);
    assert(recovery_engine.status == VF_STATUS_HOLD && recovery_engine.revision == revision);
    recovery_follow("steady lantern", 1, 4u);
    assert(vf_engine_command(&recovery_engine, VF_COMMAND_PREVIOUS_WORD) == 0);
    revision = recovery_engine.revision;
    vf_engine_begin_transcript_segment(&recovery_engine);
    assert(recovery_engine.status == VF_STATUS_MANUAL && recovery_engine.revision == revision);
    recovery_follow("steady lantern", 1, 3u);
    vf_engine_init(&recovery_engine);
    revision = recovery_engine.revision;
    vf_engine_begin_transcript_segment(&recovery_engine);
    assert(recovery_engine.status == VF_STATUS_EMPTY && recovery_engine.word_count == 0u);
    assert(recovery_engine.revision == revision);
    vf_engine_begin_transcript_segment(NULL);

    recovery_load("amber silver\namber silver\nsteady lantern");
    int pending = 0;
    vf_engine_begin_transcript_segment(&recovery_engine);
    assert(vf_engine_follow_transcript_policy(&recovery_engine, "amber silver", 12u, 1, 0, &pending) == 1);
    assert(recovery_engine.current_word == 1u && pending == 1);
    /* Timer repeats the accepted event; it MUST NOT begin another segment. */
    assert(vf_engine_follow_transcript_policy(&recovery_engine, "amber silver", 12u, 0, 1, &pending) == 1);
    assert(recovery_engine.current_word == 2u && pending == 0);
    assert(vf_engine_follow_transcript_policy(&recovery_engine, "amber silver", 12u, 0, 1, &pending) == 0);
    assert(recovery_engine.current_word == 2u && pending == 0);
    puts("vf_core_tests: explicit new audio segments preserve controls and timers OK");
}

static void test_long_partial_and_delayed_recovery(void) {
    char song[1024] = "", partial[1024] = "";
    size_t song_used = 0u, heard_used = 0u;
    for (unsigned i = 0u; i < 40u; ++i) {
        song_used += (size_t)snprintf(song + song_used, sizeof(song) - song_used,
                                    "word%02u%c", i, i % 10u == 9u ? '\n' : ' ');
    }
    recovery_load(song);
    for (unsigned i = 0u; i < 40u; ++i) {
        heard_used += (size_t)snprintf(partial + heard_used, sizeof(partial) - heard_used, "word%02u ", i);
        if (i == 19u) recovery_follow(partial, 0, 20u);
    }
    recovery_follow(partial, 0, 39u); /* Keep the newest 32 tokens, not the beginning forever. */
    assert(recovery_engine.heard_count == VF_TRANSCRIPT_HISTORY);
    assert(recovery_engine.heard_consumed_count == 40u);
    recovery_follow(partial, 1, 39u);

    /* A periodic 32-token tail can be identical after four NEW words, while
     * the full partial still fits the host's 255-byte transcript limit. */
    const char *period[] = { "amber", "silver", "copper", "gold" };
    song_used = 0u;
    for (unsigned i = 0u; i < 40u; ++i)
        song_used += (size_t)snprintf(song + song_used, sizeof(song) - song_used,
                                    "%s%c", period[i % 4u], i % 8u == 7u ? '\n' : ' ');
    recovery_load(song);
    heard_used = 0u;
    for (unsigned i = 0u; i < 36u; ++i) {
        heard_used += (size_t)snprintf(partial + heard_used, sizeof(partial) - heard_used, "%s ", period[i % 4u]);
        if (i % 4u == 3u) recovery_follow(partial, 0, (uint16_t)(i % 8u == 7u ? i + 1u : i));
    }
    assert(heard_used <= 255u && recovery_engine.heard_token_count == 36u);
    recovery_follow(partial, 1, 35u);

    recovery_load("alba strada sorgente calma");
    heard_used = 0u;
    for (unsigned i = 0u; i < 60u; ++i)
        heard_used += (size_t)snprintf(partial + heard_used, sizeof(partial) - heard_used, "noise%02u ", i);
    snprintf(partial + heard_used, sizeof(partial) - heard_used, "sorgente");
    recovery_follow(partial, 1, 2u);

    recovery_load("alba strada ponte lanterna\namber silver\nsteady lantern");
    const char *heard = "alba ponte lanterna rumore";
    int pending = 0;
    assert(vf_engine_follow_transcript_policy(&recovery_engine, heard, strlen(heard), 1, 0, &pending) == 1);
    assert(recovery_engine.current_word == 3u && pending == 1);
    /* Real host timer always supplies is_final=0, including after a final. */
    assert(vf_engine_follow_transcript_policy(&recovery_engine, heard, strlen(heard), 0, 1, &pending) == 1);
    assert(recovery_engine.current_word == 4u && pending == 0);
    assert(recovery_engine.heard_final == 1u);
    assert(vf_engine_follow_transcript_policy(&recovery_engine, heard, strlen(heard), 0, 1, &pending) == 0);
    assert(recovery_engine.current_word == 4u && pending == 0);
    recovery_follow("amber silver", 0, 6u);

    recovery_load("È la sor[Fa]gente luminosa\nI’m ho[C]me now");
    recovery_follow("sorgente", 1, 2u);
    recovery_follow("luminosa", 1, 4u);
    recovery_follow("i'm home now", 1, 6u);
    assert(strcmp(recovery_engine.text, "È la sor[Fa]gente luminosa\nI’m ho[C]me now") == 0);
    puts("vf_core_tests: long hypotheses, delayed recovery and Unicode OK");
}

static void test_revised_pending_line(void) {
    const char *song = "cedro verde cresce piano quercia dorata splende forte "
                       "fiume lento scorre quieto vento sereno\nponte nuovo riparte calmo";
    const char *partial = "cedro verde cresce piano quercia dorata splende forte "
                          "fiume lento scorre quieto vento sereno";
    const char *revised = "cedro verde cresce piano nuvola quercia dorata splende diversa "
                          "fiume lento scorre quieto vento sereno";
    int pending;
    for (int final = 0; final <= 1; ++final) {
        recovery_load(song);
        assert(vf_engine_follow_transcript_policy(&recovery_engine, partial, strlen(partial),
                                                  0, 0, &pending) == 1);
        assert(recovery_engine.current_word == 13u && pending == 1);
        uint64_t revision = recovery_engine.revision;
        uint16_t matches = recovery_engine.transcript_matches;
        assert(vf_engine_follow_transcript_policy(&recovery_engine, revised, strlen(revised),
                                                  final, 0, &pending) == 0);
        /* An exact retained history mapping confirms only the already-heard
         * final word. Insertion/correction earlier in the segment is not new
         * evidence, nor a reason to cancel the host's pending200ms timer. */
        assert(recovery_engine.current_word == 13u && pending == 1);
        assert(recovery_engine.revision == revision);
        assert(recovery_engine.transcript_matches == matches);
        assert(vf_engine_follow_transcript_policy(&recovery_engine, revised, strlen(revised),
                                                  0, 1, &pending) == 1);
        assert(recovery_engine.current_word == 14u && pending == 0);
        assert(vf_engine_follow_transcript_policy(&recovery_engine, revised, strlen(revised),
                                                  1, 0, &pending) == 0);
        assert(recovery_engine.current_word == 14u && pending == 0);
    }
    const char *revoked[] = {
        "cedro verde cresce piano quercia dorata splende forte fiume lento scorre quieto vento",
        "cedro verde cresce piano quercia dorata splende forte fiume lento scorre quieto vento diversa",
        "cedro verde cresce piano quercia dorata splende forte fiume lento scorre quieto vento sereno rumore"
    };
    for (size_t i = 0u; i < sizeof(revoked) / sizeof(revoked[0]); ++i) {
        recovery_load(song);
        assert(vf_engine_follow_transcript_policy(&recovery_engine, partial, strlen(partial),
                                                  0, 0, &pending) == 1 && pending == 1);
        assert(vf_engine_follow_transcript_policy(&recovery_engine, revoked[i], strlen(revoked[i]),
                                                  1, 0, &pending) == 0);
        assert(recovery_engine.current_word == 13u && pending == 0);
        assert(vf_engine_follow_transcript_policy(&recovery_engine, revoked[i], strlen(revoked[i]),
                                                  0, 1, &pending) == 0);
        assert(recovery_engine.current_word == 13u && pending == 0);
    }
    /* Matching spelling at a different consumed position must not confirm the
     * current final word, even though both end with the same common word. */
    recovery_load("cedro la quercia la\ncedro la quercia la");
    assert(vf_engine_follow_transcript_policy(&recovery_engine, "cedro la quercia la", 19u,
                                              0, 0, &pending) == 1 && pending == 1);
    assert(recovery_engine.current_word == 3u);
    assert(vf_engine_follow_transcript_policy(&recovery_engine, "cedro la", 8u,
                                              1, 0, &pending) == 0 && pending == 0);
    assert(recovery_engine.current_word == 3u);

    /* A retained penultimate token never starts a line timer. */
    recovery_load("cedro cresce quieto\nponte riparte");
    assert(vf_engine_follow_transcript_policy(&recovery_engine, "cedro cresce", 12u,
                                              0, 0, &pending) == 1 && pending == 0);
    assert(vf_engine_follow_transcript_policy(&recovery_engine, "nuvola cedro cresce", 19u,
                                              1, 0, &pending) == 0 && pending == 0);
    assert(recovery_engine.current_word == 1u);

    recovery_load(song);
    assert(vf_engine_follow_transcript_policy(&recovery_engine, partial, strlen(partial),
                                              0, 0, &pending) == 1 && pending == 1);
    assert(vf_engine_command(&recovery_engine, VF_COMMAND_HOLD) == 0);
    assert(vf_engine_follow_transcript_policy(&recovery_engine, revised, strlen(revised),
                                              1, 1, &pending) == 0 && pending == 0);
    assert(recovery_engine.current_word == 13u && recovery_engine.status == VF_STATUS_HOLD);
    assert(vf_engine_command(&recovery_engine, VF_COMMAND_RESET) == 0);
    assert(vf_engine_follow_transcript_policy(&recovery_engine, revised, strlen(revised),
                                              0, 1, &pending) == 0 && pending == 0);
    assert(recovery_engine.current_word == 0u && !recovery_engine.transcript_valid);
    puts("vf_core_tests: retained final-word history and revocation guards OK");
}

int main(void) {
    vf_engine repeat;
    vf_engine_init(&repeat);
    const char chorus[] = "il sole splende nel cielo\ncamminiamo lungo il fiume\nil sole splende nel cielo";
    assert(vf_engine_load_text(&repeat, chorus, strlen(chorus)) == 0);
    assert(vf_engine_command(&repeat, VF_COMMAND_START) == 0);
    assert(vf_engine_follow_transcript(&repeat, "il", 2, 0) == 0);
    assert(vf_engine_follow_transcript(&repeat, "fiume", 5, 0) == 0);
    vf_engine_begin_transcript_segment(&repeat);
    assert(vf_engine_follow_transcript(&repeat, "il sole", 7, 0) == 1);
    assert(repeat.current_word == 1);
    const char *part1 = "il sole splende nel cielo";
    const char *part2 = "camminiamo lungo il fiume";
    assert(vf_engine_follow_transcript(&repeat, part1, strlen(part1), 1) == 1);
    assert(repeat.current_word == 5);
    vf_engine_begin_transcript_segment(&repeat);
    assert(vf_engine_follow_transcript(&repeat, part2, strlen(part2), 1) == 1);
    assert(repeat.current_word == 9);
    vf_engine_begin_transcript_segment(&repeat);
    assert(vf_engine_follow_transcript(&repeat, part1, strlen(part1), 1) == 1);
    assert(repeat.current_word == 13);
    vf_test_fail_loudly();
    vf_engine engine;
    vf_engine_init(&engine);
    assert(engine.status == VF_STATUS_EMPTY);

    const char *text = "prima riga qui\nseconda riga ora\nterza riga fine";
    assert(vf_engine_load_text(&engine, text, strlen(text)) == 0);
    assert(engine.line_count == 3);
    assert(engine.word_count == 9);
    assert(engine.status == VF_STATUS_HOLD);

    assert(vf_engine_command(&engine, VF_COMMAND_START) == 0);
    assert(engine.status == VF_STATUS_TRACKING);
    assert(vf_engine_tick(&engine, 0.80f) == 0);
    assert(engine.current_word == 1);

    assert(vf_engine_command(&engine, VF_COMMAND_NEXT_LINE) == 0);
    assert(engine.words[engine.current_word].line == 1);
    assert(engine.status == VF_STATUS_MANUAL);

    assert(vf_engine_command(&engine, VF_COMMAND_START) == 0);
    assert(vf_engine_tick(&engine, 0.10f) == 0);
    assert(engine.status == VF_STATUS_LOST);

    char snapshot[4096];
    size_t length = vf_engine_snapshot_json(&engine, snapshot, sizeof(snapshot));
    assert(length > 0);
    assert(strstr(snapshot, "\"status\":\"LOST\"") != NULL);
    assert(strstr(snapshot, "\"currentLine\":\"seconda riga ora\"") != NULL);

    assert(vf_engine_command(&engine, VF_COMMAND_RESET) == 0);
    assert(engine.current_word == 0);
    assert(engine.status == VF_STATUS_HOLD);

    /* Un input fuori contratto viene respinto atomicamente, senza troncare il brano. */
    char oversized_line[VF_MAX_LINE_BYTES + 2];
    memset(oversized_line, 'a', sizeof(oversized_line));
    oversized_line[sizeof(oversized_line) - 1] = '\0';
    uint64_t revision_before = engine.revision;
    assert(vf_engine_load_text(&engine, oversized_line, strlen(oversized_line)) != 0);
    assert(engine.line_count == 3);
    assert(engine.word_count == 9);
    assert(engine.revision == revision_before);

    char too_many_lines[(VF_MAX_LINES + 1) * 2 + 1];
    size_t used = 0;
    for (size_t i = 0; i < VF_MAX_LINES + 1; ++i) {
        too_many_lines[used++] = 'a';
        too_many_lines[used++] = '\n';
    }
    too_many_lines[used] = '\0';
    assert(vf_engine_load_text(&engine, too_many_lines, used) != 0);
    assert(engine.line_count == 3 && engine.word_count == 9);

    char too_many_words[VF_MAX_WORDS * 2 + 64];
    used = 0;
    for (size_t i = 0; i < VF_MAX_WORDS + 1; ++i) {
        too_many_words[used++] = 'a';
        too_many_words[used++] = i % 200 == 199 ? '\n' : ' ';
    }
    too_many_words[used] = '\0';
    assert(vf_engine_load_text(&engine, too_many_words, used) != 0);
    assert(engine.line_count == 3 && engine.word_count == 9);

    float confidence_before = engine.confidence;
    assert(vf_engine_tick(&engine, NAN) != 0);
    assert(engine.confidence == confidence_before);

    /* Un'ipotesi reale si aggancia al testo noto senza usare il tick simulato. */
    assert(vf_engine_command(&engine, VF_COMMAND_RESET) == 0);
    assert(vf_engine_command(&engine, VF_COMMAND_START) == 0);
    assert(vf_engine_follow_transcript(&engine, "prima riga", 10u, 0) == 1);
    assert(engine.current_word == 1u);
    assert(engine.status == VF_STATUS_TRACKING);
    assert(engine.confidence > 0.60f);
    assert(vf_engine_follow_transcript(&engine, "parola inesistente", 18u, 1) == 0);
    assert(engine.current_word == 1u);
    assert(vf_engine_command(&engine, VF_COMMAND_HOLD) == 0);
    assert(vf_engine_follow_transcript(&engine, "qui seconda", 12u, 1) == 0);
    assert(engine.current_word == 1u);

    /* L'ultima parola porta subito in primo piano la riga successiva. */
    assert(vf_engine_command(&engine, VF_COMMAND_START) == 0);
    assert(vf_engine_follow_transcript(&engine, "prima riga qui", 14u, 0) == 1);
    assert(engine.current_word == 3u);
    assert(engine.words[engine.current_word].line == 1u);
    assert(engine.words[engine.current_word].word_in_line == 0u);

    /* Una parola comune non sceglie l'occorrenza piu' lontana nella finestra. */
    vf_engine repeated_engine;
    vf_engine_init(&repeated_engine);
    const char *repeated_text = "qui la luce resta e la notte arriva";
    assert(vf_engine_load_text(&repeated_engine, repeated_text, strlen(repeated_text)) == 0);
    assert(vf_engine_command(&repeated_engine, VF_COMMAND_NEXT_WORD) == 0);
    assert(vf_engine_command(&repeated_engine, VF_COMMAND_START) == 0);
    assert(repeated_engine.current_word == 1u);
    assert(vf_engine_follow_transcript(&repeated_engine, "la", 2u, 0) == 0);
    assert(repeated_engine.current_word == 1u);

    /* r10: una parola informativa univoca recupera al massimo quattro posizioni;
     * una parola comune isolata richiede invece il contesto precedente. */
    vf_engine distant_engine;
    vf_engine_init(&distant_engine);
    const char *distant_text = "qui siamo dentro una sera chiara";
    assert(vf_engine_load_text(&distant_engine, distant_text, strlen(distant_text)) == 0);
    assert(vf_engine_command(&distant_engine, VF_COMMAND_START) == 0);
    assert(vf_engine_follow_transcript(&distant_engine, "sera", 4u, 1) == 1);
    assert(distant_engine.current_word == 4u);
    assert(vf_engine_command(&distant_engine, VF_COMMAND_RESET) == 0);
    assert(vf_engine_command(&distant_engine, VF_COMMAND_START) == 0);
    assert(vf_engine_follow_transcript(&distant_engine, "siamo", 5u, 0) == 0);
    assert(distant_engine.current_word == 0u);
    assert(vf_engine_follow_transcript(&distant_engine, "qui siamo", 9u, 1) == 1);
    assert(distant_engine.current_word == 1u);
    assert(vf_engine_follow_transcript(&distant_engine, "dentro una", 10u, 0) == 1);
    assert(distant_engine.current_word == 3u);

    /* Parziale, finale e timer non consumano due righe uguali con la stessa voce. */
    vf_engine repeated_line_engine;
    vf_engine_init(&repeated_line_engine);
    const char *repeated_lines = "resta qui\nresta qui\npoi vai";
    assert(vf_engine_load_text(&repeated_line_engine, repeated_lines, strlen(repeated_lines)) == 0);
    assert(vf_engine_command(&repeated_line_engine, VF_COMMAND_START) == 0);
    assert(vf_engine_follow_transcript(&repeated_line_engine, "resta qui", 9u, 0) == 1);
    assert(repeated_line_engine.current_word == 2u);
    assert(vf_engine_follow_transcript(&repeated_line_engine, "resta qui", 9u, 1) == 0);
    assert(repeated_line_engine.current_word == 2u);
    assert(vf_engine_follow_transcript(&repeated_line_engine, "resta qui resta", 15u, 0) == 0);
    assert(vf_engine_follow_transcript(&repeated_line_engine, "resta qui resta qui", 19u, 0) == 1);
    assert(repeated_line_engine.current_word == 4u);

    /* Solo l'ultima parola puo' restare a cavallo in attesa del timer host. */
    vf_engine bridge_engine;
    vf_engine_init(&bridge_engine);
    assert(vf_engine_load_text(&bridge_engine, text, strlen(text)) == 0);
    assert(vf_engine_command(&bridge_engine, VF_COMMAND_START) == 0);
    int pending_rollover = 0;
    /* La penultima parola avanza normalmente e non apre mai il timer di riga. */
    assert(vf_engine_follow_transcript_policy(&bridge_engine, "prima riga", 10u, 0,
                                              0, &pending_rollover) == 1);
    assert(pending_rollover == 0);
    assert(bridge_engine.current_word == 1u);
    assert(vf_engine_follow_transcript_policy(&bridge_engine, "prima riga qui", 14u, 0,
                                              0, &pending_rollover) == 1);
    assert(pending_rollover == 1);
    assert(bridge_engine.current_word == 2u);
    assert(bridge_engine.words[bridge_engine.current_word].word_in_line == 2u);
    assert(vf_engine_follow_transcript_policy(&bridge_engine, "prima riga qui", 14u, 0,
                                              1, &pending_rollover) == 1);
    assert(pending_rollover == 0);
    assert(bridge_engine.current_word == 3u);

    vf_engine final_bridge_engine;
    vf_engine_init(&final_bridge_engine);
    assert(vf_engine_load_text(&final_bridge_engine, text, strlen(text)) == 0);
    assert(vf_engine_command(&final_bridge_engine, VF_COMMAND_START) == 0);
    assert(vf_engine_follow_transcript_policy(&final_bridge_engine, "prima riga qui", 14u, 1,
                                              0, &pending_rollover) == 1);
    assert(pending_rollover == 1);
    assert(final_bridge_engine.current_word == 2u);
    assert(vf_engine_follow_transcript_policy(&final_bridge_engine, "prima riga qui", 14u, 1,
                                              1, &pending_rollover) == 1);
    assert(pending_rollover == 0);
    assert(final_bridge_engine.current_word == 3u);

    /* Gli accordi ChordPro restano nel testo visivo ma non diventano parole da seguire. */
    vf_engine chord_engine;
    vf_engine_init(&chord_engine);
    const char *chord_text = "[Am]Questa [F]sera\n[G] Domani";
    assert(vf_engine_load_text(&chord_engine, chord_text, strlen(chord_text)) == 0);
    assert(chord_engine.line_count == 2u);
    assert(chord_engine.word_count == 3u);
    assert(chord_engine.words[0].length == 6u);
    assert(strncmp(chord_engine.text + chord_engine.words[0].offset, "Questa", 6u) == 0);
    assert(strncmp(chord_engine.text + chord_engine.words[1].offset, "sera", 4u) == 0);
    assert(strncmp(chord_engine.text + chord_engine.words[2].offset, "Domani", 6u) == 0);
    assert(vf_engine_command(&chord_engine, VF_COMMAND_START) == 0);
    assert(vf_engine_follow_transcript(&chord_engine, "questa sera", 11u, 0) == 1);
    assert(chord_engine.current_word == 2u);
    length = vf_engine_snapshot_json(&chord_engine, snapshot, sizeof(snapshot));
    assert(length > 0u);
    assert(strstr(snapshot, "\"previousLine\":\"[Am]Questa [F]sera\"") != NULL);
    assert(strstr(snapshot, "\"currentLine\":\"[G] Domani\"") != NULL);

    /* Gli accordi dentro la sillaba non spezzano la parola e non contaminano il match. */
    vf_engine inline_engine;
    vf_engine_init(&inline_engine);
    const char *inline_text = "[Do]Acqua dalla sor[Fa]gente\nGe[Sol]su vive";
    assert(vf_engine_load_text(&inline_engine, inline_text, strlen(inline_text)) == 0);
    assert(inline_engine.line_count == 2u);
    assert(inline_engine.word_count == 5u);
    assert(strncmp(inline_engine.text + inline_engine.words[2].offset,
                   "sor[Fa]gente", 12u) == 0);
    assert(vf_engine_command(&inline_engine, VF_COMMAND_START) == 0);
    assert(vf_engine_follow_transcript(&inline_engine, "acqua dalla sorgente", 20u, 1) == 1);
    assert(inline_engine.current_word == 3u);
    assert(inline_engine.words[inline_engine.current_word].line == 1u);
    assert(vf_engine_follow_transcript(&inline_engine, "gesu vive", 9u, 1) == 1);

    vf_engine accented_engine;
    vf_engine_init(&accented_engine);
    const char *accented_song = "È già qui\nPerché va";
    assert(vf_engine_load_text(&accented_engine, accented_song, strlen(accented_song)) == 0);
    assert(vf_engine_command(&accented_engine, VF_COMMAND_START) == 0);
    const char *accented_transcript = "è già qui";
    assert(vf_engine_follow_transcript(&accented_engine, accented_transcript,
                                       strlen(accented_transcript), 1) == 1);
    assert(accented_engine.current_word == 3u);
    assert(accented_engine.words[accented_engine.current_word].line == 1u);
    assert(inline_engine.current_word == 4u);
    length = vf_engine_snapshot_json(&inline_engine, snapshot, sizeof(snapshot));
    assert(length > 0u);
    assert(strstr(snapshot, "\"currentLine\":\"Ge[Sol]su vive\"") != NULL);
    /* Copied smart apostrophes compare like ASCII; this is not an accent model. */
    const char *english_spellings[] = {
        "I’m goin’ ho[C]me\nNext phrase",
        "I‘m goin‘ ho[C]me\nNext phrase",
        "Iʼm goinʼ ho[C]me\nNext phrase"
    };
    for (size_t i = 0u; i < sizeof(english_spellings) / sizeof(english_spellings[0]); ++i) {
        vf_engine_init(&accented_engine);
        assert(vf_engine_load_text(&accented_engine, english_spellings[i], strlen(english_spellings[i])) == 0);
        assert(vf_engine_command(&accented_engine, VF_COMMAND_START) == 0);
        assert(vf_engine_follow_transcript(&accented_engine, "i'm goin home", 13u, 1) == 1);
        assert(accented_engine.current_word == 3u);
        assert(strcmp(accented_engine.text, english_spellings[i]) == 0);
    }
    vf_engine_init(&accented_engine);
    const char *no_fuzzy_song = "going wanting\nnext phrase";
    assert(vf_engine_load_text(&accented_engine, no_fuzzy_song, strlen(no_fuzzy_song)) == 0);
    assert(vf_engine_command(&accented_engine, VF_COMMAND_START) == 0);
    assert(vf_engine_follow_transcript(&accented_engine, "gonna wanna", 11u, 1) == 0);
    assert(accented_engine.current_word == 0u);
    test_local_recovery();
    test_partial_history();
    test_fresh_audio_segment();
    test_long_partial_and_delayed_recovery();
    test_revised_pending_line();
    puts("vf_core_tests: OK");
    return 0;
}

