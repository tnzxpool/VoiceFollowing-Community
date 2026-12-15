/*
 * SPDX-FileCopyrightText: 2026 Voice Following Project contributors
 * SPDX-License-Identifier: GPL-3.0-only
 *
 * Banco di misura del G2P inglese (strumento di sviluppo, classe C — non fa
 * parte del binario distribuito, blueprint §2.3 e ADR-002).
 *
 * Confronta la trascrizione prodotta da vf_g2p_word_lang(VF_LANG_EN, …) con le
 * pronunce del CMU Pronouncing Dictionary e riporta:
 *   - quante parole escono esattamente giuste;
 *   - il tasso d'errore per fonema, che è la misura che conta per
 *     l'allineamento: una parola con un fonema sbagliato su otto non è persa;
 *   - le sostituzioni sbagliate più frequenti, che dicono QUALI regole
 *     correggere invece di lasciare indovinare.
 *
 * Il dizionario NON è versionato nel repository e NON entra nel prodotto: sta
 * sotto data/, ignorato da git, come l'audio del corpus. La sua licenza
 * (BSD a due clausole, Carnegie Mellon University) è in data/CMUDICT-LICENSE.txt
 * e va citata se un giorno un derivato entrerà nel binario venduto.
 *
 * Uso:  vf_g2p_bench [--dict percorso/cmudict.dict] [--errors 25] [--examples 3]
 */
#include "vf_g2p.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define BENCH_MAX_PHONES 64
#define BENCH_MAX_WORD   128
#define BENCH_MAX_ALT     8

/* ── ARPAbet -> il nostro inventario ─────────────────────────────────────────
 * I dittonghi ARPAbet valgono due nostre unità (vocale + semivocale), come da
 * ADR-005. Le coppie che collassiamo di proposito (IY/IH, UW/UH) finiscono
 * sulla stessa unità: è una scelta dichiarata, non un errore da contare.
 */
typedef struct arpa_map {
    const char *symbol;
    uint8_t first;
    uint8_t second;      /* VF_PHONE_COUNT = nessuna seconda unità */
} arpa_map;

#define NO_SECOND ((uint8_t)VF_PHONE_COUNT)

static const arpa_map ARPA[] = {
    { "AA", VF_PHONE_A,  NO_SECOND },   { "AE", VF_PHONE_AE, NO_SECOND },
    { "AH", VF_PHONE_AH, NO_SECOND },   { "AO", VF_PHONE_AO, NO_SECOND },
    { "AW", VF_PHONE_A,  VF_PHONE_W },  { "AY", VF_PHONE_A,  VF_PHONE_J },
    { "B",  VF_PHONE_B,  NO_SECOND },   { "CH", VF_PHONE_CH, NO_SECOND },
    { "D",  VF_PHONE_D,  NO_SECOND },   { "DH", VF_PHONE_DH, NO_SECOND },
    { "EH", VF_PHONE_E,  NO_SECOND },   { "ER", VF_PHONE_ER, NO_SECOND },
    { "EY", VF_PHONE_E,  VF_PHONE_J },  { "F",  VF_PHONE_F,  NO_SECOND },
    { "G",  VF_PHONE_G,  NO_SECOND },   { "HH", VF_PHONE_HH, NO_SECOND },
    { "IH", VF_PHONE_I,  NO_SECOND },   { "IY", VF_PHONE_I,  NO_SECOND },
    { "JH", VF_PHONE_JJ, NO_SECOND },   { "K",  VF_PHONE_K,  NO_SECOND },
    { "L",  VF_PHONE_L,  NO_SECOND },   { "M",  VF_PHONE_M,  NO_SECOND },
    { "N",  VF_PHONE_N,  NO_SECOND },   { "NG", VF_PHONE_NG, NO_SECOND },
    { "OW", VF_PHONE_O,  VF_PHONE_W },  { "OY", VF_PHONE_AO, VF_PHONE_J },
    { "P",  VF_PHONE_P,  NO_SECOND },   { "R",  VF_PHONE_R,  NO_SECOND },
    { "S",  VF_PHONE_S,  NO_SECOND },   { "SH", VF_PHONE_SH, NO_SECOND },
    { "T",  VF_PHONE_T,  NO_SECOND },   { "TH", VF_PHONE_TH, NO_SECOND },
    { "UH", VF_PHONE_U,  NO_SECOND },   { "UW", VF_PHONE_U,  NO_SECOND },
    { "V",  VF_PHONE_V,  NO_SECOND },   { "W",  VF_PHONE_W,  NO_SECOND },
    { "Y",  VF_PHONE_J,  NO_SECOND },   { "Z",  VF_PHONE_Z,  NO_SECOND },
    { "ZH", VF_PHONE_ZH, NO_SECOND }
};

#define ARPA_COUNT (sizeof(ARPA) / sizeof(ARPA[0]))

static const arpa_map *arpa_lookup(const char *symbol) {
    for (size_t i = 0; i < ARPA_COUNT; ++i) {
        if (strcmp(ARPA[i].symbol, symbol) == 0) return &ARPA[i];
    }
    return NULL;
}

/* ── Distanza di edit fra due sequenze di unità, con conteggio per tipo ───── */

typedef struct edit_result {
    int distance;
    int substitutions;
    int insertions;
    int deletions;
} edit_result;

static int min3(int a, int b, int c) {
    int m = a < b ? a : b;
    return m < c ? m : c;
}

/*
 * Levenshtein con backtrack: la distanza da sola direbbe QUANTO sbagliamo, il
 * backtrack dice SU COSA — ed è quello che serve per correggere le regole.
 * sub_counts[ref][ours] cresce a ogni sostituzione osservata.
 */
static edit_result edit_distance(const uint8_t *ref, int n, const uint8_t *ours, int m,
                                 unsigned long (*sub_counts)[VF_PHONE_COUNT]) {
    static int d[BENCH_MAX_PHONES + 1][BENCH_MAX_PHONES + 1];
    for (int i = 0; i <= n; ++i) d[i][0] = i;
    for (int j = 0; j <= m; ++j) d[0][j] = j;

    for (int i = 1; i <= n; ++i) {
        for (int j = 1; j <= m; ++j) {
            int cost = (ref[i - 1] == ours[j - 1]) ? 0 : 1;
            d[i][j] = min3(d[i - 1][j] + 1, d[i][j - 1] + 1, d[i - 1][j - 1] + cost);
        }
    }

    edit_result r = { d[n][m], 0, 0, 0 };

    int i = n, j = m;
    while (i > 0 || j > 0) {
        if (i > 0 && j > 0) {
            int cost = (ref[i - 1] == ours[j - 1]) ? 0 : 1;
            if (d[i][j] == d[i - 1][j - 1] + cost) {
                if (cost != 0) {
                    r.substitutions += 1;
                    if (sub_counts != NULL) sub_counts[ref[i - 1]][ours[j - 1]] += 1u;
                }
                i -= 1; j -= 1; continue;
            }
        }
        if (i > 0 && d[i][j] == d[i - 1][j] + 1) { r.deletions += 1; i -= 1; continue; }
        r.insertions += 1; j -= 1;
    }
    return r;
}

/* ── Lettura di una riga del dizionario ──────────────────────────────────── */

/*
 * Formato: "parola FONEMA1 FONEMA2 …", con l'accento come cifra in coda al
 * simbolo (AH0, AA1) e le pronunce alternative marcate "parola(2)".
 * Scartiamo le voci con caratteri non alfabetici: apostrofi e punti fanno
 * parole che il nostro normalizzatore riduce diversamente, e misurarle
 * direbbe più sulla punteggiatura che sulle regole.
 */
static int parse_line(char *line, char *word_out, size_t word_cap,
                      uint8_t *phones_out, int *phone_count, int *variant) {
    char *space = strchr(line, ' ');
    if (space == NULL) return 0;
    *space = '\0';

    char *word = line;
    *variant = 0;
    char *paren = strchr(word, '(');
    if (paren != NULL) { *variant = atoi(paren + 1); *paren = '\0'; }

    size_t len = strlen(word);
    if (len == 0u || len + 1u > word_cap) return 0;
    for (size_t i = 0; i < len; ++i) {
        char c = word[i];
        if (!((c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z'))) return 0;
    }
    memcpy(word_out, word, len + 1u);

    int count = 0;
    char *cursor = space + 1;
    while (*cursor != '\0' && count < BENCH_MAX_PHONES - 1) {
        while (*cursor == ' ' || *cursor == '\r' || *cursor == '\n') ++cursor;
        if (*cursor == '\0' || *cursor == '#') break;

        char symbol[8];
        size_t s = 0;
        while (*cursor != '\0' && *cursor != ' ' && *cursor != '\r' && *cursor != '\n' &&
               s + 1u < sizeof(symbol)) {
            if (*cursor >= '0' && *cursor <= '9') { ++cursor; continue; }  /* accento */
            symbol[s++] = *cursor++;
        }
        while (*cursor != '\0' && *cursor != ' ' && *cursor != '\r' && *cursor != '\n') ++cursor;
        symbol[s] = '\0';
        if (s == 0u) continue;

        const arpa_map *m = arpa_lookup(symbol);
        if (m == NULL) return 0;                      /* simbolo ignoto: scarta la voce */
        phones_out[count++] = m->first;
        if (m->second != NO_SECOND && count < BENCH_MAX_PHONES) phones_out[count++] = m->second;
    }
    if (count == 0) return 0;
    *phone_count = count;
    return 1;
}

/* ── Programma ───────────────────────────────────────────────────────────── */

static unsigned long sub_counts[VF_PHONE_COUNT][VF_PHONE_COUNT];

typedef struct example { char word[BENCH_MAX_WORD]; } example;
static example examples[VF_PHONE_COUNT][VF_PHONE_COUNT];

static void print_sequence(const uint8_t *p, int n) {
    for (int i = 0; i < n; ++i) printf("%s%s", i ? " " : "", vf_phone_name(p[i]));
}

/*
 * Vocabolario di interesse: CMUdict è pieno di nomi propri e cognomi stranieri
 * (Aarhus, Abdnor, Abendroth), che non compaiono mai nel testo di una canzone e
 * che tirano giù la misura raccontando poco. Con --words si misura solo sulle
 * parole di un testo dato, che è il numero davvero rilevante per il prodotto.
 */
static char (*wanted)[BENCH_MAX_WORD];
static size_t wanted_count;

static int is_wanted(const char *word) {
    if (wanted_count == 0u) return 1;
    for (size_t i = 0; i < wanted_count; ++i) {
        if (strcmp(wanted[i], word) == 0) return 1;
    }
    return 0;
}

static size_t load_wanted(const char *path) {
    FILE *f = fopen(path, "rb");
    if (f == NULL) { fprintf(stderr, "Non trovo il testo: %s\n", path); return 0; }

    size_t capacity = 4096;
    wanted = malloc(capacity * BENCH_MAX_WORD);
    if (wanted == NULL) { fclose(f); return 0; }

    size_t n = 0;
    char token[BENCH_MAX_WORD];
    size_t t = 0;
    int c;
    int at_line_start = 1;
    while ((c = fgetc(f)) != EOF) {
        /* Righe di commento: portano la provenienza accanto al dato e non
           devono finire nel vocabolario misurato. */
        if (at_line_start && c == '#') {
            while ((c = fgetc(f)) != EOF && c != '\n') { }
            if (c == EOF) break;
            continue;
        }
        at_line_start = (c == '\n');
        if ((c >= 'A' && c <= 'Z')) c = c - 'A' + 'a';
        if (c >= 'a' && c <= 'z') {
            if (t + 1u < BENCH_MAX_WORD) token[t++] = (char)c;
            continue;
        }
        if (t > 0u) {
            token[t] = '\0';
            int seen = 0;
            for (size_t i = 0; i < n; ++i) if (strcmp(wanted[i], token) == 0) { seen = 1; break; }
            if (!seen && n < capacity) { memcpy(wanted[n], token, t + 1u); n += 1u; }
            t = 0;
        }
    }
    if (t > 0u && n < capacity) { token[t] = '\0'; memcpy(wanted[n], token, t + 1u); n += 1u; }
    fclose(f);
    return n;
}

int main(int argc, char **argv) {
    const char *dict_path = "tools/vf_g2p_bench/data/cmudict.dict";
    const char *words_path = NULL;
    int top_errors = 25;

    for (int i = 1; i < argc; ++i) {
        if (strcmp(argv[i], "--dict") == 0 && i + 1 < argc) dict_path = argv[++i];
        else if (strcmp(argv[i], "--words") == 0 && i + 1 < argc) words_path = argv[++i];
        else if (strcmp(argv[i], "--errors") == 0 && i + 1 < argc) top_errors = atoi(argv[++i]);
        else {
            printf("Uso: vf_g2p_bench [--dict cmudict.dict] [--words testo.txt] [--errors 25]\n");
            return 2;
        }
    }

    if (words_path != NULL) {
        wanted_count = load_wanted(words_path);
        if (wanted_count == 0u) return 2;
        printf("vocabolario di interesse: %lu parole distinte da %s\n",
               (unsigned long)wanted_count, words_path);
    }

    FILE *file = fopen(dict_path, "rb");
    if (file == NULL) {
        fprintf(stderr, "Non trovo il dizionario: %s\n", dict_path);
        fprintf(stderr, "Scaricalo con lo script in tools/vf_g2p_bench/, non è versionato.\n");
        return 3;
    }

    unsigned long words = 0, exact = 0, skipped = 0;
    unsigned long ref_phones = 0, errors = 0, subs = 0, ins = 0, dels = 0;

    /* Le pronunce alternative della stessa parola: se una combacia, è giusta. */
    char current[BENCH_MAX_WORD] = "";
    uint8_t alts[BENCH_MAX_ALT][BENCH_MAX_PHONES];
    int alt_len[BENCH_MAX_ALT];
    int alt_count = 0;

    char line[512];
    int done = 0;
    while (!done) {
        char word[BENCH_MAX_WORD];
        uint8_t phones[BENCH_MAX_PHONES];
        int phone_count = 0, variant = 0;
        int have = 0;

        if (fgets(line, sizeof(line), file) != NULL) {
            have = parse_line(line, word, sizeof(word), phones, &phone_count, &variant);
            if (!have) { skipped += 1; continue; }
        } else {
            done = 1;
        }

        int same_word = have && current[0] != '\0' && strcmp(word, current) == 0;
        if (same_word && alt_count < BENCH_MAX_ALT) {
            memcpy(alts[alt_count], phones, (size_t)phone_count);
            alt_len[alt_count] = phone_count;
            alt_count += 1;
            continue;
        }

        /* Cambio parola (o fine file): valuta quella accumulata. */
        if (alt_count > 0 && is_wanted(current)) {
            vf_phone_unit units[BENCH_MAX_PHONES];
            size_t n = vf_g2p_word_lang(VF_LANG_EN, current, strlen(current),
                                        units, BENCH_MAX_PHONES);
            uint8_t ours[BENCH_MAX_PHONES];
            int ours_len = 0;
            for (size_t k = 0; k < n && ours_len < BENCH_MAX_PHONES; ++k) {
                ours[ours_len++] = units[k].phone;
            }

            int best = -1, best_distance = 0;
            for (int a = 0; a < alt_count; ++a) {
                edit_result r = edit_distance(alts[a], alt_len[a], ours, ours_len, NULL);
                if (best < 0 || r.distance < best_distance) { best = a; best_distance = r.distance; }
            }

            edit_result r = edit_distance(alts[best], alt_len[best], ours, ours_len, sub_counts);
            words += 1;
            ref_phones += (unsigned long)alt_len[best];
            errors += (unsigned long)r.distance;
            subs += (unsigned long)r.substitutions;
            ins  += (unsigned long)r.insertions;
            dels += (unsigned long)r.deletions;
            if (r.distance == 0) exact += 1;

            /* Un esempio per ogni tipo di sostituzione, per capire il perché. */
            for (int i2 = 0; i2 < alt_len[best]; ++i2) {
                for (int j2 = 0; j2 < ours_len; ++j2) {
                    uint8_t a = alts[best][i2], b = ours[j2];
                    if (a != b && examples[a][b].word[0] == '\0' && sub_counts[a][b] > 0u) {
                        size_t wl = strlen(current);
                        if (wl + 1u < BENCH_MAX_WORD) memcpy(examples[a][b].word, current, wl + 1u);
                    }
                }
            }
        }

        if (!have) break;
        memcpy(current, word, strlen(word) + 1u);
        memcpy(alts[0], phones, (size_t)phone_count);
        alt_len[0] = phone_count;
        alt_count = 1;
    }
    fclose(file);

    if (words == 0u) {
        fprintf(stderr, "Nessuna voce utilizzabile nel dizionario.\n");
        return 4;
    }

    const double word_accuracy = 100.0 * (double)exact / (double)words;
    const double per = 100.0 * (double)errors / (double)ref_phones;

    printf("\n── G2P inglese contro CMUdict ──────────────────────────────────\n");
    printf("dizionario:            %s\n", dict_path);
    printf("parole confrontate:    %lu   (scartate %lu: non alfabetiche o con simboli ignoti)\n",
           words, skipped);
    printf("parole esatte:         %lu  (%.1f%%)\n", exact, word_accuracy);
    printf("fonemi di riferimento: %lu\n", ref_phones);
    printf("tasso d'errore/fonema: %.1f%%   (sostituzioni %lu, inserzioni %lu, omissioni %lu)\n",
           per, subs, ins, dels);
    printf("\nÈ la misura che conta per l'allineamento: un fonema sbagliato su otto\n"
           "non fa perdere la posizione, una parola intera sbagliata sì.\n");

    printf("\n── Le sostituzioni sbagliate più frequenti ─────────────────────\n");
    printf("%-10s %-10s %10s   %s\n", "atteso", "nostro", "quante", "esempio");
    for (int rank = 0; rank < top_errors; ++rank) {
        unsigned long best_n = 0;
        int bi = -1, bj = -1;
        for (int i = 0; i < VF_PHONE_COUNT; ++i) {
            for (int j = 0; j < VF_PHONE_COUNT; ++j) {
                if (sub_counts[i][j] > best_n) { best_n = sub_counts[i][j]; bi = i; bj = j; }
            }
        }
        if (bi < 0) break;
        printf("%-10s %-10s %10lu   %s\n", vf_phone_name((uint8_t)bi), vf_phone_name((uint8_t)bj),
               best_n, examples[bi][bj].word);
        sub_counts[bi][bj] = 0u;
    }

    printf("\nNota: le coppie che collassiamo di proposito (iy/ih, uw/uh) non\n"
           "compaiono come errore — sono la stessa unità per disegno (ADR-005).\n");
    (void)print_sequence;
    return 0;
}
