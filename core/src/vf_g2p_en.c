/*
 * SPDX-FileCopyrightText: 2026 Voice Following Project contributors
 * SPDX-License-Identifier: GPL-3.0-only
 *
 * Conversione grafema-fonema per l'inglese. Regole scritte dall'ortografia
 * della lingua: nessun codice, dizionario o tabella di terzi (blueprint §6.2).
 *
 * ── Cosa aspettarsi, detto prima ──────────────────────────────────────────
 * L'italiano si legge quasi sempre come si scrive, e le sue regole lo coprono
 * quasi tutto. L'inglese no. Nessun insieme di regole senza dizionario
 * trascrive l'inglese per intero, e la beffa è che le parole PIÙ FREQUENTI
 * sono anche le più irregolari: one, two, of, said, come, love, would.
 *
 * La risposta non è fingere che le regole bastino, ma dividere il lavoro:
 *   1. un elenco di eccezioni, corto e dichiarato, per le irregolari comuni;
 *   2. regole contestuali per tutto il resto.
 * Quello che resta sbagliato è un errore NOTO, non una sorpresa.
 *
 * Per l'allineamento forzato questo basta più di quanto sembri: il testo è già
 * noto, il decoder tollera lo scarto con i salti penalizzati, e sbagliare una
 * vocale su una parola non fa perdere la posizione. Non basterebbe per una
 * sintesi vocale, che qui non facciamo.
 *
 * ── Semplificazioni deliberate ────────────────────────────────────────────
 * - Coppie tesa/lassa collassate (beat/bit, fool/full): l'ortografia non le
 *   distingue in modo affidabile, vedi la nota d'inventario in vf_g2p.h.
 * - Dittonghi come vocale più semivocale (day = e+j, go = o+w), non unità a sé.
 * - Nessuna riduzione delle sillabe atone a vocale indistinta: servirebbe
 *   sapere dove cade l'accento, che l'ortografia inglese non scrive. Le vocali
 *   atone restano piene. È il limite più grosso di questo modulo.
 * - Doppie assorbite senza allungamento: in inglese non sono geminate.
 */
#include "vf_g2p.h"
#include "vf_g2p_internal.h"

#include <string.h>

/* ── Normalizzazione ─────────────────────────────────────────────────────── */

static int en_is_letter(unsigned char c) { return c >= 'a' && c <= 'z'; }

static int en_is_vowel_letter(unsigned char c) {
    return c == 'a' || c == 'e' || c == 'i' || c == 'o' || c == 'u';
}

/* Le vocali "che contano" per la sillaba includono y quando non è iniziale. */
static int en_is_vowelish(unsigned char c) {
    return en_is_vowel_letter(c) || c == 'y';
}

/*
 * Minuscolo ASCII; apostrofi, trattini e punteggiatura scartati. Le accentate
 * non appartengono all'ortografia inglese: se compaiono (prestiti come café)
 * si riducono alla vocale di base, che è la lettura che ne fa un anglofono.
 */
static size_t en_normalize(const char *word, size_t length,
                           unsigned char *out, size_t capacity) {
    size_t written = 0;
    for (size_t i = 0; i < length && written < capacity; ++i) {
        unsigned char c = (unsigned char)word[i];
        if (c >= 'A' && c <= 'Z') { out[written++] = (unsigned char)(c - 'A' + 'a'); continue; }
        if (en_is_letter(c)) { out[written++] = c; continue; }
        if (c == 0xC3u && i + 1 < length) {
            unsigned char next = (unsigned char)word[++i];
            switch (next) {
                case 0xA0: case 0xA1: case 0xA2: out[written++] = 'a'; break;
                case 0xA8: case 0xA9: case 0xAA: out[written++] = 'e'; break;
                case 0xAC: case 0xAD: case 0xAE: out[written++] = 'i'; break;
                case 0xB2: case 0xB3: case 0xB4: out[written++] = 'o'; break;
                case 0xB9: case 0xBA: case 0xBB: out[written++] = 'u'; break;
                default: break;
            }
            continue;
        }
    }
    return written;
}

/* ── Eccezioni: le irregolari che nessuna regola prende ──────────────────── */

static const uint8_t EX_the[]     = { VF_PHONE_DH, VF_PHONE_AH };
static const uint8_t EX_a[]       = { VF_PHONE_AH };
static const uint8_t EX_of[]      = { VF_PHONE_AH, VF_PHONE_V };
static const uint8_t EX_to[]      = { VF_PHONE_T, VF_PHONE_U };
static const uint8_t EX_do[]      = { VF_PHONE_D, VF_PHONE_U };
static const uint8_t EX_does[]    = { VF_PHONE_D, VF_PHONE_AH, VF_PHONE_Z };
static const uint8_t EX_who[]     = { VF_PHONE_HH, VF_PHONE_U };
static const uint8_t EX_two[]     = { VF_PHONE_T, VF_PHONE_U };
static const uint8_t EX_one[]     = { VF_PHONE_W, VF_PHONE_AH, VF_PHONE_N };
static const uint8_t EX_once[]    = { VF_PHONE_W, VF_PHONE_AH, VF_PHONE_N, VF_PHONE_S };
static const uint8_t EX_said[]    = { VF_PHONE_S, VF_PHONE_E, VF_PHONE_D };
static const uint8_t EX_says[]    = { VF_PHONE_S, VF_PHONE_E, VF_PHONE_Z };
static const uint8_t EX_come[]    = { VF_PHONE_K, VF_PHONE_AH, VF_PHONE_M };
static const uint8_t EX_some[]    = { VF_PHONE_S, VF_PHONE_AH, VF_PHONE_M };
static const uint8_t EX_done[]    = { VF_PHONE_D, VF_PHONE_AH, VF_PHONE_N };
static const uint8_t EX_gone[]    = { VF_PHONE_G, VF_PHONE_AO, VF_PHONE_N };
static const uint8_t EX_none[]    = { VF_PHONE_N, VF_PHONE_AH, VF_PHONE_N };
static const uint8_t EX_love[]    = { VF_PHONE_L, VF_PHONE_AH, VF_PHONE_V };
static const uint8_t EX_have[]    = { VF_PHONE_HH, VF_PHONE_AE, VF_PHONE_V };
static const uint8_t EX_give[]    = { VF_PHONE_G, VF_PHONE_I, VF_PHONE_V };
static const uint8_t EX_live[]    = { VF_PHONE_L, VF_PHONE_I, VF_PHONE_V };
static const uint8_t EX_been[]    = { VF_PHONE_B, VF_PHONE_I, VF_PHONE_N };
static const uint8_t EX_was[]     = { VF_PHONE_W, VF_PHONE_AH, VF_PHONE_Z };
static const uint8_t EX_what[]    = { VF_PHONE_W, VF_PHONE_AH, VF_PHONE_T };
static const uint8_t EX_want[]    = { VF_PHONE_W, VF_PHONE_AO, VF_PHONE_N, VF_PHONE_T };
static const uint8_t EX_would[]   = { VF_PHONE_W, VF_PHONE_U, VF_PHONE_D };
static const uint8_t EX_could[]   = { VF_PHONE_K, VF_PHONE_U, VF_PHONE_D };
static const uint8_t EX_should[]  = { VF_PHONE_SH, VF_PHONE_U, VF_PHONE_D };
static const uint8_t EX_you[]     = { VF_PHONE_J, VF_PHONE_U };
static const uint8_t EX_your[]    = { VF_PHONE_J, VF_PHONE_AO, VF_PHONE_R };
static const uint8_t EX_eye[]     = { VF_PHONE_A, VF_PHONE_J };
static const uint8_t EX_i[]       = { VF_PHONE_A, VF_PHONE_J };
static const uint8_t EX_oh[]      = { VF_PHONE_O, VF_PHONE_W };
static const uint8_t EX_go[]      = { VF_PHONE_G, VF_PHONE_O, VF_PHONE_W };
static const uint8_t EX_great[]   = { VF_PHONE_G, VF_PHONE_R, VF_PHONE_E, VF_PHONE_J, VF_PHONE_T };
static const uint8_t EX_again[]   = { VF_PHONE_AH, VF_PHONE_G, VF_PHONE_E, VF_PHONE_N };
static const uint8_t EX_many[]    = { VF_PHONE_M, VF_PHONE_E, VF_PHONE_N, VF_PHONE_I };
static const uint8_t EX_any[]     = { VF_PHONE_E, VF_PHONE_N, VF_PHONE_I };
static const uint8_t EX_friend[]  = { VF_PHONE_F, VF_PHONE_R, VF_PHONE_E, VF_PHONE_N, VF_PHONE_D };
static const uint8_t EX_heart[]   = { VF_PHONE_HH, VF_PHONE_A, VF_PHONE_R, VF_PHONE_T };
static const uint8_t EX_sure[]    = { VF_PHONE_SH, VF_PHONE_AO, VF_PHONE_R };
static const uint8_t EX_both[]    = { VF_PHONE_B, VF_PHONE_O, VF_PHONE_W, VF_PHONE_TH };
static const uint8_t EX_laugh[]   = { VF_PHONE_L, VF_PHONE_AE, VF_PHONE_F };
static const uint8_t EX_enough[]  = { VF_PHONE_I, VF_PHONE_N, VF_PHONE_AH, VF_PHONE_F };
static const uint8_t EX_through[] = { VF_PHONE_TH, VF_PHONE_R, VF_PHONE_U };
static const uint8_t EX_though[]  = { VF_PHONE_DH, VF_PHONE_O, VF_PHONE_W };
static const uint8_t EX_thought[] = { VF_PHONE_TH, VF_PHONE_AO, VF_PHONE_T };
static const uint8_t EX_get[]     = { VF_PHONE_G, VF_PHONE_E, VF_PHONE_T };
static const uint8_t EX_girl[]    = { VF_PHONE_G, VF_PHONE_ER, VF_PHONE_L };
static const uint8_t EX_begin[]   = { VF_PHONE_B, VF_PHONE_I, VF_PHONE_G, VF_PHONE_I, VF_PHONE_N };
static const uint8_t EX_head[]    = { VF_PHONE_HH, VF_PHONE_E, VF_PHONE_D };
static const uint8_t EX_bread[]   = { VF_PHONE_B, VF_PHONE_R, VF_PHONE_E, VF_PHONE_D };
static const uint8_t EX_dead[]    = { VF_PHONE_D, VF_PHONE_E, VF_PHONE_D };
static const uint8_t EX_death[]   = { VF_PHONE_D, VF_PHONE_E, VF_PHONE_TH };
static const uint8_t EX_know[]    = { VF_PHONE_N, VF_PHONE_O, VF_PHONE_W };
static const uint8_t EX_low[]     = { VF_PHONE_L, VF_PHONE_O, VF_PHONE_W };
static const uint8_t EX_show[]    = { VF_PHONE_SH, VF_PHONE_O, VF_PHONE_W };
static const uint8_t EX_grow[]    = { VF_PHONE_G, VF_PHONE_R, VF_PHONE_O, VF_PHONE_W };
static const uint8_t EX_slow[]    = { VF_PHONE_S, VF_PHONE_L, VF_PHONE_O, VF_PHONE_W };
static const uint8_t EX_snow[]    = { VF_PHONE_S, VF_PHONE_N, VF_PHONE_O, VF_PHONE_W };
static const uint8_t EX_blow[]    = { VF_PHONE_B, VF_PHONE_L, VF_PHONE_O, VF_PHONE_W };
static const uint8_t EX_throw[]   = { VF_PHONE_TH, VF_PHONE_R, VF_PHONE_O, VF_PHONE_W };
static const uint8_t EX_own[]     = { VF_PHONE_O, VF_PHONE_W, VF_PHONE_N };
static const uint8_t EX_soul[]    = { VF_PHONE_S, VF_PHONE_O, VF_PHONE_W, VF_PHONE_L };
static const uint8_t EX_hear[]    = { VF_PHONE_HH, VF_PHONE_I, VF_PHONE_R };
static const uint8_t EX_near[]    = { VF_PHONE_N, VF_PHONE_I, VF_PHONE_R };
static const uint8_t EX_year[]    = { VF_PHONE_J, VF_PHONE_I, VF_PHONE_R };
static const uint8_t EX_dear[]    = { VF_PHONE_D, VF_PHONE_I, VF_PHONE_R };
static const uint8_t EX_there[]   = { VF_PHONE_DH, VF_PHONE_E, VF_PHONE_R };
static const uint8_t EX_where[]   = { VF_PHONE_W, VF_PHONE_E, VF_PHONE_R };
static const uint8_t EX_here[]    = { VF_PHONE_HH, VF_PHONE_I, VF_PHONE_R };
static const uint8_t EX_are[]     = { VF_PHONE_A, VF_PHONE_R };
static const uint8_t EX_were[]    = { VF_PHONE_W, VF_PHONE_ER };
static const uint8_t EX_wants[]   = { VF_PHONE_W, VF_PHONE_AO, VF_PHONE_N, VF_PHONE_T, VF_PHONE_S };
static const uint8_t EX_island[]  = { VF_PHONE_A, VF_PHONE_J, VF_PHONE_L, VF_PHONE_AH, VF_PHONE_N, VF_PHONE_D };
static const uint8_t EX_women[]   = { VF_PHONE_W, VF_PHONE_I, VF_PHONE_M, VF_PHONE_I, VF_PHONE_N };
static const uint8_t EX_water[]   = { VF_PHONE_W, VF_PHONE_AO, VF_PHONE_T, VF_PHONE_ER };

/*
 * Le parole in "th" iniziale che sono SONORE. È un elenco chiuso: in inglese il
 * th iniziale è sordo ovunque tranne in un pugno di parole grammaticali, che
 * sono però fra le più frequenti in assoluto.
 */
static const uint8_t EX_this[]  = { VF_PHONE_DH, VF_PHONE_I, VF_PHONE_S };
static const uint8_t EX_that[]  = { VF_PHONE_DH, VF_PHONE_AE, VF_PHONE_T };
static const uint8_t EX_these[] = { VF_PHONE_DH, VF_PHONE_I, VF_PHONE_Z };
static const uint8_t EX_those[] = { VF_PHONE_DH, VF_PHONE_O, VF_PHONE_W, VF_PHONE_Z };
static const uint8_t EX_they[]  = { VF_PHONE_DH, VF_PHONE_E, VF_PHONE_J };
static const uint8_t EX_them[]  = { VF_PHONE_DH, VF_PHONE_E, VF_PHONE_M };
static const uint8_t EX_then[]  = { VF_PHONE_DH, VF_PHONE_E, VF_PHONE_N };
static const uint8_t EX_than[]  = { VF_PHONE_DH, VF_PHONE_AE, VF_PHONE_N };
static const uint8_t EX_their[] = { VF_PHONE_DH, VF_PHONE_E, VF_PHONE_R };

typedef struct en_exception {
    const char *word;
    const uint8_t *phones;
    uint8_t count;
} en_exception;

#define EN_EX(w, arr) { w, arr, (uint8_t)(sizeof(arr) / sizeof((arr)[0])) }

static const en_exception EXCEPTIONS[] = {
    EN_EX("the", EX_the),         EN_EX("a", EX_a),             EN_EX("of", EX_of),
    EN_EX("to", EX_to),           EN_EX("do", EX_do),           EN_EX("does", EX_does),
    EN_EX("who", EX_who),         EN_EX("two", EX_two),         EN_EX("one", EX_one),
    EN_EX("once", EX_once),       EN_EX("said", EX_said),       EN_EX("says", EX_says),
    EN_EX("come", EX_come),       EN_EX("some", EX_some),       EN_EX("done", EX_done),
    EN_EX("gone", EX_gone),       EN_EX("none", EX_none),       EN_EX("love", EX_love),
    EN_EX("have", EX_have),       EN_EX("give", EX_give),       EN_EX("live", EX_live),
    EN_EX("been", EX_been),       EN_EX("was", EX_was),         EN_EX("what", EX_what),
    EN_EX("want", EX_want),       EN_EX("wants", EX_wants),     EN_EX("would", EX_would),
    EN_EX("could", EX_could),     EN_EX("should", EX_should),   EN_EX("you", EX_you),
    EN_EX("your", EX_your),       EN_EX("eye", EX_eye),         EN_EX("i", EX_i),
    EN_EX("oh", EX_oh),           EN_EX("go", EX_go),           EN_EX("great", EX_great),
    EN_EX("again", EX_again),     EN_EX("many", EX_many),       EN_EX("any", EX_any),
    EN_EX("friend", EX_friend),   EN_EX("heart", EX_heart),     EN_EX("sure", EX_sure),
    EN_EX("both", EX_both),       EN_EX("laugh", EX_laugh),     EN_EX("enough", EX_enough),
    EN_EX("through", EX_through), EN_EX("though", EX_though),   EN_EX("thought", EX_thought),
    EN_EX("get", EX_get),         EN_EX("girl", EX_girl),       EN_EX("begin", EX_begin),
    EN_EX("head", EX_head),       EN_EX("bread", EX_bread),     EN_EX("dead", EX_dead),
    EN_EX("death", EX_death),     EN_EX("know", EX_know),       EN_EX("low", EX_low),
    EN_EX("show", EX_show),       EN_EX("grow", EX_grow),       EN_EX("slow", EX_slow),
    EN_EX("snow", EX_snow),       EN_EX("blow", EX_blow),       EN_EX("throw", EX_throw),
    EN_EX("own", EX_own),         EN_EX("soul", EX_soul),       EN_EX("hear", EX_hear),
    EN_EX("near", EX_near),       EN_EX("year", EX_year),       EN_EX("dear", EX_dear),
    EN_EX("there", EX_there),     EN_EX("where", EX_where),     EN_EX("here", EX_here),
    EN_EX("are", EX_are),         EN_EX("were", EX_were),       EN_EX("island", EX_island),
    EN_EX("women", EX_women),     EN_EX("water", EX_water),
    EN_EX("this", EX_this),       EN_EX("that", EX_that),       EN_EX("these", EX_these),
    EN_EX("those", EX_those),     EN_EX("they", EX_they),       EN_EX("them", EX_them),
    EN_EX("then", EX_then),       EN_EX("than", EX_than),       EN_EX("their", EX_their)
};

#define EN_EXCEPTION_COUNT (sizeof(EXCEPTIONS) / sizeof(EXCEPTIONS[0]))

static const en_exception *find_exception(const unsigned char *letters, size_t count) {
    for (size_t i = 0; i < EN_EXCEPTION_COUNT; ++i) {
        const char *w = EXCEPTIONS[i].word;
        if (strlen(w) != count) continue;
        if (memcmp(w, letters, count) == 0) return &EXCEPTIONS[i];
    }
    return NULL;
}

/* ── Regole ──────────────────────────────────────────────────────────────── */

/*
 * "e muta" finale: in make, time, home la e non si pronuncia e allunga la
 * vocale della sillaba. Vera quando la parola finisce in vocale-consonante-e
 * ed è più lunga di tre lettere; falsa per be, he, me, the, e per i gruppi
 * -le finali (little), dove la e resta sillabica.
 */
static int has_magic_e(const unsigned char *s, size_t count) {
    if (count < 4u) return 0;
    if (s[count - 1u] != 'e') return 0;
    unsigned char before = s[count - 2u];
    if (en_is_vowelish(before) || before == 'l' || before == 'r') return 0;
    return en_is_vowelish(s[count - 3u]);
}

/*
 * Sillabazione approssimata: conta i gruppi di vocali contigue e, per ogni
 * lettera, dice in quale gruppo cade. Non è una divisione in sillabe corretta —
 * serve solo a sapere se siamo nell'ULTIMA sillaba di una parola lunga, che è
 * dove l'inglese riduce le vocali.
 */
static void syllable_map(const unsigned char *s, size_t count,
                         uint8_t *index_out, uint8_t *total_out) {
    uint8_t group = 0;
    int in_vowels = 0;
    for (size_t i = 0; i < count; ++i) {
        if (en_is_vowelish(s[i])) {
            if (!in_vowels) { in_vowels = 1; if (group < 255u) ++group; }
        } else {
            in_vowels = 0;
        }
        index_out[i] = group > 0u ? (uint8_t)(group - 1u) : 0u;
    }
    *total_out = group;
}

/*
 * Sillaba aperta: vocale seguita da UNA sola consonante e poi da un'altra
 * vocale (bro-ken, o-pen, la-ter). In inglese lì la vocale tende a restare
 * "lunga", cioè dittongata. Vale per a e o, che sono regolari; NON per e ed i,
 * dove le eccezioni sono più della regola (never, given, river, city) e
 * applicarla peggiora la misura invece di migliorarla.
 */
static int open_syllable(const unsigned char *s, size_t count, size_t i) {
    if (i + 2u >= count) return 0;
    if (en_is_vowelish(s[i + 1u])) return 0;
    return en_is_vowelish(s[i + 2u]);
}

/* Sonora davanti: decide se la s finale suona z (sounds, ways) o s (saints). */
static int voiced_before(unsigned char c) {
    return en_is_vowel_letter(c) || c == 'b' || c == 'd' || c == 'g' || c == 'l' ||
           c == 'm' || c == 'n' || c == 'r' || c == 'v' || c == 'w' || c == 'y' ||
           c == 'z';
}

size_t vf_g2p_word_en(const char *word, size_t length, vf_phone_unit *out, size_t capacity) {
    if (word == NULL || out == NULL || capacity == 0u || length == 0u) return 0;

    unsigned char s[VF_G2P_MAX_LETTERS];
    size_t count = en_normalize(word, length, s, sizeof(s));
    if (count == 0u) return 0;

    vf_g2p_emitter sink = { out, capacity, 0, 0, 0 };   /* niente geminate in inglese */

    const en_exception *ex = find_exception(s, count);
    if (ex != NULL) {
        for (uint8_t k = 0; k < ex->count && sink.count < capacity; ++k) {
            vf_g2p_emit(&sink, ex->phones[k]);
        }
        return sink.count;
    }

    const int magic_e = has_magic_e(s, count);
    const size_t last = count - 1u;

    /*
     * Riduzione delle sillabe atone. L'inglese indebolisce le vocali che non
     * portano l'accento, e l'ortografia non dice dove cade — ma un appiglio
     * regolare c'è: nelle parole di più sillabe l'ULTIMA è quasi sempre atona
     * (trumpet, reason, common). Si applica solo ad a e o: e ed i in sillaba
     * atona tendono all'altra vocale indebolita, non a questa, e cambiarle
     * peggiora invece di migliorare. Misurato: vedi tools/vf_g2p_bench.
     */
    uint8_t syllable_index[VF_G2P_MAX_LETTERS];
    uint8_t syllable_total = 0;
    syllable_map(s, count, syllable_index, &syllable_total);
    const int reduce_last = (syllable_total >= 2u) && !magic_e;

    size_t i = 0;
    while (i < count && sink.count < capacity) {
        unsigned char c  = s[i];
        unsigned char n1 = i + 1u < count ? s[i + 1u] : 0;
        unsigned char n2 = i + 2u < count ? s[i + 2u] : 0;
        unsigned char prev = i > 0u ? s[i - 1u] : 0;

        /* ── consonanti mute all'inizio o in fondo ── */
        if (i == 0u && ((c == 'k' && n1 == 'n') || (c == 'g' && n1 == 'n') ||
                        (c == 'w' && n1 == 'r') || (c == 'p' && n1 == 's'))) {
            i += 1u; continue;                       /* know, gnaw, write, psalm */
        }
        if (c == 'b' && i == last && prev == 'm') { i += 1u; continue; }   /* climb */

        switch (c) {
            /* ── digrammi consonantici ── */
            case 't':
                if (n1 == 'h') {
                    /* -tion, -tial: il gruppo suona sh */
                    vf_g2p_emit(&sink, VF_PHONE_TH);
                    i += 2u; continue;
                }
                if (n1 == 'i' && n2 == 'o' && i + 3u < count && s[i + 3u] == 'n') {
                    vf_g2p_emit(&sink, VF_PHONE_SH);
                    vf_g2p_emit(&sink, VF_PHONE_AH);
                    vf_g2p_emit(&sink, VF_PHONE_N);
                    i += 4u; continue;                                     /* nation */
                }
                vf_g2p_emit(&sink, VF_PHONE_T); i += 1u; continue;

            case 's':
                if (n1 == 'h') { vf_g2p_emit(&sink, VF_PHONE_SH); i += 2u; continue; }
                if (n1 == 'c' && (n2 == 'h')) {
                    vf_g2p_emit(&sink, VF_PHONE_S); vf_g2p_emit(&sink, VF_PHONE_K);
                    i += 3u; continue;                                     /* school */
                }
                /*
                 * Fra vocale e semivocale la s si palatalizza: measure, vision,
                 * pleasure. Serve la vocale PRIMA, altrimenti prenderebbe anche
                 * consume e pursue, dove la s resta sorda.
                 */
                if (i > 0u && en_is_vowel_letter(prev) &&
                    (n1 == 'u' || (n1 == 'i' && i + 2u < count && en_is_vowel_letter(n2)))) {
                    vf_g2p_emit(&sink, VF_PHONE_ZH); i += 1u; continue;
                }
                /* s finale sonorizzata dal contesto: sounds, ways, sins */
                if (i == last && i > 0u && voiced_before(prev)) {
                    vf_g2p_emit(&sink, VF_PHONE_Z); i += 1u; continue;
                }
                vf_g2p_emit(&sink, VF_PHONE_S); i += 1u; continue;

            case 'c':
                if (n1 == 'h') {
                    /* chr-, chl- vengono dal greco e suonano k: christ, chlorine */
                    if (n2 == 'r' || n2 == 'l') {
                        vf_g2p_emit(&sink, VF_PHONE_K); i += 2u; continue;
                    }
                    vf_g2p_emit(&sink, VF_PHONE_CH); i += 2u; continue;
                }
                if (n1 == 'k') { vf_g2p_emit(&sink, VF_PHONE_K); i += 2u; continue; }
                if (n1 == 'e' || n1 == 'i' || n1 == 'y') {
                    vf_g2p_emit(&sink, VF_PHONE_S); i += 1u; continue;     /* city, cent */
                }
                vf_g2p_emit(&sink, VF_PHONE_K); i += 1u; continue;

            case 'p':
                if (n1 == 'h') { vf_g2p_emit(&sink, VF_PHONE_F); i += 2u; continue; }
                vf_g2p_emit(&sink, VF_PHONE_P); i += 1u; continue;

            case 'g':
                if (n1 == 'h') {
                    if (i == 0u) { vf_g2p_emit(&sink, VF_PHONE_G); i += 2u; continue; }
                    i += 2u; continue;                  /* night, light: muto */
                }
                if (n1 == 'e' || n1 == 'i' || n1 == 'y') {
                    vf_g2p_emit(&sink, VF_PHONE_JJ); i += 1u; continue;    /* gem, gym */
                }
                vf_g2p_emit(&sink, VF_PHONE_G); i += 1u; continue;

            case 'n':
                if (n1 == 'g' && (i + 2u >= count || !en_is_vowelish(n2))) {
                    vf_g2p_emit(&sink, VF_PHONE_NG); i += 2u; continue;    /* sing */
                }
                if (n1 == 'g' && i + 2u < count && en_is_vowelish(n2)) {
                    /* marching, singer: il gruppo resta nasale velare */
                    vf_g2p_emit(&sink, VF_PHONE_NG); i += 2u; continue;
                }
                if (n1 == 'k') {
                    vf_g2p_emit(&sink, VF_PHONE_NG); vf_g2p_emit(&sink, VF_PHONE_K);
                    i += 2u; continue;                                     /* think */
                }
                vf_g2p_emit(&sink, VF_PHONE_N); i += 1u; continue;

            case 'w':
                if (n1 == 'h') { vf_g2p_emit(&sink, VF_PHONE_W); i += 2u; continue; }
                vf_g2p_emit(&sink, VF_PHONE_W); i += 1u; continue;

            case 'q':
                vf_g2p_emit(&sink, VF_PHONE_K);
                if (n1 == 'u') { vf_g2p_emit(&sink, VF_PHONE_W); i += 2u; continue; }
                i += 1u; continue;

            case 'x':
                vf_g2p_emit(&sink, VF_PHONE_K); vf_g2p_emit(&sink, VF_PHONE_S);
                i += 1u; continue;

            case 'h': vf_g2p_emit(&sink, VF_PHONE_HH); i += 1u; continue;
            case 'j': vf_g2p_emit(&sink, VF_PHONE_JJ); i += 1u; continue;
            case 'b': vf_g2p_emit(&sink, VF_PHONE_B); i += 1u; continue;
            case 'd': vf_g2p_emit(&sink, VF_PHONE_D); i += 1u; continue;
            case 'f': vf_g2p_emit(&sink, VF_PHONE_F); i += 1u; continue;
            case 'k': vf_g2p_emit(&sink, VF_PHONE_K); i += 1u; continue;
            case 'l': vf_g2p_emit(&sink, VF_PHONE_L); i += 1u; continue;
            case 'm': vf_g2p_emit(&sink, VF_PHONE_M); i += 1u; continue;
            case 'v': vf_g2p_emit(&sink, VF_PHONE_V); i += 1u; continue;
            case 'z': vf_g2p_emit(&sink, VF_PHONE_Z); i += 1u; continue;
            case 'r': vf_g2p_emit(&sink, VF_PHONE_R); i += 1u; continue;

            /* ── vocali ── */
            case 'a':
                if (n1 == 'i' || n1 == 'y') {                      /* rain, day */
                    vf_g2p_emit(&sink, VF_PHONE_E); vf_g2p_emit(&sink, VF_PHONE_J);
                    i += 2u; continue;
                }
                if (n1 == 'u' || n1 == 'w') {                      /* cause, saw */
                    vf_g2p_emit(&sink, VF_PHONE_AO); i += 2u; continue;
                }
                if (n1 == 'r') {                                   /* car, march */
                    vf_g2p_emit(&sink, VF_PHONE_A); vf_g2p_emit(&sink, VF_PHONE_R);
                    i += 2u; continue;
                }
                if (n1 == 'l' && i + 2u < count) {                 /* call, walk, all */
                    vf_g2p_emit(&sink, VF_PHONE_AO); vf_g2p_emit(&sink, VF_PHONE_L);
                    i += 2u; continue;
                }
                if (n1 == 'l' && i + 2u == count) {                /* -al finale */
                    vf_g2p_emit(&sink, VF_PHONE_AO); vf_g2p_emit(&sink, VF_PHONE_L);
                    i += 2u; continue;
                }
                if (magic_e && i + 2u == last) {                   /* name, make */
                    vf_g2p_emit(&sink, VF_PHONE_E); vf_g2p_emit(&sink, VF_PHONE_J);
                    i += 1u; continue;
                }
                if (i == last) { vf_g2p_emit(&sink, VF_PHONE_AH); i += 1u; continue; }
                if (reduce_last && syllable_index[i] == syllable_total - 1u) {
                    vf_g2p_emit(&sink, VF_PHONE_AH); i += 1u; continue;
                }
                if (open_syllable(s, count, i)) {                  /* la-ter, pa-per */
                    vf_g2p_emit(&sink, VF_PHONE_E); vf_g2p_emit(&sink, VF_PHONE_J);
                    i += 1u; continue;
                }
                vf_g2p_emit(&sink, VF_PHONE_AE); i += 1u; continue;

            case 'e':
                if (n1 == 'e') { vf_g2p_emit(&sink, VF_PHONE_I); i += 2u; continue; }
                if (n1 == 'a') {
                    if (n2 == 'r') {                               /* earth, learn */
                        vf_g2p_emit(&sink, VF_PHONE_ER); i += 3u; continue;
                    }
                    vf_g2p_emit(&sink, VF_PHONE_I); i += 2u; continue;   /* sea, teach */
                }
                if (n1 == 'i') {                                   /* eight, vein */
                    vf_g2p_emit(&sink, VF_PHONE_E); vf_g2p_emit(&sink, VF_PHONE_J);
                    i += 2u; continue;
                }
                if (n1 == 'w') {                                   /* new, few */
                    vf_g2p_emit(&sink, VF_PHONE_J); vf_g2p_emit(&sink, VF_PHONE_U);
                    i += 2u; continue;
                }
                if (n1 == 'r') { vf_g2p_emit(&sink, VF_PHONE_ER); i += 2u; continue; }
                /* e finale muta: la salta, a meno che sia l'unica vocale (be, he) */
                if (i == last && count > 2u) { i += 1u; continue; }
                if (i == last) { vf_g2p_emit(&sink, VF_PHONE_I); i += 1u; continue; }
                if (reduce_last && syllable_index[i] == syllable_total - 1u) {
                    vf_g2p_emit(&sink, VF_PHONE_AH); i += 1u; continue;
                }
                vf_g2p_emit(&sink, VF_PHONE_E); i += 1u; continue;

            case 'i':
                if (n1 == 'e' && i + 2u == count) {                /* die, lie */
                    vf_g2p_emit(&sink, VF_PHONE_A); vf_g2p_emit(&sink, VF_PHONE_J);
                    i += 2u; continue;
                }
                if (n1 == 'e') { vf_g2p_emit(&sink, VF_PHONE_I); i += 2u; continue; }
                if (n1 == 'r') { vf_g2p_emit(&sink, VF_PHONE_ER); i += 2u; continue; }
                if (n1 == 'g' && n2 == 'h') {                      /* night, light */
                    vf_g2p_emit(&sink, VF_PHONE_A); vf_g2p_emit(&sink, VF_PHONE_J);
                    i += 3u; continue;
                }
                if (magic_e && i + 2u == last) {                   /* time, shine */
                    vf_g2p_emit(&sink, VF_PHONE_A); vf_g2p_emit(&sink, VF_PHONE_J);
                    i += 1u; continue;
                }
                vf_g2p_emit(&sink, VF_PHONE_I); i += 1u; continue;

            case 'o':
                if (n1 == 'o') { vf_g2p_emit(&sink, VF_PHONE_U); i += 2u; continue; }
                if (n1 == 'a') {                                   /* boat, road */
                    vf_g2p_emit(&sink, VF_PHONE_O); vf_g2p_emit(&sink, VF_PHONE_W);
                    i += 2u; continue;
                }
                if (n1 == 'u' || n1 == 'w') {                      /* house, how */
                    vf_g2p_emit(&sink, VF_PHONE_A); vf_g2p_emit(&sink, VF_PHONE_W);
                    i += 2u; continue;
                }
                if (n1 == 'i' || n1 == 'y') {                      /* boy, voice */
                    vf_g2p_emit(&sink, VF_PHONE_AO); vf_g2p_emit(&sink, VF_PHONE_J);
                    i += 2u; continue;
                }
                if (n1 == 'r') {                                   /* Lord, born */
                    vf_g2p_emit(&sink, VF_PHONE_AO); vf_g2p_emit(&sink, VF_PHONE_R);
                    i += 2u; continue;
                }
                if (magic_e && i + 2u == last) {                   /* home, note */
                    vf_g2p_emit(&sink, VF_PHONE_O); vf_g2p_emit(&sink, VF_PHONE_W);
                    i += 1u; continue;
                }
                if (i == last) {                                   /* no, so */
                    vf_g2p_emit(&sink, VF_PHONE_O); vf_g2p_emit(&sink, VF_PHONE_W);
                    i += 1u; continue;
                }
                if (reduce_last && syllable_index[i] == syllable_total - 1u) {
                    vf_g2p_emit(&sink, VF_PHONE_AH); i += 1u; continue;
                }
                if (open_syllable(s, count, i)) {                  /* bro-ken, o-pen */
                    vf_g2p_emit(&sink, VF_PHONE_O); vf_g2p_emit(&sink, VF_PHONE_W);
                    i += 1u; continue;
                }
                vf_g2p_emit(&sink, VF_PHONE_A); i += 1u; continue;

            case 'u':
                if (n1 == 'r') { vf_g2p_emit(&sink, VF_PHONE_ER); i += 2u; continue; }
                if (n1 == 'i' || n1 == 'e') { vf_g2p_emit(&sink, VF_PHONE_U); i += 2u; continue; }
                if (magic_e && i + 2u == last) {                   /* use, tune */
                    vf_g2p_emit(&sink, VF_PHONE_U); i += 1u; continue;
                }
                vf_g2p_emit(&sink, VF_PHONE_AH); i += 1u; continue;

            case 'y':
                if (i == 0u) { vf_g2p_emit(&sink, VF_PHONE_J); i += 1u; continue; }
                if (i == last) {
                    /* monosillabo: my, by, sky -> a+j ; polisillabo: happy -> i */
                    int vowels_before = 0;
                    for (size_t k = 0; k < i; ++k) if (en_is_vowel_letter(s[k])) ++vowels_before;
                    if (vowels_before == 0) {
                        vf_g2p_emit(&sink, VF_PHONE_A); vf_g2p_emit(&sink, VF_PHONE_J);
                    } else {
                        vf_g2p_emit(&sink, VF_PHONE_I);
                    }
                    i += 1u; continue;
                }
                vf_g2p_emit(&sink, VF_PHONE_I); i += 1u; continue;

            default: i += 1u; continue;
        }
    }

    return sink.count;
}
