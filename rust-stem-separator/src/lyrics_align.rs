//! Allineamento di un testo incollato dall'utente a una trascrizione con tempi.
//!
//! Input: il testo (anche in formato ChordPro) e i segmenti prodotti da Whisper
//! sulla traccia voce. Output: un LRC con il tempo di inizio di ogni riga.
//! Nessuna dipendenza esterna: solo std.

use std::fmt;

#[derive(Debug, Clone, PartialEq)]
pub struct Segment {
    pub start: f64,
    pub end: f64,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct LrcLine {
    pub time: f64,
    pub text: String,
    /// true se almeno una parola della riga e' stata agganciata alla trascrizione.
    pub matched: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Alignment {
    pub word_starts_ms: Vec<Vec<Option<u64>>>,
    pub lines: Vec<LrcLine>,
    /// Frazione di parole del testo agganciate alla trascrizione (0..1).
    pub coverage: f64,
    /// Somiglianza media delle parole agganciate (0..1).
    pub mean_similarity: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub enum AlignError {
    EmptyLyrics,
    EmptyTranscript,
    TooLarge,
    LowConfidence { coverage: f64 },
}

impl fmt::Display for AlignError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AlignError::TooLarge => write!(f, "Testo troppo lungo per allinearlo in memoria"),
            AlignError::EmptyLyrics => write!(f, "Il testo e' vuoto"),
            AlignError::EmptyTranscript => write!(f, "Nessuna parola riconosciuta nella voce"),
            AlignError::LowConfidence { coverage } => write!(
                f,
                "Allineamento poco affidabile ({:.0}% delle parole agganciate)",
                coverage * 100.0
            ),
        }
    }
}

impl std::error::Error for AlignError {}

/// Soglia minima di parole agganciate per accettare l'allineamento.
pub const MIN_COVERAGE: f64 = 0.45;

const SIM_ACCEPT: f64 = 0.62;
const GAP_LYRIC: f32 = -0.35; // parola del testo non trovata nell'audio
const GAP_ASR: f32 = -0.15; // parola trascritta che non e' nel testo
const MISMATCH: f32 = -1.0;

// ---------------------------------------------------------------- testo

/// Toglie direttive `{...}` e accordi `[C]` dal formato ChordPro.
/// Un testo semplice passa invariato.
pub fn lyric_lines(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for raw in text.lines() {
        let trimmed = raw.trim();
        if trimmed.starts_with('#') || trimmed.starts_with('{') && trimmed.ends_with('}') {
            continue;
        }
        let mut line = String::with_capacity(trimmed.len());
        let mut in_chord = false;
        let mut chord_len = 0usize;
        let mut chord = String::new();
        for ch in trimmed.chars() {
            if in_chord {
                if ch == ']' {
                    in_chord = false;
                    chord.clear();
                } else if ch == '\n' || chord_len > 30 {
                    // non e' un accordo: restituisci quel che avevamo letto
                    line.push('[');
                    line.push_str(&chord);
                    line.push(ch);
                    in_chord = false;
                    chord.clear();
                } else {
                    chord.push(ch);
                    chord_len += 1;
                }
            } else if ch == '[' {
                in_chord = true;
                chord_len = 0;
            } else {
                line.push(ch);
            }
        }
        if in_chord {
            line.push('[');
            line.push_str(&chord);
        }
        let line = line.split_whitespace().collect::<Vec<_>>().join(" ");
        if !line.is_empty() {
            out.push(line);
        }
    }
    out
}

fn fold(ch: char) -> Option<char> {
    let c = match ch {
        'à' | 'á' | 'â' | 'ä' | 'ã' | 'å' | 'À' | 'Á' | 'Â' | 'Ä' | 'Ã' | 'Å' => 'a',
        'è' | 'é' | 'ê' | 'ë' | 'È' | 'É' | 'Ê' | 'Ë' => 'e',
        'ì' | 'í' | 'î' | 'ï' | 'Ì' | 'Í' | 'Î' | 'Ï' => 'i',
        'ò' | 'ó' | 'ô' | 'ö' | 'õ' | 'Ò' | 'Ó' | 'Ô' | 'Ö' | 'Õ' => 'o',
        'ù' | 'ú' | 'û' | 'ü' | 'Ù' | 'Ú' | 'Û' | 'Ü' => 'u',
        'ñ' | 'Ñ' => 'n',
        'ç' | 'Ç' => 'c',
        '\'' | '’' | '`' | '´' => return None,
        c if c.is_alphanumeric() => c,
        _ => return None,
    };
    Some(c.to_lowercase().next().unwrap_or(c))
}

fn normalize_word(word: &str) -> String {
    word.chars().filter_map(fold).collect()
}

fn similarity(a: &str, b: &str) -> f64 {
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    if a == b {
        return 1.0;
    }
    // Exact equality was tested above. Limit fuzzy matching of malformed long tokens.
    if a.len().max(b.len()) > 256 {
        return 0.0;
    }
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let longest = a.len().max(b.len());
    if a.len().min(b.len()) <= 2 {
        return 0.0; // parole cortissime: o uguali o niente
    }
    if a.len().abs_diff(b.len()) * 2 > longest {
        return 0.0;
    }
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut cur = vec![0usize; b.len() + 1];
    for i in 1..=a.len() {
        cur[0] = i;
        for j in 1..=b.len() {
            let cost = if a[i - 1] == b[j - 1] { 0 } else { 1 };
            cur[j] = (prev[j] + 1).min(cur[j - 1] + 1).min(prev[j - 1] + cost);
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    1.0 - prev[b.len()] as f64 / longest as f64
}

// ------------------------------------------------------------ allineamento

struct LyricWord {
    norm: String,
    line: usize,
}

struct AsrWord {
    norm: String,
    start: f64,
}

fn asr_words(segments: &[Segment]) -> Vec<AsrWord> {
    let mut out = Vec::new();
    for seg in segments {
        let tokens: Vec<(&str, String)> = seg
            .text
            .split_whitespace()
            .map(|w| (w, normalize_word(w)))
            .filter(|(_, n)| !n.is_empty())
            .collect();
        if tokens.is_empty() {
            continue;
        }
        let total: usize = tokens.iter().map(|(_, n)| n.chars().count() + 1).sum();
        let span = (seg.end - seg.start).max(0.0);
        let mut acc = 0usize;
        for (_, norm) in tokens {
            let start = seg.start + span * acc as f64 / total as f64;
            acc += norm.chars().count() + 1;
            out.push(AsrWord { norm, start });
        }
    }
    out
}

/// Allinea le righe del testo alla trascrizione. Semi-globale: la trascrizione
/// puo' avere parole in piu' (intro parlata, allucinazioni) e il testo puo'
/// avere parole che Whisper non ha sentito.
pub fn align_lyrics(lyrics: &str, segments: &[Segment]) -> Result<Alignment, AlignError> {
    align_lyrics_with_onsets(lyrics, segments, &[])
}

/// Estimate phrase entrances from 20 ms RMS levels (dBFS) of an isolated vocal.
/// The crossing level is relative to that recording, so a change of gain does
/// not change the result. Short isolated spikes do not qualify as sung entries.
pub fn vocal_onsets(levels: &[f32]) -> Vec<f64> {
    if levels.len() < 25 { return Vec::new(); }
    let mut histogram = [0usize; 121];
    for &level in levels {
        histogram[(level.clamp(-120.0, 0.0).round() + 120.0) as usize] += 1;
    }
    let mut count = 0;
    let threshold = histogram.iter().position(|&n| {
        count += n;
        count >= levels.len() - levels.len() / 10
    }).unwrap_or(120) as f32 - 120.0 - 18.0;
    let mut onsets = Vec::new();
    for i in 15..=levels.len() - 10 {
        if levels[i - 1] >= threshold || levels[i] < threshold { continue; }
        let mut before: [f32; 15] = levels[i - 15..i].try_into().unwrap();
        let mut after: [f32; 10] = levels[i..i + 10].try_into().unwrap();
        before.sort_unstable_by(f32::total_cmp);
        after.sort_unstable_by(f32::total_cmp);
        let rise = (after[4] + after[5]) * 0.5;
        let t = i as f64 * 0.02;
        if before[7] < threshold - 2.0 && rise > threshold + 4.0 && rise - before[7] >= 10.0
            && onsets.last().is_none_or(|last| t - last >= 0.20) {
            onsets.push(t);
        }
    }
    onsets
}

/// As align_lyrics, with sorted, gain-independent vocal entrances when available.
pub fn align_lyrics_with_onsets(lyrics: &str, segments: &[Segment], onsets: &[f64]) -> Result<Alignment, AlignError> {
    let lines = lyric_lines(lyrics);
    let mut words: Vec<LyricWord> = Vec::new();
    for (line_index, line) in lines.iter().enumerate() {
        for w in line.split_whitespace() {
            let norm = normalize_word(w);
            if !norm.is_empty() {
                words.push(LyricWord { norm, line: line_index });
            }
        }
    }
    if words.is_empty() {
        return Err(AlignError::EmptyLyrics);
    }
    let asr = asr_words(segments);
    if asr.is_empty() {
        return Err(AlignError::EmptyTranscript);
    }

    let n = words.len();
    let m = asr.len();
    // Bound the quadratic comparison and traceback storage before allocating.
    let width = m + 1;
    let cells = (n + 1).checked_mul(width).filter(|&v| v <= 8_000_000)
        .ok_or(AlignError::TooLarge)?;
    // Direzioni: 0 = diagonale (aggancio o scambio), 1 = salta parola del testo, 2 = salta parola ASR.
    let mut trace = vec![0u8; cells];
    let mut prev = vec![0f32; width]; // riga 0: prefisso ASR libero
    let mut cur = vec![0f32; width];
    for j in 1..=m {
        trace[j] = 2;
    }
    for i in 1..=n {
        cur[0] = prev[0] + GAP_LYRIC;
        trace[i * width] = 1;
        for j in 1..=m {
            let sim = similarity(&words[i - 1].norm, &asr[j - 1].norm);
            let diag_score = if sim >= SIM_ACCEPT {
                (2.0 * sim as f32) - 0.6
            } else {
                MISMATCH
            };
            let diag = prev[j - 1] + diag_score;
            let skip_lyric = prev[j] + GAP_LYRIC;
            let skip_asr = cur[j - 1] + GAP_ASR;
            let (best, dir) = if diag >= skip_lyric && diag >= skip_asr {
                (diag, 0)
            } else if skip_lyric >= skip_asr {
                (skip_lyric, 1)
            } else {
                (skip_asr, 2)
            };
            cur[j] = best;
            trace[i * width + j] = dir;
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    // Suffisso ASR libero: partiamo dalla colonna con il punteggio migliore.
    let mut j = (0..=m)
        .max_by(|&a, &b| prev[a].partial_cmp(&prev[b]).unwrap_or(std::cmp::Ordering::Equal))
        .unwrap_or(m);
    let mut i = n;
    let mut matched_time: Vec<Option<f64>> = vec![None; n];
    let mut sim_sum = 0.0;
    let mut sim_count = 0usize;
    while i > 0 {
        match trace[i * width + j] {
            0 if j > 0 => {
                let sim = similarity(&words[i - 1].norm, &asr[j - 1].norm);
                if sim >= SIM_ACCEPT {
                    matched_time[i - 1] = Some(asr[j - 1].start);
                    sim_sum += sim;
                    sim_count += 1;
                }
                i -= 1;
                j -= 1;
            }
            2 if j > 0 => j -= 1,
            _ => i -= 1,
        }
    }

    let coverage = sim_count as f64 / n as f64;
    let mean_similarity = if sim_count == 0 { 0.0 } else { sim_sum / sim_count as f64 };
    if coverage < MIN_COVERAGE {
        return Err(AlignError::LowConfidence { coverage });
    }

    // A surviving word later in a line is evidence for that word, not its first syllable.
    // Infer a missing prefix from the surrounding word timings without moving known starts.
    let mut line_time: Vec<Option<f64>> = vec![None; lines.len()];
    let mut line_words = vec![0usize; lines.len()];
    for w in &words {
        line_words[w.line] += 1;
    }
    let mut line_begin = 0;
    for (k, &count) in line_words.iter().enumerate() {
        let line_end = line_begin + count;
        if let Some(prefix) = matched_time[line_begin..line_end].iter().position(Option::is_some) {
            let anchor = line_begin + prefix;
            let time = matched_time[anchor].unwrap();
            line_time[k] = Some(if prefix == 0 {
                time
            } else {
                // Use neighbouring pairs inside their respective lines. Gaps between
                // verses and sustained words must not set the local singing pace.
                let mut intervals = Vec::new();
                for i in anchor.saturating_sub(32)..(anchor + 32).min(n - 1) {
                    if words[i].line == words[i + 1].line {
                        if let (Some(a), Some(b)) = (matched_time[i], matched_time[i + 1]) {
                            let step = b - a;
                            if (0.1..=1.5).contains(&step) { intervals.push(step); }
                        }
                    }
                }
                intervals.sort_by(f64::total_cmp);
                let pace = intervals.get(intervals.len() / 2).copied().unwrap_or(0.42);
                let previous = (0..line_begin).rev().find(|&i| matched_time[i].is_some());
                if let Some(i) = previous {
                    let left = matched_time[i].unwrap();
                    let step = (time - left) / (anchor - i) as f64;
                    // Inside a continuous phrase, interpolate between the bounding
                    // anchors. Across a pause, extrapolate only the missing words.
                    let estimated = (time - (prefix as f64) * step.clamp(0.0, pace * 2.0)).max(left);
                    // Across a long unrecognised passage a single word cannot reliably
                    // locate the line. Prefer a nearby sustained vocal entrance.
                    if time - left > 8.0 && matched_time[line_begin..line_end].iter().flatten().count() == 1 {
                        let radius = (2.0 * prefix as f64 * pace).clamp(1.0, 2.0);
                        let begin = onsets.partition_point(|&t| t < (estimated - radius).max(left));
                        onsets[begin..].iter().copied().take_while(|&t| t <= (estimated + radius).min(time))
                            .min_by(|a, b| (a - estimated).abs().total_cmp(&(b - estimated).abs()))
                            .unwrap_or(estimated)
                    } else { estimated }
                } else {
                    (time - (prefix as f64) * pace).max(0.0)
                }
            });
        }
        line_begin = line_end;
    }
    let known: Vec<usize> = (0..lines.len()).filter(|&k| line_time[k].is_some()).collect();

    let avg_word = 0.42; // secondi per parola, solo per estrapolare ai bordi
    let mut resolved = vec![0f64; lines.len()];
    for k in 0..lines.len() {
        if let Some(t) = line_time[k] {
            resolved[k] = t;
            continue;
        }
        let left = known.iter().rev().find(|&&x| x < k).copied();
        let right = known.iter().find(|&&x| x > k).copied();
        resolved[k] = match (left, right) {
            (Some(l), Some(r)) => {
                let tl = line_time[l].unwrap_or(0.0);
                let tr = line_time[r].unwrap_or(tl);
                let weight = |a: usize, b: usize| -> f64 {
                    (a..b).map(|x| line_words[x].max(1) as f64).sum()
                };
                let total = weight(l, r);
                tl + (tr - tl) * weight(l, k) / total.max(1.0)
            }
            (Some(l), None) => {
                let tl = line_time[l].unwrap_or(0.0);
                let gap: f64 = (l..k).map(|x| line_words[x].max(1) as f64).sum();
                tl + gap * avg_word
            }
            (None, Some(r)) => {
                let tr = line_time[r].unwrap_or(0.0);
                let gap: f64 = (k..r).map(|x| line_words[x].max(1) as f64).sum();
                (tr - gap * avg_word).max(0.0)
            }
            (None, None) => 0.0,
        };
    }

    // Tempi monotoni non decrescenti, distanza minima tra righe 50 ms.
    for k in 1..resolved.len() {
        if resolved[k] < resolved[k - 1] + 0.05 {
            resolved[k] = resolved[k - 1] + 0.05;
        }
    }
    let out = lines
        .into_iter()
        .enumerate()
        .map(|(k, text)| LrcLine { time: resolved[k], text, matched: line_time[k].is_some() })
        .collect();
    let mut word_starts_ms=vec![Vec::new();line_words.len()];
    for (word,at) in words.iter().zip(matched_time.iter()){
        word_starts_ms[word.line].push(at.map(|t|(t*1000.).round() as u64));
    }
    Ok(Alignment { lines: out, coverage, mean_similarity, word_starts_ms })
}

/// Porta l'inizio di ogni riga sul piu' vicino inizio di voce (onset) entro
/// `window` secondi. `onsets` deve essere ordinato.
pub fn snap_to_onsets(alignment: &mut Alignment, onsets: &[f64], window: f64) {
    if onsets.is_empty() {
        return;
    }
    for line in alignment.lines.iter_mut() {
        let pos = onsets.partition_point(|&o| o < line.time);
        let mut best: Option<f64> = None;
        for candidate in [pos.checked_sub(1), Some(pos)].into_iter().flatten() {
            if let Some(&o) = onsets.get(candidate) {
                if (o - line.time).abs() <= window
                    && best.map_or(true, |b| (o - line.time).abs() < (b - line.time).abs())
                {
                    best = Some(o);
                }
            }
        }
        if let Some(o) = best {
            line.time = o;
        }
    }
    for k in 1..alignment.lines.len() {
        let floor = alignment.lines[k - 1].time + 0.05;
        if alignment.lines[k].time < floor {
            alignment.lines[k].time = floor;
        }
    }
}

pub fn format_timestamp(seconds: f64) -> String {
    let total_centis = (seconds.max(0.0) * 100.0).round() as u64;
    let minutes = total_centis / 6000;
    let secs = (total_centis % 6000) / 100;
    let centis = total_centis % 100;
    format!("{minutes:02}:{secs:02}.{centis:02}")
}

pub fn to_lrc(alignment: &Alignment) -> String {
    let mut out = String::new();
    for line in &alignment.lines {
        out.push('[');
        out.push_str(&format_timestamp(line.time));
        out.push(']');
        out.push_str(&line.text);
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seg(start: f64, end: f64, text: &str) -> Segment {
        Segment { start, end, text: text.into() }
    }

    #[test]
    fn strips_chordpro_and_directives() {
        let text = "# Appunti del musicista\n{title: Prova}\n[C]Ciao [G]mondo\n\n{comment: x}\nSeconda [Am7]riga\n";
        assert_eq!(lyric_lines(text), vec!["Ciao mondo", "Seconda riga"]);
    }

    #[test]
    fn aligns_clean_transcript() {
        let lyrics = "Nel blu dipinto di blu\nFelice di stare lassu\nVolare oh oh\n";
        let segments = vec![
            seg(10.0, 14.0, "Nel blu dipinto di blu"),
            seg(15.0, 19.0, "Felice di stare lassù"),
            seg(20.0, 23.0, "Volare oh oh"),
        ];
        let a = align_lyrics(lyrics, &segments).unwrap();
        assert!(a.coverage > 0.95);
        assert!((a.lines[0].time - 10.0).abs() < 0.3);
        assert!((a.lines[1].time - 15.0).abs() < 0.3);
        assert!((a.lines[2].time - 20.0).abs() < 0.3);
        assert!(a.lines.iter().all(|l| l.matched));
    }

    #[test]
    fn tolerates_asr_errors_and_extra_words() {
        let lyrics = "Ciao amore mio\nSei tutto per me\nResta qui con me\n";
        let segments = vec![
            seg(0.0, 3.0, "Grazie a tutti"), // intro parlata
            seg(5.0, 8.0, "Ciao amore mio"),
            seg(9.0, 12.0, "Sei tutto per me"),
            seg(13.0, 16.0, "Resta qui con mei"), // errore ASR
        ];
        let a = align_lyrics(lyrics, &segments).unwrap();
        assert!((a.lines[0].time - 5.0).abs() < 0.3);
        assert!((a.lines[1].time - 9.0).abs() < 0.3);
        assert!((a.lines[2].time - 13.0).abs() < 0.3);
    }

    #[test]
    fn missing_prefix_stays_between_the_adjacent_sung_words() {
        let lyrics = "prima riga finita\ndue parole poi arrivo\nultima frase";
        let segments = vec![
            seg(1., 1.4, "prima"), seg(1.5, 1.8, "riga"), seg(2., 2.4, "finita"),
            seg(3.5, 3.9, "poi"), seg(4., 4.4, "arrivo"), seg(5., 6., "ultima frase"),
        ];
        let a = align_lyrics(lyrics, &segments).unwrap();
        assert_eq!(a.lines[0].time, 1.);
        assert!((a.lines[1].time - 2.5).abs() < 0.01);
        assert_eq!(a.lines[2].time, 5.);
    }

    #[test]
    fn single_late_word_after_instrumental_uses_nearby_vocal_entry() {
        let lyrics = "prima riga finita\ndue arrivo parole\nultima frase";
        let segments = vec![seg(1., 2.5, "prima riga finita"), seg(15., 15.4, "arrivo"),
            seg(17., 18., "ultima frase")];
        let a = align_lyrics_with_onsets(lyrics, &segments, &[0.6, 8., 13.8, 17.4]).unwrap();
        assert_eq!(a.lines[0].time, 1.);
        assert_eq!(a.lines[1].time, 13.8);
        assert_eq!(a.lines[2].time, 17.);
    }

    #[test]
    fn vocal_entry_is_gain_independent_and_rejects_an_isolated_spike() {
        let mut envelope = vec![-55.; 120];
        envelope[20] = -12.;
        envelope[70..100].fill(-16.);
        let quiet: Vec<_> = envelope.iter().map(|x| x - 15.).collect();
        let expected = vec![70. * 0.02];
        assert_eq!(vocal_onsets(&envelope), expected);
        assert_eq!(vocal_onsets(&quiet), expected);
    }

    #[test]
    fn interpolates_lines_the_asr_missed() {
        let lyrics = "uno due tre quattro\ncinque sei sette otto\nnove dieci undici dodici\n";
        let segments = vec![
            seg(0.0, 4.0, "uno due tre quattro"),
            seg(8.0, 12.0, "nove dieci undici dodici"),
        ];
        let a = align_lyrics(lyrics, &segments).unwrap();
        assert!(!a.lines[1].matched);
        assert!(a.lines[1].time > 0.5 && a.lines[1].time < 8.0);
        assert!(a.lines[0].time <= a.lines[1].time && a.lines[1].time <= a.lines[2].time);
    }

    #[test]
    fn handles_repeated_chorus_in_order() {
        let lyrics = "la la la\nverso uno parole\nla la la\n";
        let segments = vec![
            seg(1.0, 3.0, "la la la"),
            seg(4.0, 7.0, "verso uno parole"),
            seg(8.0, 10.0, "la la la"),
        ];
        let a = align_lyrics(lyrics, &segments).unwrap();
        assert!((a.lines[0].time - 1.0).abs() < 0.4);
        assert!((a.lines[2].time - 8.0).abs() < 0.4);
    }

    #[test]
    fn rejects_unrelated_text() {
        let lyrics = "completamente diverso testo qui\naltro ancora diverso testo\n";
        let segments = vec![seg(0.0, 5.0, "hello world this is english lyrics")];
        match align_lyrics(lyrics, &segments) {
            Err(AlignError::LowConfidence { .. }) => {}
            other => panic!("atteso LowConfidence, ottenuto {other:?}"),
        }
    }

    #[test]
    fn errors_on_empty_inputs() {
        assert_eq!(align_lyrics("{title: x}\n", &[seg(0.0, 1.0, "a b c")]), Err(AlignError::EmptyLyrics));
        assert_eq!(align_lyrics("ciao", &[]), Err(AlignError::EmptyTranscript));
    }

    #[test]
    fn snaps_to_nearest_onset_within_window() {
        let mut a = Alignment { word_starts_ms:vec![],
            lines: vec![
                LrcLine { time: 10.2, text: "a".into(), matched: true },
                LrcLine { time: 15.0, text: "b".into(), matched: true },
            ],
            coverage: 1.0,
            mean_similarity: 1.0,
        };
        snap_to_onsets(&mut a, &[9.9, 10.5, 20.0], 0.5);
        assert_eq!(a.lines[0].time, 9.9);
        assert_eq!(a.lines[1].time, 15.0); // nessun onset nella finestra
    }

    #[test]
    fn formats_lrc() {
        assert_eq!(format_timestamp(75.456), "01:15.46");
        assert_eq!(format_timestamp(0.0), "00:00.00");
        let a = Alignment { word_starts_ms:vec![],
            lines: vec![LrcLine { time: 3.5, text: "ciao".into(), matched: true }],
            coverage: 1.0,
            mean_similarity: 1.0,
        };
        assert_eq!(to_lrc(&a), "[00:03.50]ciao\n");
    }

    #[test]
    fn rejects_oversized_comparison_before_traceback_allocation() {
        let lyrics = "parola ".repeat(2900);
        let segments = [seg(0.0, 60.0, &lyrics)];
        assert_eq!(align_lyrics(&lyrics, &segments), Err(AlignError::TooLarge));
    }
    #[test]
    fn aligns_long_song() {
        let mut lyrics = String::new();
        let mut segments = Vec::new();
        for k in 0..120 {
            let line = format!("parola{} altra{} ancora{} fine{}", k, k, k, k);
            lyrics.push_str(&line);
            lyrics.push('\n');
            segments.push(seg(k as f64 * 3.0, k as f64 * 3.0 + 2.5, &line));
        }

        let a = align_lyrics(&lyrics, &segments).unwrap();

        assert!((a.lines[100].time - 300.0).abs() < 0.5);
    }
}
