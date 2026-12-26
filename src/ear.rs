//! Listens to a song: band levels for the visualiser and, for lyrics without times, an estimate of
//! when each line is sung.
//!
//! The estimate is a forced alignment. The text becomes a chain of broad sound classes (open vowel,
//! hiss, nasal, stop ...), each with a typical spectral shape, and the most probable walk through the
//! chain over the whole song says when every line starts. No language or voice model is needed; the
//! only prior knowledge is the small `SOUNDS` table.

use rustfft::{Fft, FftPlanner, num_complex::Complex};
use std::{f32::consts::TAU, sync::Arc};

pub const BANDS: usize = 8;

/// Edges halfway (in octaves) between the centres 55, 120, 250, 500, 1000, 2100, 4500, 9500 Hz.
const LEVEL_EDGES: [f32; BANDS + 1] = [37.0, 81.0, 173.0, 354.0, 707.0, 1449.0, 3074.0, 6538.0, 13_900.0];
const SPECTRUM: usize = 13;
const SPECTRUM_EDGES: [f32; SPECTRUM + 1] =
    [194.0, 301.0, 431.0, 603.0, 818.0, 1077.0, 1421.0, 1895.0, 2498.0, 3273.0, 4307.0, 5642.0, 7429.0, 10_121.0];
/// Band of the frame's overall voice loudness (200-5000 Hz) inside `Heard`.
const LOUD: usize = SPECTRUM;
type Heard = [f32; SPECTRUM + 1];

const CLASSES: usize = 16;
/// Letters naming the classes; `-` is "nobody sings", `?` a vowel of unknown colour.
const NAMES: &[u8; CLASSES] = b"-AEIOUYSZMLWKGH?";
const GAP: u8 = 0;
const VOWELS: std::ops::Range<u8> = 1..7;
const ANY: u8 = 15;

/// Spectral shape of each class, measured on real songs, relative to the second around it and in
/// units where the song's own spectral variation is white. Rows follow `NAMES`.
const SOUNDS: [[f32; SPECTRUM]; CLASSES] = [
    [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0], // gap
    [0.04, 0.02, 0.52, 0.81, 0.54, 0.55, -0.27, -0.29, 0.15, 0.09, -0.15, 0.0, 0.02], // A
    [-0.01, 0.05, 0.66, 0.55, 0.14, -0.15, 0.60, 0.16, 0.03, -0.14, -0.08, -0.03, 0.06], // E
    [0.37, 0.41, -0.02, -0.24, -0.14, -0.17, 0.19, 1.11, 0.26, -0.10, -0.15, 0.05, 0.05], // I
    [0.03, 0.10, 0.53, 0.46, 0.58, 0.41, -0.88, -0.35, 0.09, 0.11, 0.07, -0.07, -0.06], // O
    [0.14, 0.41, 0.09, -0.11, 0.09, 0.11, -0.19, -0.12, -0.03, 0.01, 0.02, 0.21, -0.08], // U
    [0.21, 0.31, 0.39, -0.11, -0.08, 0.09, 0.51, -0.20, 0.04, -0.04, 0.17, 0.18, -0.11], // Y
    [-0.58, -0.44, -0.50, -0.42, -0.29, -0.15, -0.22, -0.19, 0.05, 0.99, 1.56, 1.30, 1.15], // S
    [-0.59, -0.37, -0.47, -0.34, -0.27, -0.15, -0.09, 0.42, 1.05, 1.23, 0.89, 0.41, -0.48], // Z
    [0.56, -0.05, -0.55, -0.47, 0.01, -0.09, -0.32, -0.27, -0.39, -0.12, -0.20, -0.26, -0.04], // M
    [0.11, -0.03, -0.11, -0.23, -0.20, 0.11, 0.61, -0.40, -0.11, -0.05, -0.08, -0.08, -0.31], // L
    [0.25, 0.27, 0.06, -0.27, -0.42, -0.36, 0.21, 0.68, -0.01, 0.22, -0.38, -0.04, 0.18], // W
    [-0.79, -0.43, -0.55, -0.34, -0.22, -0.16, -0.19, -0.20, -0.20, -0.12, 0.03, -0.23, -0.08], // K
    [-0.24, -0.15, -0.59, -0.32, -0.38, -0.29, -0.37, -0.40, -0.24, -0.33, -0.13, -0.24, -0.13], // G
    [-0.26, -0.59, -0.14, -0.35, -0.22, -0.14, -0.08, -0.26, -0.20, -0.16, 0.01, -0.05, -0.09], // H
    [0.13, 0.22, 0.36, 0.23, 0.19, 0.14, -0.01, 0.05, 0.09, -0.01, -0.02, 0.06, -0.02], // Q
];

/// Frequent English words whose spelling hides their sound.
const WORDS: &[(&str, &str)] = &[
    ("a", "Y"), ("about", "YGAUK"), ("again", "YGEM"), ("ah", "A"), ("all", "OL"), ("and", "EMG"), ("are", "AL"),
    ("as", "ES"), ("away", "YWEI"), ("baby", "GEIGI"), ("be", "GI"), ("beautiful", "GWUKIHYL"), ("because", "GIKYS"),
    ("been", "GIM"), ("before", "GIHOL"), ("blue", "GLU"), ("break", "KLEIK"), ("by", "GAI"), ("call", "KOL"),
    ("cold", "KOLG"), ("come", "KYM"), ("could", "KUG"), ("day", "GEI"), ("dead", "GEG"), ("do", "GU"),
    ("does", "GYS"), ("don't", "GOMK"), ("done", "GYM"), ("door", "GOL"), ("down", "GAUM"), ("eight", "EIK"),
    ("ever", "EWYL"), ("every", "EWLI"), ("eye", "AI"), ("eyes", "AIS"), ("few", "HU"), ("find", "HAIMG"),
    ("for", "HOL"), ("found", "HAUMG"), ("friend", "HLEMG"), ("from", "HLYM"), ("girl", "GYL"), ("give", "GIW"),
    ("go", "GO"), ("gone", "GAM"), ("gonna", "GYMY"), ("good", "GUG"), ("great", "KLEIK"), ("has", "HES"),
    ("have", "HEW"), ("he", "HI"), ("head", "HEG"), ("heart", "HALK"), ("here", "HIL"), ("hey", "HEI"),
    ("his", "HIS"), ("hold", "HOLG"), ("how", "HAU"), ("i", "AI"), ("i'll", "AIL"), ("i'm", "AIM"), ("i've", "AIW"),
    ("into", "IMKU"), ("is", "IS"), ("it's", "IKS"), ("kind", "KAIMG"), ("know", "MO"), ("la", "LA"),
    ("life", "LAIH"), ("light", "LAIK"), ("live", "LIW"), ("look", "LUK"), ("love", "LYW"), ("me", "MI"),
    ("mind", "MAIMG"), ("money", "MYMI"), ("more", "MOL"), ("mother", "MYHYL"), ("my", "MAI"), ("need", "MIG"),
    ("never", "MEWYL"), ("new", "MU"), ("night", "MAIK"), ("no", "MO"), ("now", "MAU"), ("of", "YW"), ("oh", "O"),
    ("old", "OLG"), ("once", "WYMS"), ("one", "WYM"), ("only", "OMLI"), ("ooh", "U"), ("or", "OL"), ("other", "YHYL"),
    ("out", "AUK"), ("over", "OWYL"), ("own", "OM"), ("people", "GIGYL"), ("put", "GUK"), ("rain", "LEIM"),
    ("right", "LAIK"), ("said", "SEG"), ("say", "SEI"), ("says", "SES"), ("she", "ZI"), ("should", "ZUG"),
    ("so", "SO"), ("some", "SYM"), ("that", "HEK"), ("the", "HY"), ("their", "HEL"), ("there", "HEL"),
    ("these", "HIS"), ("they", "HEI"), ("this", "HIS"), ("those", "HOS"), ("though", "HO"), ("thought", "HOK"),
    ("through", "HLU"), ("time", "KAIM"), ("to", "KU"), ("told", "KOLG"), ("tonight", "KUMAIK"), ("took", "KUK"),
    ("true", "KLU"), ("wait", "WEIK"), ("wanna", "WAMY"), ("was", "WYS"), ("way", "WEI"), ("we", "WI"),
    ("were", "WYL"), ("what", "WYK"), ("where", "WEL"), ("who", "HU"), ("why", "WAI"), ("word", "WYLG"),
    ("work", "WYLK"), ("world", "WYLG"), ("would", "WUG"), ("yeah", "WE"), ("you", "WU"), ("young", "WYM"),
    ("your", "WOL"),
];
/// English spelling, applied in order; capitals are finished classes.
const SPELLING: &[(&str, &str)] = &[
    ("tch", "Z"), ("sh", "Z"), ("ch", "Z"), ("th", "H"), ("ph", "H"), ("ck", "K"), ("igh", "AI"), ("gh", ""),
    ("wh", "W"), ("qu", "KW"), ("ce", "Se"), ("ci", "Si"), ("cy", "Sy"), ("x", "KS"), ("dge", "Z"), ("kn", "M"),
    ("wr", "L"), ("eer", "IL"), ("ear", "IL"), ("ee", "I"), ("ea", "I"), ("oo", "U"), ("ould", "UG"), ("our", "OL"),
    ("ou", "AU"), ("ow", "AU"), ("ai", "EI"), ("ay", "EI"), ("oi", "OI"), ("oy", "OI"), ("au", "O"), ("aw", "O"),
    ("ie", "I"), ("ei", "EI"), ("ey", "I"), ("oa", "O"), ("ue", "U"), ("ew", "U"), ("ing", "IM"), ("er", "YL"),
    ("ir", "YL"), ("ur", "YL"), ("ar", "AL"), ("or", "OL"), ("al", "OL"), ("tion", "ZYM"),
];

const VOWEL: f64 = 0.25; // seconds, first guess; then measured in the song
const CONSONANT: f64 = 0.1;
/// Labelled line times lead the first sound by about this much, and the eye likes it so.
const LEAD: f64 = 0.1;
/// Quieter than this below the loudest band is treated as silence (dB).
const FLOOR: f32 = 40.0;
/// Frames of prior belief in `SOUNDS` when adapting it to the singer.
const TRUST: f32 = 200.0;
/// How much better, per sound, the text must fit than the same text backwards. Wrong lyrics
/// nearly always stay under 0.2; songs that align well are above 0.35.
const CONVINCED: f64 = 0.25;

pub struct Ear {
    rate: f64,
    size: usize,
    fft: Arc<dyn Fft<f32>>,
    window: Vec<f32>,
    twiddle: Vec<Complex<f32>>,
    level_bins: [usize; BANDS + 1],
    spectrum_bins: [usize; SPECTRUM + 1],
    detail: bool,
    pending: Vec<f32>,
    buffer: Vec<Complex<f32>>,
    scratch: Vec<Complex<f32>>,
    levels: Vec<[f32; BANDS]>,
    heard: Vec<Heard>,
}

fn db(power: f32) -> f32 {
    if power.is_finite() { 10.0 * (power + 1e-12).log10() } else { -120.0 }
}

impl Ear {
    pub fn new(rate: u32, detail: bool) -> Self {
        let rate = rate.max(8000) as f64;
        // About 46 ms: fine enough for syllables, long enough to tell vowels apart.
        let size = 1usize << (rate * 0.0464).log2().round() as u32;
        let hz = rate as f32 / size as f32;
        let bin = |f: f32| ((f / hz).round() as usize).clamp(1, size / 2);
        // The levels need only the mono mix, so a half-size transform does.
        let fft = FftPlanner::new().plan_fft_forward(if detail { size } else { size / 2 });
        let window: Vec<f32> = (0..size).map(|i| 0.5 - 0.5 * (TAU * i as f32 / size as f32).cos()).collect();
        let norm = (2.0 / (size as f32 * window.iter().map(|w| w * w).sum::<f32>())).sqrt();
        Ear {
            rate,
            size,
            window: window.iter().map(|w| w * norm).collect(),
            twiddle: (0..=size / 2).map(|k| Complex::from_polar(1.0, -TAU * k as f32 / size as f32)).collect(),
            level_bins: LEVEL_EDGES.map(bin),
            spectrum_bins: SPECTRUM_EDGES.map(bin),
            detail,
            pending: Vec::new(),
            buffer: vec![Complex::default(); fft.len()],
            scratch: vec![Complex::default(); fft.get_inplace_scratch_len()],
            fft,
            levels: Vec::new(),
            heard: Vec::new(),
        }
    }

    /// Interleaved stereo samples in any chunk size.
    pub fn hear(&mut self, stereo: &[f32]) {
        // Bounded pieces, so that a whole song in one call is not copied at once.
        for piece in stereo.chunks(1 << 15) {
            self.pending.extend_from_slice(piece);
            let mut at = 0;
            while self.pending.len() >= at + 2 * self.size {
                self.frame(at);
                at += self.size;
            }
            self.pending.drain(..at);
        }
    }

    /// Levels in dB (RMS of each band; about -120 for silence) of frames finished since the last call.
    pub fn levels(&mut self) -> Vec<[f32; BANDS]> {
        std::mem::take(&mut self.levels)
    }

    /// Seconds between two frames.
    pub fn step(&self) -> f64 {
        self.size as f64 / 2.0 / self.rate
    }

    fn frame(&mut self, at: usize) {
        let n = self.size;
        let samples = &self.pending[at..at + 2 * n];
        let mut levels = [0f32; BANDS];
        if !self.detail {
            for ((z, s), w) in self.buffer.iter_mut().zip(samples.as_chunks::<4>().0).zip(self.window.as_chunks::<2>().0) {
                *z = Complex::new((s[0] + s[1]) * w[0] * 0.5, (s[2] + s[3]) * w[1] * 0.5);
            }
            self.fft.process_with_scratch(&mut self.buffer, &mut self.scratch);
            let half = n / 2;
            for (level, edge) in levels.iter_mut().zip(self.level_bins.windows(2)) {
                *level = db((edge[0]..edge[1].max(edge[0] + 1).min(half))
                    .map(|k| {
                        let (a, b) = (self.buffer[k], self.buffer[half - k].conj());
                        let odd = (a - b) * self.twiddle[k];
                        ((a + b + Complex::new(odd.im, -odd.re)) * 0.5).norm_sqr()
                    })
                    .sum());
            }
            self.levels.push(levels);
            return;
        }
        // Left as real and right as imaginary part: one transform gives both.
        for ((z, s), w) in self.buffer.iter_mut().zip(samples.as_chunks::<2>().0).zip(&self.window) {
            *z = Complex::new(s[0] * w, s[1] * w);
        }
        self.fft.process_with_scratch(&mut self.buffer, &mut self.scratch);
        let (buffer, half) = (&self.buffer, n / 2);
        let mid_side = |k: usize| {
            let (a, b) = (buffer[k], buffer[n - k].conj());
            let (left, right) = (a + b, Complex::new(a.im - b.im, b.re - a.re));
            ((left + right).norm_sqr() / 16.0, (left - right).norm_sqr() / 16.0)
        };
        for (level, edge) in levels.iter_mut().zip(self.level_bins.windows(2)) {
            *level = db((edge[0]..edge[1].max(edge[0] + 1).min(half)).map(|k| mid_side(k).0).sum());
        }
        self.levels.push(levels);
        let mut heard = [0f32; SPECTRUM + 1];
        let mut loud = 0.0;
        for (band, edge) in self.spectrum_bins.windows(2).enumerate() {
            let power: f32 = (edge[0]..edge[1].max(edge[0] + 1).min(half))
                .map(|k| {
                    // Singers stand in the middle; what is wide is mostly the band.
                    let (mid, side) = mid_side(k);
                    (mid.sqrt() - 0.5 * side.sqrt()).max(0.0).powi(2)
                })
                .sum();
            if band < 11 {
                loud += power;
            }
            heard[band] = db(power);
        }
        heard[LOUD] = db(loud);
        self.heard.push(heard);
    }

    /// Start and end second of each line. `None` in `lines` is a blank line between stanzas.
    /// One entry per `Some`, in order. Returns `None` when it cannot be done or when the text does
    /// not convincingly fit what is sung (instrumental, wrong lyrics).
    pub fn align(&self, lines: &[Option<&str>]) -> Option<Vec<(f64, f64)>> {
        Some(self.fit(lines, true)?.1)
    }

    /// The same, and how much of the song the text explains: of several texts, the most is best.
    pub fn rate(&self, lines: &[Option<&str>]) -> Option<(f64, Vec<(f64, f64)>)> {
        self.fit(lines, true)
    }

    /// The same while the song is still arriving: only the lines that were surely heard already.
    pub fn align_so_far(&self, lines: &[Option<&str>]) -> Option<Vec<(f64, f64)>> {
        Some(self.fit(lines, false)?.1)
    }

    /// Seconds heard until now.
    pub fn secs(&self) -> f64 {
        self.heard.len() as f64 * self.step()
    }

    fn fit(&self, lines: &[Option<&str>], whole: bool) -> Option<(f64, Vec<(f64, f64)>)> {
        let text = Text::new(lines);
        let song = Song::new(&self.heard, 2.0 * self.step())?;
        // Every sound takes at least one frame; near that limit nothing is left to decide.
        if text.lines.is_empty() || whole && text.sounds() * 5 > song.frames * 4 {
            return None;
        }
        let (chain, emission) = song.adapt(&text, whole);
        let (fit, starts) = song.starts(&chain, &emission, whole);
        let path = song.walk(&chain, &emission, whole);
        let reached = *path.last()? as usize;
        let sounds = chain.class[..=reached].iter().filter(|c| **c != GAP).count();
        // Too little text says nothing about whether it is the right one.
        if !whole && sounds < 60 {
            return None;
        }
        let mut explains = f64::INFINITY;
        for decoy in [text.backwards(false), text.backwards(true)] {
            let (chain, emission) = song.adapt(&decoy, whole);
            let gain = fit - song.starts(&chain, &emission, whole).0;
            if gain.is_nan() || gain / (sounds as f64) < CONVINCED {
                return None;
            }
            explains = explains.min(gain);
        }
        let mut times: Vec<(f64, f64)> = Vec::with_capacity(starts.len());
        for (line, start) in starts.iter().enumerate() {
            // What comes next may still change the reading of the last seconds.
            if !whole && (chain.first[line] > reached || *start > self.secs() - 4.0) {
                break;
            }
            let floor = times.last().map_or(0.0, |t| t.0 + 0.05);
            let end = path.partition_point(|&s| s as usize <= chain.last[line]);
            times.push(((start - LEAD).max(floor), end as f64 * song.step));
        }
        for i in 0..times.len() {
            let limit = times.get(i + 1).map_or(f64::INFINITY, |t| t.0);
            times[i].1 = times[i].1.max(times[i].0 + 0.2).min(limit);
        }
        Some((explains, times))
    }
}

/// Lines of words of sound classes; the flag says that a stanza ends after the line.
struct Text {
    lines: Vec<(Vec<Vec<u8>>, bool)>,
}

#[derive(Clone, Copy, PartialEq)]
enum Spelling {
    Turkish,
    English,
    /// Read letter by letter, which suits most other languages.
    Plain,
}

impl Text {
    fn new(lines: &[Option<&str>]) -> Self {
        let spelling = spelling(lines);
        let mut out: Vec<(Vec<Vec<u8>>, bool)> = Vec::new();
        for line in lines {
            let Some(line) = line else {
                if let Some(last) = out.last_mut() {
                    last.1 = true;
                }
                continue;
            };
            let mut words: Vec<Vec<u8>> = line
                .to_lowercase()
                .split_whitespace()
                .map(|w| if spelling == Spelling::English { english(w) } else { letters(w, spelling == Spelling::Turkish) })
                .filter(|w| !w.is_empty())
                .collect();
            if words.is_empty() {
                words.push(vec![ANY]);
            }
            out.push((words, false));
        }
        Text { lines: out }
    }

    fn sounds(&self) -> usize {
        self.lines.iter().flat_map(|l| &l.0).map(Vec::len).sum()
    }

    /// The same sounds and lengths in the wrong order, within each line or over the whole song.
    fn backwards(&self, whole: bool) -> Text {
        let mut lines = self.lines.clone();
        for (words, _) in &mut lines {
            words.reverse();
            words.iter_mut().for_each(|w| w.reverse());
        }
        if whole {
            lines.reverse();
            let last = lines.len().saturating_sub(1);
            for i in 0..last {
                lines[i].1 = lines[i + 1].1;
            }
        }
        Text { lines }
    }
}

fn spelling(lines: &[Option<&str>]) -> Spelling {
    let (mut words, mut english) = (0, 0);
    for line in lines.iter().flatten() {
        if line.contains(['ı', 'ş', 'ğ', 'İ', 'Ş', 'Ğ']) {
            return Spelling::Turkish;
        }
        for word in line.split_whitespace() {
            words += 1;
            let word = word.trim_matches(|c: char| !c.is_alphanumeric()).to_ascii_lowercase();
            english += matches!(word.as_str(), "the" | "you" | "and" | "i" | "to" | "my" | "it" | "is" | "of" | "i'm" | "your" | "that" | "we" | "oh") as usize;
        }
    }
    if english * 20 > words { Spelling::English } else { Spelling::Plain }
}

fn class(name: u8) -> Option<u8> {
    NAMES.iter().position(|&n| n == name).map(|c| c as u8)
}

fn push(out: &mut Vec<u8>, class: u8) {
    if out.last() != Some(&class) {
        out.push(class);
    }
}

fn letters(word: &str, turkish: bool) -> Vec<u8> {
    let mut out = Vec::new();
    for c in word.chars() {
        let name = match c {
            'c' if !turkish => b'K',
            'a' | 'â' | 'á' | 'à' | 'ã' | 'å' | 'ā' | 'ą' | 'а' | 'я' | 'α' | 'ά' => b'A',
            'e' | 'é' | 'è' | 'ê' | 'ë' | 'ä' | 'æ' | 'ö' | 'ø' | 'ę' | 'ě' | 'е' | 'э' | 'ё' | 'ε' | 'έ' => b'E',
            'i' | 'î' | 'í' | 'ì' | 'ï' | 'ü' | 'и' | 'і' | 'ї' | 'ι' | 'ί' | 'η' | 'ή' | 'υ' | 'ύ' => b'I',
            'ı' | 'ы' | 'ă' => b'Y',
            'o' | 'ó' | 'ò' | 'ô' | 'õ' | 'ő' | 'о' | 'ο' | 'ό' | 'ω' | 'ώ' => b'O',
            'u' | 'û' | 'ú' | 'ù' | 'ű' | 'ů' | 'у' | 'ю' => b'U',
            's' | 'z' | 'x' | 'ß' | 'ś' | 'ź' | 'ż' | 'с' | 'з' | 'ц' | 'σ' | 'ς' | 'ζ' | 'ξ' | 'ψ' => b'S',
            'ş' | 'ș' | 'ç' | 'c' | 'j' | 'š' | 'č' | 'ž' | 'ć' | 'ж' | 'ч' | 'ш' | 'щ' => b'Z',
            'm' | 'n' | 'ñ' | 'ń' | 'ň' | 'м' | 'н' | 'μ' | 'ν' => b'M',
            'l' | 'r' | 'ł' | 'ř' | 'л' | 'р' | 'λ' | 'ρ' => b'L',
            'v' | 'w' | 'y' | 'в' | 'й' | 'β' => b'W',
            'p' | 't' | 'k' | 'q' | 'ț' | 'п' | 'т' | 'к' | 'π' | 'τ' | 'κ' => b'K',
            'b' | 'd' | 'g' | 'б' | 'д' | 'г' | 'γ' | 'δ' => b'G',
            'h' | 'f' | 'х' | 'ф' | 'χ' | 'φ' | 'θ' => b'H',
            // Other scripts: count each sign as a syllable of unknown sound.
            c if !c.is_ascii() && c.is_alphabetic() && !matches!(c, 'ğ' | 'ь' | 'ъ') => {
                out.extend(class(b'G').into_iter().chain([ANY]));
                continue;
            }
            _ => continue,
        };
        if let Some(c) = class(name) {
            push(&mut out, c);
        }
    }
    out
}

fn english(token: &str) -> Vec<u8> {
    let mut out = Vec::new();
    for word in token.replace('’', "'").split(|c: char| !c.is_ascii_lowercase() && c != '\'') {
        let word = word.trim_matches('\'');
        if let Ok(known) = WORDS.binary_search_by_key(&word, |w| w.0) {
            WORDS[known].1.bytes().filter_map(class).for_each(|c| push(&mut out, c));
            continue;
        }
        let mut word = silent_e(&word.replace('\'', ""));
        for (from, to) in SPELLING {
            if word.contains(from) {
                word = word.replace(from, to);
            }
        }
        for (i, c) in word.bytes().enumerate() {
            let name = match c {
                b'a' | b'e' => b'E',
                b'i' => b'I',
                b'y' => if i == 0 { b'W' } else { b'I' },
                b'o' => b'A',
                b'u' => b'Y',
                b's' | b'z' => b'S',
                b'j' => b'Z',
                b'm' | b'n' => b'M',
                b'l' | b'r' => b'L',
                b'v' | b'w' => b'W',
                b'c' | b'p' | b't' | b'k' | b'q' => b'K',
                b'b' | b'd' | b'g' => b'G',
                b'h' | b'f' => b'H',
                done => done,
            };
            if let Some(c) = class(name) {
                push(&mut out, c);
            }
        }
    }
    if out.is_empty() && token.chars().any(|c| !c.is_ascii() && c.is_alphabetic()) {
        return letters(token, false);
    }
    out
}

/// "love", "times", "changed": the e after a vowel and one consonant is not sung.
fn silent_e(word: &str) -> String {
    let (stem, tail) = match word.as_bytes() {
        [.., b'e', b'd'] => (&word[..word.len() - 2], "d"),
        [.., b'e', b's'] => (&word[..word.len() - 2], "s"),
        [.., b'e'] => (&word[..word.len() - 1], ""),
        _ => return word.into(),
    };
    match stem.as_bytes() {
        [.., v, c] if b"aeiouy".contains(v) && b"bcdfgklmnprstvz".contains(c) => {
            let voiced = if tail == "d" && b"dt".contains(c) { "Yd" } else { tail };
            format!("{stem}{voiced}")
        }
        _ => word.into(),
    }
}

/// The text as a left-to-right walk: sounds, optional short pauses between words, longer ones
/// between lines. All weights are log probabilities per frame.
struct Chain {
    class: Vec<u8>,
    stay: Vec<f32>,
    next: Vec<f32>,
    /// Jumping over the pause that follows.
    skip: Vec<f32>,
    first: Vec<usize>,
    last: Vec<usize>,
}

const NEVER: f32 = -1e30;

impl Chain {
    fn new(text: &Text, vowel: f64, step: f64) -> Self {
        let mut c = Chain { class: vec![GAP], stay: vec![0.0], next: vec![0.0], skip: vec![NEVER], first: vec![], last: vec![] };
        let count = text.lines.len();
        for (i, (words, stanza)) in text.lines.iter().enumerate() {
            c.first.push(c.class.len());
            for (w, word) in words.iter().enumerate() {
                if w > 0 {
                    c.pause(0.05, 3.0 * step, true);
                }
                for &sound in word {
                    let long = VOWELS.contains(&sound) || sound == ANY;
                    let frames = ((if long { vowel } else { CONSONANT }) / step).max(1.05);
                    c.add(sound, (1.0 - 1.0 / frames).ln() as f32, (1.0 / frames).ln() as f32);
                }
            }
            c.last.push(c.class.len() - 1);
            let end = i + 1 == count;
            // Within a stanza waiting is dear: shouts in a long intro must not pass for its lines.
            if *stanza || end { c.pause(0.9, 0.05 * step, !end) } else { c.pause(0.4, 2.0 * step, true) }
        }
        c
    }

    fn add(&mut self, class: u8, stay: f32, next: f32) {
        self.class.push(class);
        self.stay.push(stay);
        self.next.push(next);
        self.skip.push(NEVER);
    }

    fn pause(&mut self, chance: f64, cost: f64, optional: bool) {
        let s = self.class.len() - 1;
        let leave = self.next[s];
        self.next[s] = leave + chance.ln() as f32;
        if optional {
            self.skip[s] = leave + (1.0 - chance).ln() as f32;
        }
        self.add(GAP, -cost as f32, 0.0);
    }
}

type Emission = Vec<[f32; CLASSES]>;

/// What was heard, whitened, two analysis frames per step.
struct Song {
    step: f64,
    frames: usize,
    spectrum: Vec<[f32; SPECTRUM]>,
    /// Bonus for starting a line where the voice band gets louder.
    rise: Vec<f32>,
}

impl Song {
    fn new(heard: &[Heard], step: f64) -> Option<Self> {
        let frames = heard.len() / 2;
        let loudest = heard.iter().flat_map(|h| &h[..SPECTRUM]).fold(-120f32, |a, &b| a.max(b));
        if frames < 40 || loudest < -80.0 {
            return None;
        }
        let pair = |t: usize, b: usize, floor: f32| (heard[2 * t][b].max(floor) + heard[2 * t + 1][b].max(floor)) / 2.0;
        let mut spectrum = vec![[0f32; SPECTRUM]; frames];
        let half = (0.7 / step) as usize;
        #[allow(clippy::needless_range_loop)] // columns, not rows
        for b in 0..SPECTRUM {
            let band: Vec<f32> = (0..frames).map(|t| pair(t, b, loudest - FLOOR)).collect();
            // Relative to the second around it, which removes the arrangement and the mix.
            for (t, around) in smooth(&band, half).into_iter().enumerate() {
                spectrum[t][b] = band[t] - around;
            }
        }
        whiten(&mut spectrum);
        let mut sorted: Vec<f32> = (0..frames).map(|t| pair(t, LOUD, -120.0)).collect();
        let loud = sorted.clone();
        sorted.sort_by(f32::total_cmp);
        let floor = sorted[frames * 95 / 100] - 30.0;
        let mean = |r: std::ops::Range<usize>| r.clone().map(|t| loud[t].max(floor)).sum::<f32>() / r.len().max(1) as f32;
        let reach = ((0.46 / step) as usize).max(1);
        let rise = (0..frames)
            .map(|t| {
                let before = if t == 0 { loud[0].max(floor) } else { mean(t.saturating_sub(reach)..t) };
                ((mean(t..(t + reach).min(frames)) - before) / 6.0).clamp(-1.0, 2.0)
            })
            .collect();
        Some(Song { step, frames, spectrum, rise })
    }

    fn emission(&self, sounds: &[[f32; SPECTRUM]; CLASSES]) -> Emission {
        let half: [f32; CLASSES] = std::array::from_fn(|c| 0.5 * dot(&sounds[c], &sounds[c]));
        let weight = (self.step / 0.0464) as f32;
        self.spectrum.iter().map(|x| std::array::from_fn(|c| weight * (dot(x, &sounds[c]) - half[c]))).collect()
    }

    /// Learns the singer's pace and voice from a first alignment.
    fn adapt(&self, text: &Text, whole: bool) -> (Chain, Emission) {
        let mut vowel = VOWEL;
        let mut emission = self.emission(&SOUNDS);
        for _ in 0..2 {
            let chain = Chain::new(text, vowel, self.step);
            let mut path = self.walk(&chain, &emission, whole);
            if !whole && path.last().is_some_and(|s| *s < 8) {
                // An unusual voice may pass for silence, and nothing would be learned from it.
                let mut dear = emission.clone();
                dear.iter_mut().for_each(|e| e[GAP as usize] -= 1.0);
                path = self.walk(&chain, &dear, whole);
            }
            let (mut sum, mut count) = ([[0f32; SPECTRUM]; CLASSES], [0f32; CLASSES]);
            for (&s, x) in path.iter().zip(&self.spectrum) {
                let c = chain.class[s as usize] as usize;
                count[c] += 1.0;
                sum[c].iter_mut().zip(x).for_each(|(a, b)| *a += b);
            }
            let long = |c: usize| VOWELS.contains(&(c as u8)) || c == ANY as usize;
            let sung: f32 = (0..CLASSES).filter(|&c| long(c)).map(|c| count[c]).sum();
            let vowels = chain.class.iter().filter(|&&c| long(c as usize)).count().max(1);
            vowel = (sung as f64 * self.step / vowels as f64).clamp(0.1, 0.6);
            let mut sounds = SOUNDS;
            for c in 1..CLASSES {
                for (m, s) in sounds[c].iter_mut().zip(&sum[c]) {
                    *m = (s + TRUST * *m) / (count[c] + TRUST);
                }
            }
            emission = self.emission(&sounds);
        }
        (Chain::new(text, vowel, self.step), emission)
    }

    /// Most probable state of every frame. It ends with the text only if the song is `whole`.
    fn walk(&self, chain: &Chain, emission: &Emission, whole: bool) -> Vec<u32> {
        let n = chain.class.len();
        // Two cells of padding in front stand for "no predecessor".
        let mut now = vec![NEVER; n + 2];
        let mut new = vec![NEVER; n + 2];
        let mut steps = vec![0u8; n];
        // Two bits per cell keep a long song in a few megabytes.
        let row = n.div_ceil(4);
        let mut back = vec![0u8; row * self.frames];
        let pad = |v: &[f32]| [&[NEVER; 2], v].concat();
        let (next, skip) = (pad(&chain.next), pad(&chain.skip));
        for (t, e) in emission.iter().enumerate() {
            if t == 0 {
                new[2] = e[GAP as usize];
                new[3] = e[chain.class[1] as usize] + self.rise[0];
            } else {
                let (stay, class) = (&chain.stay[..n], &chain.class[..n]);
                let (a0, a1, a2) = (&now[2..n + 2], &now[1..n + 1], &now[..n]);
                let (n1, k2) = (&next[1..n + 1], &skip[..n]);
                let (out, steps) = (&mut new[2..n + 2], &mut steps[..n]);
                for s in 0..n {
                    let (x, y, z) = (a0[s] + stay[s], a1[s] + n1[s], a2[s] + k2[s]);
                    let m = if y > x { y } else { x };
                    steps[s] = if z > m { 2 } else { (y > x) as u8 };
                    out[s] = if z > m { z } else { m };
                }
                for &s in &chain.first {
                    let (x, y, z) = (a0[s] + stay[s], a1[s] + n1[s] + self.rise[t], a2[s] + k2[s] + self.rise[t]);
                    (out[s], steps[s]) = if x >= y && x >= z { (x, 0) } else if y >= z { (y, 1) } else { (z, 2) };
                }
                for (o, &c) in out.iter_mut().zip(class) {
                    *o += e[c as usize & (CLASSES - 1)];
                }
                for (b, s) in back[t * row..].iter_mut().zip(steps.chunks(4)) {
                    *b = s.iter().rev().fold(0, |b, s| b << 2 | s);
                }
            }
            std::mem::swap(&mut now, &mut new);
        }
        let mut s = if now[n] > now[n + 1] { n - 2 } else { n - 1 };
        if !whole {
            s = (0..n).max_by(|a, b| now[a + 2].total_cmp(&now[b + 2])).unwrap_or(0);
        }
        let mut path = vec![0; self.frames];
        for t in (0..self.frames).rev() {
            path[t] = s as u32;
            s = s.saturating_sub((back[t * row + s / 4] >> (s % 4 * 2) & 3) as usize);
        }
        path
    }

    /// Log likelihood of the text, and the median start second of each line over all walks: unlike
    /// the single best walk, it does not jump when two readings are about equally good.
    fn starts(&self, chain: &Chain, emission: &Emission, whole: bool) -> (f64, Vec<f64>) {
        let n = chain.class.len();
        let lines = chain.first.len();
        let front = |v: &[f32]| -> Vec<f64> { [0.0; 2].into_iter().chain(v.iter().map(|&x| (x as f64).exp())).collect() };
        let stay: Vec<f64> = chain.stay.iter().map(|&x| (x as f64).exp()).collect();
        let (next, skip) = (front(&chain.next), front(&chain.skip));
        let likelihood = |e: &[f32; CLASSES]| {
            let top = e.iter().copied().fold(f32::MIN, f32::max);
            (top as f64, e.map(|x| ((x - top) as f64).exp()))
        };
        let tiny = |x: f64| if x < 1e-290 { 0.0 } else { x };
        let mut now = vec![0f64; n + 2];
        let mut new = vec![0f64; n + 2];
        let mut entered = vec![f32::NEG_INFINITY; lines * self.frames];
        let mut scale = vec![0f64; self.frames];
        let mut total = 0.0;
        for (t, e) in emission.iter().enumerate() {
            let (top, l) = likelihood(e);
            let bonus = (self.rise[t] as f64).exp();
            if t == 0 {
                new[2] = l[GAP as usize];
                new[3] = l[chain.class[1] as usize] * bonus;
                entered[0] = new[3].ln() as f32;
            } else {
                let (a0, a1, a2) = (&now[2..n + 2], &now[1..n + 1], &now[..n]);
                let (n1, k2, stay, class) = (&next[1..n + 1], &skip[..n], &stay[..n], &chain.class[..n]);
                let out = &mut new[2..n + 2];
                for s in 0..n {
                    out[s] = a0[s] * stay[s] + a1[s] * n1[s] + a2[s] * k2[s];
                }
                for (line, &s) in chain.first.iter().enumerate() {
                    let enter = (a1[s] * n1[s] + a2[s] * k2[s]) * bonus;
                    out[s] = a0[s] * stay[s] + enter;
                    entered[line * self.frames + t] = (enter * l[class[s] as usize]).ln() as f32;
                }
                for (o, &c) in out.iter_mut().zip(class) {
                    *o *= l[c as usize & (CLASSES - 1)];
                }
            }
            let peak = new.iter().copied().fold(0.0, f64::max);
            if peak <= 0.0 || !peak.is_finite() {
                return (f64::NAN, Vec::new());
            }
            scale[t] = peak.ln();
            total += top + scale[t];
            let y = 1.0 / peak;
            new.iter_mut().for_each(|x| *x = tiny(*x * y));
            for line in 0..lines {
                entered[line * self.frames + t] -= scale[t] as f32;
            }
            std::mem::swap(&mut now, &mut new);
        }
        let ends = if whole { n - 2 } else { 0 };
        total += now[ends + 2..n + 2].iter().sum::<f64>().ln();

        // Backwards; here the padding is behind.
        let (next, skip) = (&next[2..], &skip[2..]);
        let mut after = vec![0f64; n + 2];
        let mut g = vec![0f64; n + 2];
        after[ends..n].fill(1.0);
        let mut offset = 0.0;
        for t in (0..self.frames).rev() {
            for (line, &s) in chain.first.iter().enumerate() {
                entered[line * self.frames + t] += (after[s].ln() + offset) as f32;
            }
            if t == 0 {
                break;
            }
            let (_, l) = likelihood(&emission[t]);
            let bonus = (self.rise[t] as f64).exp();
            for ((g, &a), &c) in g.iter_mut().zip(&after[..n]).zip(&chain.class) {
                *g = a * l[c as usize & (CLASSES - 1)];
            }
            let (g0, g1, g2) = (&g[..n], &g[1..n + 1], &g[2..n + 2]);
            let (next, skip, stay, out) = (&next[..n], &skip[..n], &stay[..n], &mut after[..n]);
            for s in 0..n {
                out[s] = g0[s] * stay[s] + g1[s] * next[s] + g2[s] * skip[s];
            }
            for &s in &chain.first {
                out[s - 1] += g[s] * next[s - 1] * (bonus - 1.0);
                if s > 1 {
                    out[s - 2] += g[s] * skip[s - 2] * (bonus - 1.0);
                }
            }
            let peak = after.iter().copied().fold(0.0, f64::max);
            if peak <= 0.0 || !peak.is_finite() {
                return (f64::NAN, Vec::new());
            }
            let y = 1.0 / peak;
            after.iter_mut().for_each(|x| *x = tiny(*x * y));
            offset += peak.ln() - scale[t];
        }
        let starts = entered
            .chunks(self.frames)
            .map(|line| {
                let top = line.iter().copied().fold(f32::NEG_INFINITY, f32::max);
                let weight = |x: &f32| ((x - top) as f64).exp();
                let half = line.iter().map(weight).sum::<f64>() / 2.0;
                let mut sum = 0.0;
                let at = line.iter().position(|x| {
                    sum += weight(x);
                    sum >= half
                });
                at.unwrap_or(0) as f64 * self.step
            })
            .collect();
        (total, starts)
    }
}

fn dot(a: &[f32; SPECTRUM], b: &[f32; SPECTRUM]) -> f32 {
    a.iter().zip(b).map(|(a, b)| a * b).sum()
}

/// Moving average over `half` values to each side, edges repeated.
fn smooth(x: &[f32], half: usize) -> Vec<f32> {
    let at = |i: isize| x[i.clamp(0, x.len() as isize - 1) as usize] as f64;
    let half = half as isize;
    let mut sum: f64 = (-half..=half).map(at).sum();
    (0..x.len() as isize)
        .map(|i| {
            let mean = sum / (2 * half + 1) as f64;
            sum += at(i + half + 1) - at(i - half);
            mean as f32
        })
        .collect()
}

/// Makes the bands uncorrelated with equal variance (Cholesky), so that plain distances mean something.
fn whiten(x: &mut [[f32; SPECTRUM]]) {
    let n = x.len() as f64;
    let mut mean = [0f64; SPECTRUM];
    x.iter().for_each(|r| (0..SPECTRUM).for_each(|i| mean[i] += r[i] as f64 / n));
    let mut l = [[0f64; SPECTRUM]; SPECTRUM];
    for r in x.iter() {
        for i in 0..SPECTRUM {
            for j in 0..=i {
                l[i][j] += (r[i] as f64 - mean[i]) * (r[j] as f64 - mean[j]) / n;
            }
        }
    }
    for i in 0..SPECTRUM {
        // Keeps bands that never change (silence, low sample rates) harmless.
        l[i][i] += 0.5;
        for j in 0..=i {
            let rest: f64 = l[i][j] - (0..j).map(|k| l[i][k] * l[j][k]).sum::<f64>();
            l[i][j] = if i == j { rest.max(1e-6).sqrt() } else { rest / l[j][j] };
        }
    }
    for r in x {
        let mut y = [0f64; SPECTRUM];
        for i in 0..SPECTRUM {
            y[i] = (r[i] as f64 - mean[i] - (0..i).map(|k| l[i][k] * y[k]).sum::<f64>()) / l[i][i];
        }
        *r = y.map(|v| v as f32);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 44_100;

    /// Sings `text` (Turkish spelling, one sound per letter) with crude formants.
    fn sing(audio: &mut Vec<f32>, noise: &mut u32, text: &str) {
        for c in text.chars() {
            let (seconds, formants): (f32, &[f32]) = match c {
                'a' => (0.22, &[750.0, 1250.0]),
                'i' => (0.22, &[300.0, 2300.0]),
                'o' => (0.22, &[500.0, 900.0]),
                's' => (0.12, &[]),
                _ => (0.08, &[]),
            };
            let count = (seconds * RATE as f32) as usize;
            let mut last = 0.0;
            for i in 0..count {
                let t = i as f32 / RATE as f32;
                let fade = (i.min(count - i) as f32 / 400.0).min(1.0);
                let white = hiss(noise);
                let v = if !formants.is_empty() {
                    (1..24).map(|h| 170.0 * h as f32).map(|f| {
                        let gain: f32 = formants.iter().map(|p| (-((f - p) / 150.0).powi(2)).exp()).sum();
                        gain * (TAU * f * t).sin()
                    }).sum::<f32>() * 0.2
                } else if c == 's' { (white - last) * 0.15 } else { 0.0 };
                last = white;
                let v = v * fade + white * 0.0005;
                audio.extend([v, v]);
            }
        }
    }

    fn hiss(seed: &mut u32) -> f32 {
        *seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        *seed as f32 / u32::MAX as f32 * 2.0 - 1.0
    }

    fn rest(audio: &mut Vec<f32>, noise: &mut u32, seconds: f32) {
        for _ in 0..(seconds * RATE as f32) as usize {
            let v = hiss(noise) * 0.0005;
            audio.extend([v, v]);
        }
    }

    const LINES: [&str; 6] = ["sasa kisi topo", "ısosi tapa sisi", "sapa sos ipi", "opo topo sasi", "isa pati sosa", "sisi soso kata"];

    #[test]
    fn finds_sung_lines_and_rejects_wrong_ones() {
        let (mut audio, mut noise, mut truth) = (Vec::new(), 1, Vec::new());
        rest(&mut audio, &mut noise, 3.0);
        for (i, line) in LINES.iter().enumerate() {
            truth.push(audio.len() as f64 / 2.0 / RATE as f64);
            sing(&mut audio, &mut noise, &line.replace(' ', "").replace('ı', "i"));
            rest(&mut audio, &mut noise, if i == 2 { 5.0 } else { 0.7 });
        }
        let mut ear = Ear::new(RATE, true);
        audio.chunks(777).for_each(|c| ear.hear(c));
        let lines: Vec<_> = LINES.iter().enumerate().flat_map(|(i, &l)| [Some(l), None].into_iter().take(1 + (i == 2) as usize)).collect();
        let times = ear.align(&lines).expect("clear singing");
        assert_eq!(times.len(), LINES.len());
        for (i, (time, start)) in times.iter().zip(&truth).enumerate() {
            assert!((time.0 - start).abs() < 0.4, "line {i}: {time:?} instead of {start}");
            assert!(time.1 > time.0 && times.get(i + 1).is_none_or(|n| time.1 <= n.0 && time.0 < n.0));
        }
        let wrong = ["mor dağlar", "oy benim yarim", "gel gel", "yollar uzun", "bana bir şey", "derdim var"].map(Some);
        assert!(ear.align(&wrong).is_none());
    }

    #[test]
    fn half_a_song_gives_the_lines_heard_until_then() {
        let (mut audio, mut noise, mut truth) = (Vec::new(), 1, Vec::new());
        rest(&mut audio, &mut noise, 3.0);
        for line in LINES.iter().cycle().take(18) {
            truth.push(audio.len() as f64 / 2.0 / RATE as f64);
            sing(&mut audio, &mut noise, &line.replace(' ', "").replace('ı', "i"));
            rest(&mut audio, &mut noise, 0.7);
        }
        let lines: Vec<_> = LINES.iter().cycle().take(18).map(|l| Some(*l)).collect();
        let mut ear = Ear::new(RATE, true);
        ear.hear(&audio[..audio.len() * 2 / 3 / 2 * 2]);
        let times = ear.align_so_far(&lines).expect("clear singing");
        assert!((8..=12).contains(&times.len()), "{} lines", times.len());
        // A line near the end may still move a little once the rest is there.
        let off: Vec<f64> = times.iter().zip(&truth).map(|(t, s)| (t.0 - s).abs()).collect();
        assert!(off.iter().all(|o| *o < 1.0) && off.iter().filter(|o| **o > 0.4).count() < 2, "{times:?} {truth:?}");
        assert!(Ear::new(RATE, true).align_so_far(&lines).is_none());
    }

    #[test]
    fn odd_input_is_no_problem() {
        let text = [Some("bir iki"), None, Some("♪"), Some("歌"), Some("don't"), Some("")];
        for rate in [0, 22_050, 32_000, 48_000, 96_000, 192_000] {
            for detail in [false, true] {
                let mut ear = Ear::new(rate, detail);
                assert!(ear.align(&text).is_none());
                ear.hear(&[0.5; 7]);
                ear.hear(&vec![0.0; 40_001]);
                ear.hear(&[f32::NAN; 3]);
                ear.hear(&vec![0.0; 2_000_000]);
                assert!(ear.align(&text).is_none() && ear.align(&[]).is_none() && ear.align(&[None]).is_none());
                assert!(ear.levels().last().is_some_and(|l| l.iter().all(|v| (-121.0..-119.0).contains(v))));
                assert!((0.015..0.035).contains(&ear.step()) || rate == 0);
            }
        }
    }

    #[test]
    fn a_steady_chord_is_not_singing() {
        let mut ear = Ear::new(RATE, true);
        let chord: Vec<f32> = (0..RATE * 30)
            .flat_map(|i| [[220.0, 277.0, 330.0].iter().map(|f| (TAU * (f * i as f32 / RATE as f32).fract()).sin() * 0.1).sum::<f32>(); 2])
            .collect();
        ear.hear(&chord);
        assert!(ear.align(&LINES.map(Some)).is_none());
    }

    #[test]
    fn levels_are_rms_and_the_same_on_both_paths() {
        let tone: Vec<f32> = (0..RATE).flat_map(|i| [(TAU * (1000.0 * i as f32 / RATE as f32).fract()).sin() * 0.5; 2]).collect();
        for detail in [false, true] {
            let mut ear = Ear::new(RATE, detail);
            tone.chunks(333).for_each(|c| ear.hear(c));
            let levels = ear.levels();
            let middle = levels[levels.len() / 2];
            assert!((middle[4] + 9.03).abs() < 0.2, "{middle:?}");
            assert!(middle.iter().enumerate().all(|(b, &v)| b == 4 || v < -50.0), "{middle:?}");
            assert!(ear.levels().is_empty());
        }
    }

    #[test]
    fn spelling_becomes_sound() {
        let name = |v: Vec<u8>| v.iter().map(|&c| NAMES[c as usize] as char).collect::<String>();
        assert!(WORDS.is_sorted_by_key(|w| w.0));
        assert_eq!(name(letters("şarkı", true)), "ZALKY");
        assert_eq!(name(english("(changed")), "ZEMGEG");
        assert_eq!(name(english("don’t")), "GOMK");
        assert_eq!(name(letters("歌う", false)), "G?G?");
    }
}
