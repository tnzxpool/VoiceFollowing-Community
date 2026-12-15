/*
 * SPDX-FileCopyrightText: 2026 Voice Following Project contributors
 * SPDX-License-Identifier: GPL-3.0-only
 */
#include "vf_core.h"

#include <ctype.h>
#include <math.h>
#include <stdio.h>
#include <string.h>

static int is_space_byte(unsigned char c) {
    return c == ' ' || c == '\t' || c == '\r' || c == '\n';
}

static size_t json_escape(const char *src, size_t length, char *dst, size_t capacity) {
    size_t written = 0;
    for (size_t i = 0; i < length; ++i) {
        unsigned char c = (unsigned char)src[i];
        const char *escape = NULL;
        if (c == '"') escape = "\\\"";
        else if (c == '\\') escape = "\\\\";
        else if (c == '\n') escape = "\\n";
        else if (c == '\r') escape = "\\r";
        else if (c == '\t') escape = "\\t";
        if (escape != NULL) {
            size_t n = strlen(escape);
            if (written + n >= capacity) break;
            memcpy(dst + written, escape, n);
            written += n;
        } else if (c >= 0x20) {
            if (written + 1 >= capacity) break;
            dst[written++] = (char)c;
        }
    }
    if (capacity > 0) dst[written < capacity ? written : capacity - 1] = '\0';
    return written;
}

void vf_engine_init(vf_engine *engine) {
    if (engine == NULL) return;
    memset(engine, 0, sizeof(*engine));
    engine->status = VF_STATUS_EMPTY;
}

static void trim_line(const char *text, uint32_t *offset, uint16_t *length) {
    while (*length > 0 && (text[*offset] == ' ' || text[*offset] == '\t' || text[*offset] == '\r')) {
        ++(*offset);
        --(*length);
    }
    while (*length > 0) {
        unsigned char c = (unsigned char)text[*offset + *length - 1];
        if (c != ' ' && c != '\t' && c != '\r') break;
        --(*length);
    }
}

static size_t skip_chord_prefixes(const char *text, size_t position, size_t end) {
    while (position < end && text[position] == '[') {
        size_t close = position + 1u;
        while (close < end && text[close] != ']' && !is_space_byte((unsigned char)text[close])) {
            ++close;
        }
        if (close >= end || text[close] != ']' || close == position + 1u) break;
        position = close + 1u;
    }
    return position;
}

int vf_engine_load_text(vf_engine *engine, const char *text, size_t length) {
    if (engine == NULL || text == NULL || length == 0 || length >= VF_MAX_TEXT_BYTES) return -1;
    vf_engine candidate;
    vf_engine_init(&candidate);
    memcpy(candidate.text, text, length);
    candidate.text[length] = '\0';

    size_t cursor = 0;
    while (cursor < length) {
        size_t end = cursor;
        while (end < length && candidate.text[end] != '\n') ++end;
        uint32_t line_offset = (uint32_t)cursor;
        size_t raw_length = end - cursor;
        if (raw_length > UINT16_MAX) return -2;
        uint16_t line_length = (uint16_t)raw_length;
        trim_line(candidate.text, &line_offset, &line_length);
        if (line_length > 0) {
            if (line_length > VF_MAX_LINE_BYTES || candidate.line_count >= VF_MAX_LINES) return -2;
            vf_line_ref *line = &candidate.lines[candidate.line_count];
            line->offset = line_offset;
            line->length = line_length;
            line->first_word = candidate.word_count;
            size_t pos = line_offset;
            size_t line_end = (size_t)line_offset + line_length;
            uint16_t word_in_line = 0;
            while (pos < line_end) {
                while (pos < line_end && is_space_byte((unsigned char)candidate.text[pos])) ++pos;
                if (pos >= line_end) break;
                pos = skip_chord_prefixes(candidate.text, pos, line_end);
                if (pos >= line_end || is_space_byte((unsigned char)candidate.text[pos])) continue;
                size_t start = pos;
                while (pos < line_end && !is_space_byte((unsigned char)candidate.text[pos])) ++pos;
                size_t word_length = pos - start;
                if (word_length > UINT16_MAX || candidate.word_count >= VF_MAX_WORDS) return -3;
                vf_word_ref *word = &candidate.words[candidate.word_count++];
                word->offset = (uint32_t)start;
                word->length = (uint16_t)word_length;
                word->line = candidate.line_count;
                word->word_in_line = word_in_line++;
            }
            line->word_count = (uint16_t)(candidate.word_count - line->first_word);
            if (line->word_count > 0) ++candidate.line_count;
        }
        cursor = end < length ? end + 1 : end;
    }
    if (candidate.line_count == 0 || candidate.word_count == 0) return -4;
    candidate.status = VF_STATUS_HOLD;
    candidate.confidence = 0.0f;
    candidate.revision = 1;
    *engine = candidate;
    return 0;
}

static void set_word(vf_engine *engine, uint16_t word, vf_status status) {
    if (engine->word_count == 0) return;
    if (word >= engine->word_count) word = (uint16_t)(engine->word_count - 1);
    engine->current_word = word;
    engine->status = status;
    ++engine->revision;
}

void vf_engine_begin_transcript_segment(vf_engine *engine) {
    if (engine == NULL) return;
    engine->transcript_hash = 0u;
    engine->transcript_length = 0u;
    engine->transcript_word = 0u;
    engine->transcript_valid = 0;
    memset(engine->heard_token_hash, 0, sizeof(engine->heard_token_hash));
    memset(engine->heard_token_word, 0, sizeof(engine->heard_token_word));
    engine->heard_hash = 0u;
    engine->heard_length = 0u;
    engine->heard_token_count = 0u;
    engine->heard_consumed_count = 0u;
    engine->transcript_matches = 0u;
    engine->heard_count = 0u;
    engine->heard_final = 0u;
}

int vf_engine_command(vf_engine *engine, vf_command command) {
    if (engine == NULL || engine->word_count == 0) return -1;
    switch (command) {
        case VF_COMMAND_START: engine->status = VF_STATUS_TRACKING; break;
        case VF_COMMAND_HOLD: engine->status = VF_STATUS_HOLD; break;
        case VF_COMMAND_NEXT_WORD:
            if (engine->current_word + 1 < engine->word_count) ++engine->current_word;
            engine->status = VF_STATUS_MANUAL;
            break;
        case VF_COMMAND_PREVIOUS_WORD:
            if (engine->current_word > 0) --engine->current_word;
            engine->status = VF_STATUS_MANUAL;
            break;
        case VF_COMMAND_NEXT_LINE: {
            uint16_t line = engine->words[engine->current_word].line;
            if (line + 1 < engine->line_count) set_word(engine, engine->lines[line + 1].first_word, VF_STATUS_MANUAL);
            break;
        }
        case VF_COMMAND_PREVIOUS_LINE: {
            uint16_t line = engine->words[engine->current_word].line;
            if (line > 0) set_word(engine, engine->lines[line - 1].first_word, VF_STATUS_MANUAL);
            break;
        }
        case VF_COMMAND_RESET: set_word(engine, 0, VF_STATUS_HOLD); engine->confidence = 0.0f; break;
        case VF_COMMAND_MARK_LOST: engine->status = VF_STATUS_LOST; engine->confidence = 0.0f; break;
        case VF_COMMAND_REACQUIRE: engine->status = VF_STATUS_TRACKING; engine->confidence = 0.72f; break;
        default: return -2;
    }
    engine->transcript_valid = 0;
    engine->heard_count = 0u;
    engine->heard_final = 0u;
    engine->heard_token_count = 0u;
    engine->heard_consumed_count = 0u;
    ++engine->revision;
    return 0;
}

int vf_engine_tick(vf_engine *engine, float confidence) {
    if (engine == NULL || engine->word_count == 0) return -1;
    if (!isfinite(confidence)) return -2;
    if (confidence < 0.0f) confidence = 0.0f;
    if (confidence > 1.0f) confidence = 1.0f;
    engine->confidence = confidence;
    ++engine->processed_ticks;
    if (engine->status != VF_STATUS_TRACKING) return 0;
    if (confidence < 0.35f) {
        engine->status = VF_STATUS_LOST;
        ++engine->revision;
        return 0;
    }
    if (confidence >= 0.58f && engine->current_word + 1 < engine->word_count) {
        ++engine->current_word;
        ++engine->revision;
    }
    return 0;
}

typedef struct vf_token_view {
    const char *text;
    size_t length;
} vf_token_view;

static int is_token_edge(unsigned char value) {
    return value < 0x80u && !isalnum(value);
}

static vf_token_view trimmed_token(const char *text, size_t length) {
    vf_token_view token = { text, length };
    while (token.length > 0u && is_token_edge((unsigned char)token.text[0])) {
        token.text += 1;
        token.length -= 1u;
    }
    while (token.length > 0u && is_token_edge((unsigned char)token.text[token.length - 1u])) {
        token.length -= 1u;
    }
    return token;
}

static int token_without_chords(vf_token_view token, char *out, size_t capacity,
                                vf_token_view *clean) {
    size_t written = 0u;
    for (size_t i = 0u; i < token.length;) {
        if (token.text[i] == '[') {
            size_t close = i + 1u;
            while (close < token.length && token.text[close] != ']' &&
                   !is_space_byte((unsigned char)token.text[close])) {
                close += 1u;
            }
            if (close < token.length && token.text[close] == ']' && close > i + 1u) {
                i = close + 1u;
                continue;
            }
        }
        if (written + 1u >= capacity) return 0;
        /* Typographic spelling only: no phonetic/fuzzy substitution. Keep the
         * displayed lyrics and their byte offsets untouched. */
        if (i + 2u < token.length && (unsigned char)token.text[i] == 0xE2u &&
            (unsigned char)token.text[i + 1u] == 0x80u &&
            ((unsigned char)token.text[i + 2u] == 0x98u || (unsigned char)token.text[i + 2u] == 0x99u)) {
            out[written++] = '\''; i += 3u; continue;
        }
        if (i + 1u < token.length && (unsigned char)token.text[i] == 0xCAu &&
            (unsigned char)token.text[i + 1u] == 0xBCu) {
            out[written++] = '\''; i += 2u; continue;
        }
        out[written++] = token.text[i++];
    }
    out[written] = '\0';
    *clean = trimmed_token(out, written);
    return clean->length > 0u;
}

static int token_equals(vf_token_view left, vf_token_view right) {
    char left_clean[VF_MAX_LINE_BYTES + 1u];
    char right_clean[VF_MAX_LINE_BYTES + 1u];
    vf_token_view normalized_left;
    vf_token_view normalized_right;
    if (!token_without_chords(left, left_clean, sizeof(left_clean), &normalized_left) ||
        !token_without_chords(right, right_clean, sizeof(right_clean), &normalized_right)) {
        return 0;
    }
    left = normalized_left;
    right = normalized_right;
    if (left.length == 0u || left.length != right.length) return 0;
    for (size_t i = 0; i < left.length; ++i) {
        unsigned char a = (unsigned char)left.text[i];
        unsigned char b = (unsigned char)right.text[i];
        if (a < 0x80u) a = (unsigned char)tolower(a);
        if (b < 0x80u) b = (unsigned char)tolower(b);
        /* Maiuscole accentate latine in UTF-8: C3 80..9E -> C3 A0..BE. */
        if (i > 0u && (unsigned char)left.text[i - 1u] == 0xC3u &&
            a >= 0x80u && a <= 0x9Eu && a != 0x97u) a = (unsigned char)(a + 0x20u);
        if (i > 0u && (unsigned char)right.text[i - 1u] == 0xC3u &&
            b >= 0x80u && b <= 0x9Eu && b != 0x97u) b = (unsigned char)(b + 0x20u);
        if (a != b) return 0;
    }
    return 1;
}

#define VF_FOLLOW_LOOKBACK 8u
#define VF_FOLLOW_FORWARD 24u
#define VF_FOLLOW_EXPECTED (VF_FOLLOW_LOOKBACK + VF_FOLLOW_FORWARD + 1u)

typedef struct vf_alignment_cell {
    int16_t score;
    uint8_t matches;
    uint8_t informative;
    uint8_t fresh_matches;
    uint8_t fresh_informative;
    uint8_t text_gaps;
    uint8_t heard_gaps;
    uint8_t direction; /* 1 diagonal match, 2 skipped lyric, 3 skipped ASR token */
} vf_alignment_cell;

static uint64_t bytes_hash(const char *text, size_t length) {
    uint64_t hash = UINT64_C(14695981039346656037);
    for (size_t i = 0u; i < length; ++i) {
        hash ^= (unsigned char)text[i];
        hash *= UINT64_C(1099511628211);
    }
    return hash;
}

static uint64_t token_hash(vf_token_view token) {
    char buffer[VF_MAX_LINE_BYTES + 1u];
    vf_token_view clean;
    if (!token_without_chords(token, buffer, sizeof(buffer), &clean)) return 0u;
    uint64_t hash = UINT64_C(14695981039346656037);
    for (size_t i = 0u; i < clean.length; ++i) {
        unsigned char c = (unsigned char)clean.text[i];
        if (c < 0x80u) c = (unsigned char)tolower(c);
        if (i > 0u && (unsigned char)clean.text[i - 1u] == 0xC3u &&
            c >= 0x80u && c <= 0x9Eu && c != 0x97u) c = (unsigned char)(c + 0x20u);
        hash ^= c;
        hash *= UINT64_C(1099511628211);
    }
    return hash;
}

static int informative_token(vf_token_view token) {
    static const char *const common[] = {
        "anche", "ancora", "come", "dove", "sono", "siamo", "siete", "loro",
        "questo", "questa", "quello", "quella", "questi", "queste", "quelli", "quelle",
        "sempre", "tutto", "tutta", "tutti", "tutte", "molto", "molta", "molti",
        "della", "delle", "dello", "dalla", "dallo", "dalle", "degli", "nella",
        "nelle", "nello", "negli", "sulla", "sulle", "sullo", "alla", "alle",
        "agli", "dentro", "fuori", "prima", "dopo", "quando", "perché",
        "that", "this", "these", "those", "with", "from", "your", "they", "them",
        "there", "their", "here", "have", "been", "were", "what", "when", "where",
        "will", "would", "could", "should", "about", "into", "onto", "than", "then",
        "just", "some", "very", "again", "which", "while", "being", "because"
    };
    char buffer[VF_MAX_LINE_BYTES + 1u];
    vf_token_view clean;
    if (!token_without_chords(token, buffer, sizeof(buffer), &clean)) return 0;
    size_t characters = 0u;
    for (size_t i = 0u; i < clean.length; ++i) {
        unsigned char c = (unsigned char)clean.text[i];
        if ((c & 0xC0u) != 0x80u && (c >= 0x80u || isalnum(c))) ++characters;
    }
    if (characters < 4u) return 0;
    for (size_t i = 0u; i < sizeof(common) / sizeof(common[0]); ++i) {
        vf_token_view word = { common[i], strlen(common[i]) };
        if (token_equals(clean, word)) return 0;
    }
    return 1;
}

static int alignment_better(vf_alignment_cell left, vf_alignment_cell right) {
    if (left.score != right.score) return left.score > right.score;
    if (left.matches != right.matches) return left.matches > right.matches;
    return (unsigned)left.text_gaps + left.heard_gaps <
           (unsigned)right.text_gaps + right.heard_gaps;
}

static int unique_exact_span(const uint64_t *hashes, size_t count,
                             size_t start, size_t length) {
    for (size_t i = 0u; i + length <= count; ++i) {
        if (i != start && memcmp(hashes + i, hashes + start, length * sizeof(hashes[0])) == 0)
            return 0;
    }
    return 1;
}

static void map_heard_history(const vf_engine *engine, const uint64_t *hashes,
                              size_t count, size_t total_count,
                              int continuation, int prefix_extension, int16_t *mapping) {
    uint8_t lcs[VF_TRANSCRIPT_HISTORY + 1u][VF_TRANSCRIPT_HISTORY + 1u] = {{0}};
    for (size_t i = 0u; i < count; ++i) mapping[i] = -1;
    if (!continuation) return;
    if (prefix_extension && engine->heard_token_count >= engine->heard_count &&
        total_count >= engine->heard_token_count) {
        /* An exact full-prefix extension has known token ordinals. LCS alone
         * cannot tell a shifted, periodic 32-token tail from consumed speech. */
        size_t old_offset = engine->heard_token_count - engine->heard_count;
        for (size_t j = 0u; j < count; ++j) {
            size_t ordinal = total_count - count + j;
            if (ordinal >= old_offset && ordinal < engine->heard_token_count &&
                engine->heard_token_hash[ordinal - old_offset] == hashes[j])
                mapping[j] = engine->heard_token_word[ordinal - old_offset];
            /* Extending a consumed word (we -> were) is not a new token. */
            if (ordinal < engine->heard_consumed_count && mapping[j] == -1) mapping[j] = -2;
        }
        return;
    }
    for (size_t i = engine->heard_count; i > 0u; --i) {
        for (size_t j = count; j > 0u; --j) {
            lcs[i - 1u][j - 1u] = engine->heard_token_hash[i - 1u] == hashes[j - 1u]
                ? (uint8_t)(1u + lcs[i][j])
                : (lcs[i][j - 1u] > lcs[i - 1u][j] ? lcs[i][j - 1u] : lcs[i - 1u][j]);
        }
    }
    /* Forward reconstruction maps repeated words to the earliest compatible
     * occurrence, leaving an appended repetition fresh instead of consuming it. */
    size_t i = 0u, j = 0u, consumed_prefix = 0u, retained_old_end = 0u;
    while (i < engine->heard_count && j < count) {
        if (engine->heard_token_hash[i] == hashes[j]) {
            mapping[j] = engine->heard_token_word[i];
            if (mapping[j] != -1) {
                consumed_prefix = j + 1u;
                retained_old_end = i + 1u;
            }
            ++i; ++j;
        } else if (lcs[i + 1u][j] >= lcs[i][j + 1u]) ++i;
        else ++j;
    }
    /* ASR rewrites inserted before already consumed speech are revisions, not
     * new words authorizing movement into a later chorus. */
    for (j = 0u; j < consumed_prefix; ++j) if (mapping[j] == -1) mapping[j] = -2;
    /* A changed terminal token is also a revision, even when no later anchor
     * survives ("amber silver" -> "amber copper"). Reserve the consumed old
     * suffix before treating any appended tokens as new speech. */
    size_t replaced = 0u;
    for (i = retained_old_end; i < engine->heard_count; ++i)
        if (engine->heard_token_word[i] != -1) ++replaced;
    for (j = consumed_prefix; j < count && replaced > 0u; ++j) {
        if (mapping[j] == -1) { mapping[j] = -2; --replaced; }
    }
    /* Partial hypotheses can shrink then grow again. Keep the largest consumed
     * token ordinal for the segment, not merely the tokens still visible in its
     * latest revision. The offset also keeps this guard valid beyond 32 tokens. */
    size_t offset = total_count - count;
    for (j = 0u; j < count; ++j)
        if (offset + j < engine->heard_consumed_count && mapping[j] == -1) mapping[j] = -2;
}

static void remember_heard(vf_engine *engine, const uint64_t *hashes,
                           const int16_t *mapping, size_t count,
                           size_t total_count, int continuation,
                           uint64_t hash, size_t length, int is_final) {
    if (!continuation) engine->heard_consumed_count = 0u;
    for (size_t i = 0u; i < count; ++i) {
        engine->heard_token_hash[i] = hashes[i];
        engine->heard_token_word[i] = mapping[i];
        size_t ordinal = total_count - count + i + 1u;
        if (mapping[i] != -1 && ordinal > engine->heard_consumed_count)
            engine->heard_consumed_count = ordinal;
    }
    engine->heard_count = (uint8_t)count;
    engine->heard_token_count = total_count;
    engine->heard_hash = hash;
    engine->heard_length = length;
    engine->heard_final = (uint8_t)(is_final != 0);
}

static int apply_transcript_match(vf_engine *engine, uint16_t best_word,
                                  size_t matches, int is_final,
                                  int allow_early_line_rollover,
                                  int *pending_line_rollover) {
    float confidence = 0.60f + 0.08f * (float)(matches - 1u) + (is_final ? 0.05f : 0.0f);
    if (confidence > 0.95f) confidence = 0.95f;
    engine->confidence = confidence;
    engine->processed_ticks += 1u;
    uint16_t target_word = best_word;
    uint16_t matched_line = engine->words[best_word].line;
    const vf_line_ref *line = &engine->lines[matched_line];
    uint16_t line_last_word = (uint16_t)(line->first_word + line->word_count - 1u);
    /* Preserve the host's last-word timer: the same partial/final can finish its
     * pending line once, but cannot consume a later repeated line. */
    if (best_word == line_last_word && matched_line + 1u < engine->line_count) {
        if (allow_early_line_rollover) target_word = engine->lines[matched_line + 1u].first_word;
        else if (pending_line_rollover != NULL) *pending_line_rollover = 1;
    }
    if (target_word == engine->current_word) return 0;
    engine->current_word = target_word;
    engine->revision += 1u;
    return 1;
}

int vf_engine_follow_transcript_policy(vf_engine *engine, const char *transcript,
                                       size_t length, int is_final,
                                       int allow_early_line_rollover,
                                       int *pending_line_rollover) {
    if (pending_line_rollover != NULL) *pending_line_rollover = 0;
    if (engine == NULL || transcript == NULL || length == 0u) return -1;
    if (engine->word_count == 0u || engine->status != VF_STATUS_TRACKING) return 0;
    uint64_t hash = bytes_hash(transcript, length);
    if (engine->transcript_valid && engine->transcript_hash == hash &&
        engine->transcript_length == length) {
        if (is_final) engine->heard_final = 1u;
        if (engine->current_word != engine->transcript_word) return 0;
        return apply_transcript_match(engine, engine->transcript_word,
            engine->transcript_matches, is_final, allow_early_line_rollover, pending_line_rollover);
    }

    vf_token_view heard[VF_TRANSCRIPT_HISTORY];
    uint64_t heard_hashes[VF_TRANSCRIPT_HISTORY];
    size_t heard_count = 0u, total_count = 0u, cursor = 0u;
    while (cursor < length) {
        while (cursor < length && isspace((unsigned char)transcript[cursor])) ++cursor;
        if (cursor >= length) break;
        size_t start = cursor;
        while (cursor < length && !isspace((unsigned char)transcript[cursor])) ++cursor;
        vf_token_view token = trimmed_token(transcript + start, cursor - start);
        uint64_t fingerprint = token_hash(token);
        if (fingerprint == 0u) continue;
        ++total_count;
        if (heard_count == VF_TRANSCRIPT_HISTORY) {
            memmove(heard, heard + 1, (VF_TRANSCRIPT_HISTORY - 1u) * sizeof(heard[0]));
            memmove(heard_hashes, heard_hashes + 1, (VF_TRANSCRIPT_HISTORY - 1u) * sizeof(heard_hashes[0]));
            --heard_count;
        }
        heard[heard_count] = token;
        heard_hashes[heard_count++] = fingerprint;
    }
    if (heard_count == 0u) return 0;

    int prefix_extension = engine->heard_length <= length &&
        bytes_hash(transcript, engine->heard_length) == engine->heard_hash;
    int continuation = !engine->heard_final || prefix_extension;
    int16_t mapping[VF_TRANSCRIPT_HISTORY];
    map_heard_history(engine, heard_hashes, heard_count, total_count, continuation, prefix_extension, mapping);

    uint16_t first = engine->current_word;
    uint16_t origin = first > VF_FOLLOW_LOOKBACK ? (uint16_t)(first - VF_FOLLOW_LOOKBACK) : 0u;
    uint16_t last = (uint16_t)(first + VF_FOLLOW_FORWARD);
    if (last >= engine->word_count) last = (uint16_t)(engine->word_count - 1u);
    uint16_t first_line = engine->words[first].line;
    while (last > first && engine->words[last].line > first_line + 2u) --last;
    size_t expected_count = (size_t)(last - origin) + 1u;
    vf_token_view expected[VF_FOLLOW_EXPECTED];
    uint64_t expected_hashes[VF_FOLLOW_EXPECTED];
    uint8_t informative[VF_FOLLOW_EXPECTED];
    for (size_t i = 0u; i < expected_count; ++i) {
        const vf_word_ref *word = &engine->words[origin + i];
        expected[i].text = engine->text + word->offset;
        expected[i].length = word->length;
        expected_hashes[i] = token_hash(expected[i]);
        informative[i] = (uint8_t)informative_token(expected[i]);
    }

    vf_alignment_cell cells[VF_FOLLOW_EXPECTED + 1u][VF_TRANSCRIPT_HISTORY + 1u] = {{{0}}};
    vf_alignment_cell best = {0};
    size_t best_i = 0u, best_j = 0u;
    for (size_t i = 1u; i <= expected_count; ++i) {
        for (size_t j = 1u; j <= heard_count; ++j) {
            vf_alignment_cell cell = {0}, candidate = {0};
            if (cells[i - 1u][j].score > 3) {
                cell = cells[i - 1u][j]; cell.score -= 3; ++cell.text_gaps; cell.direction = 2u;
            }
            if (cells[i][j - 1u].score > 3) {
                candidate = cells[i][j - 1u]; candidate.score -= 3; ++candidate.heard_gaps; candidate.direction = 3u;
                if (alignment_better(candidate, cell)) cell = candidate;
            }
            /* One substituted ASR token is one local error, not two independent
             * omissions. It never counts as a match or supplies an anchor. */
            if (cells[i - 1u][j - 1u].score > 3) {
                candidate = cells[i - 1u][j - 1u]; candidate.score -= 3;
                ++candidate.text_gaps; ++candidate.heard_gaps; candidate.direction = 4u;
                if (alignment_better(candidate, cell)) cell = candidate;
            }
            uint16_t word_index = (uint16_t)(origin + i - 1u);
            int fresh = mapping[j - 1u] == -1;
            int allowed_context = fresh || mapping[j - 1u] == (int16_t)word_index;
            if (allowed_context && expected_hashes[i - 1u] == heard_hashes[j - 1u] &&
                token_equals(expected[i - 1u], heard[j - 1u])) {
                candidate = cells[i - 1u][j - 1u];
                if (candidate.score <= 0) memset(&candidate, 0, sizeof(candidate));
                candidate.score += (int16_t)(informative[i - 1u] ? 6 : 4);
                ++candidate.matches; candidate.informative += informative[i - 1u];
                if (fresh) { ++candidate.fresh_matches; candidate.fresh_informative += informative[i - 1u]; }
                candidate.direction = 1u;
                if (alignment_better(candidate, cell)) cell = candidate;
                if (fresh && word_index >= first) {
                    size_t jump = word_index - first, trailing = heard_count - j;
                    int admissible = trailing <= 2u && candidate.text_gaps <= 4u && candidate.heard_gaps <= 2u;
                    if (candidate.matches == 1u) {
                        size_t occurrences = 0u;
                        for (size_t k = 0u; k < expected_count; ++k)
                            if (expected_hashes[k] == heard_hashes[j - 1u] && token_equals(expected[k], heard[j - 1u])) ++occurrences;
                        admissible = admissible && informative[i - 1u] && occurrences == 1u && jump <= 4u &&
                            engine->words[word_index].line <= first_line + 1u && (!trailing || jump <= 2u);
                        /* Confirming the current non-final word is harmless and
                         * supplies context for a subsequently appended common word. */
                        if (jump == 0u && !trailing && engine->words[word_index].word_in_line + 1u < engine->lines[first_line].word_count) admissible = 1;
                    } else if (!candidate.informative) {
                        admissible = admissible && jump <= 2u && candidate.text_gaps == 0u && candidate.heard_gaps == 0u;
                    } else if (jump > 16u) {
                        int three_anchors = candidate.fresh_matches >= 3u && candidate.fresh_informative >= 2u;
                        int exact_phrase = candidate.fresh_matches >= 4u && candidate.fresh_informative >= 1u &&
                            candidate.text_gaps == 0u && candidate.heard_gaps == 0u &&
                            unique_exact_span(expected_hashes, expected_count, i - candidate.matches, candidate.matches);
                        admissible = admissible && (three_anchors || exact_phrase);
                    } else if (jump > 8u) {
                        admissible = admissible && candidate.fresh_matches >= 2u &&
                            (candidate.fresh_informative >= 2u || candidate.fresh_matches >= 3u);
                    }
                    vf_alignment_cell ranked = candidate;
                    ranked.score -= (int16_t)(trailing * 2u);
                    if (admissible && (best.matches == 0u || alignment_better(ranked, best) ||
                        (ranked.score == best.score && candidate.matches == best.matches &&
                         word_index == (uint16_t)(origin + best_i - 1u) && j > best_j))) {
                        best = ranked; best_i = i; best_j = j;
                    }
                }
            }
            cells[i][j] = cell;
        }
    }
    if (best.matches == 0u) {
        /* A revised partial/final may retain an already-heard line ending
         * without supplying any fresh match. Preserve only that exact consumed
         * position, so a burst of corrections cannot cancel its host timer.
         * A lexical suffix alone is insufficient: a removed/replaced last word,
         * appended noise, penultimate word or another repeated occurrence must
         * not confirm the pending ending. The timer may roll it forward once. */
        int retained_line_end = continuation && engine->transcript_valid &&
            engine->transcript_word == first &&
            mapping[heard_count - 1u] == (int16_t)first &&
            engine->words[first].word_in_line + 1u == engine->lines[first_line].word_count &&
            first_line + 1u < engine->line_count &&
            token_equals(heard[heard_count - 1u], expected[first - origin]);
        remember_heard(engine, heard_hashes, mapping, heard_count,
            total_count, continuation, hash, length, is_final);
        if (retained_line_end) {
            engine->transcript_hash = hash;
            engine->transcript_length = length;
            return apply_transcript_match(engine, first, engine->transcript_matches,
                is_final, allow_early_line_rollover, pending_line_rollover);
        }
        return 0;
    }

    /* The endpoint is a diagonal even if the globally best cell at that index
     * preferred a skip. Reconstruct its predecessor, then consume the prefix. */
    size_t trace_i = best_i, trace_j = best_j;
    mapping[trace_j - 1u] = (int16_t)(origin + trace_i - 1u);
    --trace_i; --trace_j;
    while (trace_i > 0u && trace_j > 0u && cells[trace_i][trace_j].score > 0) {
        uint8_t direction = cells[trace_i][trace_j].direction;
        if (direction == 1u) {
            mapping[trace_j - 1u] = (int16_t)(origin + trace_i - 1u); --trace_i; --trace_j;
        } else if (direction == 2u) --trace_i;
        else if (direction == 3u) --trace_j;
        else if (direction == 4u) { --trace_i; --trace_j; }
        else break;
    }
    for (size_t j = 0u; j < best_j; ++j) if (mapping[j] == -1) mapping[j] = -2;
    remember_heard(engine, heard_hashes, mapping, heard_count,
        total_count, continuation, hash, length, is_final);
    uint16_t best_word = (uint16_t)(origin + best_i - 1u);
    engine->transcript_hash = hash;
    engine->transcript_length = length;
    engine->transcript_word = best_word;
    engine->transcript_matches = best.matches;
    engine->transcript_valid = 1;
    return apply_transcript_match(engine, best_word, best.matches, is_final,
                                   allow_early_line_rollover, pending_line_rollover);
}
int vf_engine_follow_transcript(vf_engine *engine, const char *transcript,
                                size_t length, int is_final) {
    return vf_engine_follow_transcript_policy(engine, transcript, length, is_final, 1, NULL);
}

const char *vf_status_name(vf_status status) {
    switch (status) {
        case VF_STATUS_EMPTY: return "EMPTY";
        case VF_STATUS_HOLD: return "HOLD";
        case VF_STATUS_TRACKING: return "TRACKING";
        case VF_STATUS_LOST: return "LOST";
        case VF_STATUS_MANUAL: return "MANUAL";
        default: return "UNKNOWN";
    }
}

static size_t append_json_string(char *out, size_t capacity, size_t used, const char *key,
                                 const char *value, size_t value_length, int comma) {
    if (used >= capacity) return used;
    int n = snprintf(out + used, capacity - used, "\"%s\":\"", key);
    if (n < 0 || (size_t)n >= capacity - used) return capacity;
    used += (size_t)n;
    used += json_escape(value, value_length, out + used, capacity - used);
    if (used + 3 >= capacity) return capacity;
    out[used++] = '"';
    if (comma) out[used++] = ',';
    out[used] = '\0';
    return used;
}

size_t vf_engine_snapshot_json(const vf_engine *engine, char *out, size_t capacity) {
    if (engine == NULL || out == NULL || capacity < 64) return 0;
    uint16_t line_index = 0;
    uint16_t word_in_line = 0;
    uint16_t line_word_count = 0;
    uint16_t word_index = 0;
    if (engine->word_count > 0) {
        word_index = engine->current_word;
        line_index = engine->words[word_index].line;
        word_in_line = engine->words[word_index].word_in_line;
        line_word_count = engine->lines[line_index].word_count;
    }
    float progress = engine->word_count > 1 ? (float)word_index / (float)(engine->word_count - 1) : 0.0f;
    int n = snprintf(out, capacity,
        "{\"status\":\"%s\",\"confidence\":%.3f,\"revision\":%llu,"
        "\"lineIndex\":%u,\"lineCount\":%u,\"wordIndex\":%u,\"wordCount\":%u,"
        "\"wordInLine\":%u,\"lineWordCount\":%u,\"progress\":%.4f,",
        vf_status_name(engine->status), engine->confidence,
        (unsigned long long)engine->revision, line_index, engine->line_count,
        word_index, engine->word_count, word_in_line, line_word_count, progress);
    if (n < 0 || (size_t)n >= capacity) return 0;
    size_t used = (size_t)n;
    const char *empty = "";
    const vf_line_ref *previous = line_index > 0 ? &engine->lines[line_index - 1] : NULL;
    const vf_line_ref *current = engine->line_count > 0 ? &engine->lines[line_index] : NULL;
    const vf_line_ref *next = line_index + 1 < engine->line_count ? &engine->lines[line_index + 1] : NULL;
    used = append_json_string(out, capacity, used, "previousLine",
        previous ? engine->text + previous->offset : empty, previous ? previous->length : 0, 1);
    used = append_json_string(out, capacity, used, "currentLine",
        current ? engine->text + current->offset : empty, current ? current->length : 0, 1);
    used = append_json_string(out, capacity, used, "nextLine",
        next ? engine->text + next->offset : empty, next ? next->length : 0, 0);
    if (used + 2 >= capacity) return 0;
    out[used++] = '}';
    out[used] = '\0';
    return used;
}
