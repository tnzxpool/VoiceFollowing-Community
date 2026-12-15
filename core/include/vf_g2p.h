/*
 * SPDX-FileCopyrightText: 2026 Voice Following Project contributors
 * SPDX-License-Identifier: GPL-3.0-only
 *
 * Inventario fonetico e conversione grafema-fonema.
 * Scritto da regole ortografiche delle lingue: nessun codice, dizionario o
 * tabella di terzi (blueprint §6.2, clean-room).
 *
 * Due lingue, un solo inventario. Le unità italiane e inglesi convivono nella
 * stessa enumerazione perché il backend acustico espone UN vettore di punteggi
 * (vf_acoustic.h) e il decoder confronta unità, non lingue: tenere due
 * inventari separati vorrebbe dire due backend e due decoder.
 */
#ifndef VF_G2P_H
#define VF_G2P_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/*
 * Lingua dell'ortografia da interpretare. Non è una proprietà del testo ma
 * della REGOLA con cui si legge: lo stesso "come" vale /'ko.me/ in italiano e
 * /kʌm/ in inglese, e nessuna euristica può indovinarlo dalla stringa.
 */
typedef enum vf_lang {
    VF_LANG_IT = 0,
    VF_LANG_EN
} vf_lang;

/*
 * Inventario compatto: 39 unità, 30 italiane più 9 che servono solo all'inglese.
 * Le distinzioni che l'ortografia non segna (in italiano z sorda/sonora, s
 * intervocalica, e/o aperte e chiuse; in inglese le coppie tesa/lassa come
 * beat/bit e fool/full) sono collassate di proposito: sono coppie acusticamente
 * vicine, e distinguerle senza dizionario produrrebbe errori sistematici invece
 * di informazione.
 *
 * Le unità inglesi stanno IN CODA a quelle italiane: i valori già esistenti non
 * si spostano, così un backend o un corpus tarati sull'italiano restano validi.
 *
 * I dittonghi inglesi NON sono unità a sé: si scrivono come vocale più
 * semivocale, riusando j e w che l'italiano ha già (day = e+j, go = o+w). È lo
 * stesso meccanismo di "piano" -> p j a n o, e risparmia cinque unità che il
 * modello acustico dovrebbe altrimenti imparare a distinguere.
 */
typedef enum vf_phone {
    VF_PHONE_SIL = 0,   /* silenzio                    */
    VF_PHONE_SP,        /* pausa breve fra parole      */
    VF_PHONE_A, VF_PHONE_E, VF_PHONE_I, VF_PHONE_O, VF_PHONE_U,
    VF_PHONE_J,         /* i semivocale: piano         */
    VF_PHONE_W,         /* u semivocale: uomo, quando  */
    VF_PHONE_P, VF_PHONE_B, VF_PHONE_T, VF_PHONE_D, VF_PHONE_K, VF_PHONE_G,
    VF_PHONE_F, VF_PHONE_V, VF_PHONE_S, VF_PHONE_Z,
    VF_PHONE_SH,        /* scena, sciare               */
    VF_PHONE_TS,        /* zio                         */
    VF_PHONE_DZ,        /* zona                        */
    VF_PHONE_CH,        /* cena, ciao                  */
    VF_PHONE_JJ,        /* gelo, giorno                */
    VF_PHONE_M, VF_PHONE_N,
    VF_PHONE_NY,        /* gnomo                       */
    VF_PHONE_L,
    VF_PHONE_LY,        /* figlio                      */
    VF_PHONE_R,

    /* ── solo inglese: suoni che l'italiano non ha ── */
    VF_PHONE_TH,        /* thin, both        /θ/       */
    VF_PHONE_DH,        /* this, mother      /ð/       */
    VF_PHONE_ZH,        /* measure, vision   /ʒ/       */
    VF_PHONE_NG,        /* sing, marching    /ŋ/       */
    VF_PHONE_HH,        /* house  — aspirata, mentre in italiano la h è muta */
    VF_PHONE_AE,        /* cat, saints       /æ/       */
    VF_PHONE_AH,        /* but, e la vocale indistinta delle sillabe atone /ʌ ə/ */
    VF_PHONE_AO,        /* thought, call, Lord /ɔ/     */
    VF_PHONE_ER,        /* bird, number      /ɜr ər/   */

    VF_PHONE_COUNT
} vf_phone;

typedef struct vf_phone_unit {
    uint8_t phone;      /* vf_phone                                        */
    uint8_t geminate;   /* 1 se doppia: stessa unità, durata minima maggiore */
} vf_phone_unit;

const char *vf_phone_name(uint8_t phone);
int vf_phone_is_vowel(uint8_t phone);
int vf_phone_is_silence(uint8_t phone);

/*
 * Trascrive una parola (UTF-8, accentate italiane comprese) nella sequenza di
 * unità attese, secondo le regole della lingua richiesta. Restituisce quante
 * unità ha scritto; 0 se la parola non contiene lettere utilizzabili, se gli
 * argomenti non sono validi o se la lingua è sconosciuta. Non alloca.
 *
 * ⚠ Accuratezza molto diversa fra le due lingue, e va saputo prima di misurare:
 * l'ortografia italiana è quasi regolare e le regole la coprono quasi tutta;
 * quella inglese non lo è, e nessun insieme di regole senza dizionario la
 * trascrive per intero. Le parole più frequenti dell'inglese sono anche le più
 * irregolari (one, two, of, said, come, love), e per quelle serve un elenco di
 * eccezioni: vf_g2p_en ne tiene uno piccolo e dichiarato.
 */
size_t vf_g2p_word_lang(vf_lang lang, const char *word, size_t length,
                        vf_phone_unit *out, size_t capacity);

/* Come sopra con VF_LANG_IT: la forma storica, mantenuta per i chiamanti. */
size_t vf_g2p_word(const char *word, size_t length, vf_phone_unit *out, size_t capacity);

#ifdef __cplusplus
}
#endif

#endif
