/*
 * SPDX-FileCopyrightText: 2026 Voice Following Project contributors
 * SPDX-License-Identifier: GPL-3.0-only
 */
#include "vf_g2p.h"

#include "vf_test_prelude.h"

#include <assert.h>
#include <stdio.h>
#include <string.h>

/* Confronta la trascrizione con una sequenza attesa scritta per nome. */
static void expect(const char *word, const char *expected) {
    vf_phone_unit units[64];
    size_t count = vf_g2p_word(word, strlen(word), units, 64);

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
        printf("g2p '%s': atteso [%s], ottenuto [%s]\n", word, expected, actual);
        assert(0);
    }
}

int main(void) {
    vf_test_fail_loudly();
    /* Le regole che cambiano il suono in base a ciò che segue. */
    expect("casa", "k a s a");
    expect("cena", "ch e n a");
    expect("ciao", "ch a o");
    expect("chi", "k i");
    expect("gatto", "g a t: o");
    expect("gelo", "jj e l o");
    expect("giorno", "jj o r n o");
    expect("ghiro", "g i r o");
    expect("gnomo", "ny o m o");
    expect("figlio", "f i ly o");
    expect("gli", "ly i");
    expect("pesce", "p e sh e");
    expect("scuola", "s k w o l a");

    /* Doppie: una sola unità, tenuta più a lungo. */
    expect("palla", "p a l: a");
    expect("acqua", "a k: w a");
    expect("faccia", "f a ch: a");

    /* Semivocali, h muta, gruppi con u. */
    expect("piano", "p j a n o");
    expect("uomo", "w o m o");
    expect("quando", "k w a n d o");
    expect("hanno", "a n: o");
    expect("guerra", "g w e r: a");

    /* Accentate: la vocale resta quella, l'accento non è un fonema a sé. */
    expect("città", "ch i t: a");
    expect("perché", "p e r k e");

    /* Punteggiatura e apostrofi non producono unità. */
    expect("l'amore,", "l a m o r e");
    expect("...", "");

    /* Le vocali doppie restano due unità: non sono geminate. */
    vf_phone_unit units[16];
    size_t count = vf_g2p_word("zoo", 3, units, 16);
    assert(count == 3);
    assert(units[0].phone == VF_PHONE_TS);
    assert(units[1].phone == VF_PHONE_O && units[1].geminate == 0);
    assert(units[2].phone == VF_PHONE_O && units[2].geminate == 0);

    assert(vf_phone_is_vowel(VF_PHONE_A) == 1);
    assert(vf_phone_is_vowel(VF_PHONE_T) == 0);
    assert(vf_phone_is_silence(VF_PHONE_SP) == 1);
    assert(vf_g2p_word(NULL, 4, units, 16) == 0);
    assert(vf_g2p_word("casa", 4, NULL, 16) == 0);

    puts("vf_g2p_tests: OK");
    return 0;
}
