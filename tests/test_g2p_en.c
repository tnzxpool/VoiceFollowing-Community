/*
 * SPDX-FileCopyrightText: 2026 Voice Following Project contributors
 * SPDX-License-Identifier: GPL-3.0-only
 *
 * Il G2P inglese non è esatto e non può esserlo senza dizionario (vedi la nota
 * in testa a vf_g2p_en.c). Questi test fissano il comportamento ATTESO, non la
 * pronuncia ideale: dove la regola sbaglia di proposito, il test lo scrive e lo
 * dichiara, così un cambio futuro si vede invece di scivolare.
 */
#include "vf_g2p.h"

#include "vf_test_prelude.h"

#include <assert.h>
#include <stdio.h>
#include <string.h>

static void expect(const char *word, const char *expected) {
    vf_phone_unit units[64];
    size_t count = vf_g2p_word_lang(VF_LANG_EN, word, strlen(word), units, 64);

    char actual[256];
    size_t written = 0;
    for (size_t i = 0; i < count; ++i) {
        const char *name = vf_phone_name(units[i].phone);
        int n = snprintf(actual + written, sizeof(actual) - written, "%s%s%s",
                         i == 0 ? "" : " ", name, units[i].geminate ? ":" : "");
        if (n < 0) break;
        written += (size_t)n;
    }
    actual[written] = '\0';
    if (strcmp(actual, expected) != 0) {
        printf("g2p/en '%s': atteso [%s], ottenuto [%s]\n", word, expected, actual);
        assert(0);
    }
}

int main(void) {
    vf_test_fail_loudly();

    /* ── Le parole del brano di prova (esempi/when-the-saints…) ── */
    expect("when", "w e n");
    expect("the", "dh ah");
    expect("saints", "s e j n t s");
    expect("go", "g o w");
    expect("marching", "m a r ch i ng");
    expect("in", "i n");
    expect("Oh", "o w");
    expect("Lord", "l ao r d");
    expect("I", "a j");
    expect("want", "w ao n t");
    expect("to", "t u");
    expect("be", "b i");
    expect("that", "dh ae t");
    expect("number", "n ah m b er");
    expect("sun", "s ah n");
    expect("shine", "sh a j n");
    /* La vocale della sillaba finale atona si indebolisce: CMUdict conferma
       T R AH1 M P AH0 T. L'attesa scritta a mano diceva "e" ed era sbagliata;
       l'ha corretta il banco di misura, non un'opinione. */
    expect("trumpet", "t r ah m p ah t");
    expect("sounds", "s a w n d z");
    expect("call", "k ao l");
    expect("its", "i t s");

    /* ── Digrammi consonantici ── */
    expect("think", "th i ng k");
    expect("this", "dh i s");
    expect("sing", "s i ng");
    expect("church", "ch er ch");
    expect("school", "s k u l");
    expect("phone", "f o w n");
    expect("night", "n a j t");
    expect("know", "n o w");
    expect("measure", "m i zh er");

    /* ── La e muta finale allunga la vocale e non si pronuncia ── */
    expect("time", "t a j m");
    expect("make", "m e j k");
    expect("home", "hh o w m");

    /* ── Digrammi vocalici e vocali con r ── */
    expect("rain", "r e j n");
    expect("day", "d e j");
    expect("boat", "b o w t");
    expect("house", "hh a w s");
    expect("boy", "b ao j");
    expect("moon", "m u n");
    expect("car", "k a r");
    expect("bird", "b er d");
    expect("my", "m a j");
    expect("happy", "hh ae p i");

    /*
     * ── Sbagli noti, fissati apposta ──
     * "refuse" ha la s sonora, /rɪˈfjuːz/: la regola la lascia sorda perché la
     * -se finale è sonora in refuse e rose ma sorda in house e case, e senza
     * dizionario non si distinguono. Errore piccolo: il decoder lo assorbe.
     */
    expect("refuse", "r e f u s");

    /* Le doppie inglesi non sono geminate: nessuna unità allungata. */
    vf_phone_unit units[16];
    size_t n = vf_g2p_word_lang(VF_LANG_EN, "call", 4, units, 16);
    assert(n == 3u);
    for (size_t i = 0; i < n; ++i) assert(units[i].geminate == 0u);

    /* La lingua cambia il risultato: stessa stringa, due letture. */
    vf_phone_unit it_units[16], en_units[16];
    size_t it_n = vf_g2p_word_lang(VF_LANG_IT, "come", 4, it_units, 16);
    size_t en_n = vf_g2p_word_lang(VF_LANG_EN, "come", 4, en_units, 16);
    assert(it_n == 4u);   /* k o m e */
    assert(en_n == 3u);   /* k ah m  */
    assert(en_units[1].phone == VF_PHONE_AH);

    /* vf_g2p_word resta l'italiano, per i chiamanti che c'erano prima. */
    size_t legacy = vf_g2p_word("casa", 4, it_units, 16);
    assert(legacy == 4u);
    assert(it_units[0].phone == VF_PHONE_K);

    /* Argomenti non validi e lingua sconosciuta. */
    assert(vf_g2p_word_lang(VF_LANG_EN, NULL, 4, units, 16) == 0);
    assert(vf_g2p_word_lang(VF_LANG_EN, "sun", 3, NULL, 16) == 0);
    assert(vf_g2p_word_lang((vf_lang)42, "sun", 3, units, 16) == 0);

    /* Le unità inglesi sono vocali per il grafo: contano per la permanenza. */
    assert(vf_phone_is_vowel(VF_PHONE_AE) == 1);
    assert(vf_phone_is_vowel(VF_PHONE_AH) == 1);
    assert(vf_phone_is_vowel(VF_PHONE_AO) == 1);
    assert(vf_phone_is_vowel(VF_PHONE_ER) == 1);
    assert(vf_phone_is_vowel(VF_PHONE_NG) == 0);
    assert(vf_phone_is_vowel(VF_PHONE_TH) == 0);

    puts("vf_g2p_en_tests: OK");
    return 0;
}
