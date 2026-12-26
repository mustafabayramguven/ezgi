//! The moving "now playing" page: poster-sized words that fill up as they are sung, move the
//! way their meaning does and stand on colours taken from the cover. Without words the cover
//! spins like a record and its rays follow the music.
//!
//! It has to cost next to nothing: only cells something was drawn on are worked out, the
//! background moves in slow steps, and the page says itself when it will look different next.
use crate::ear::BANDS;
use crate::lyrics::{Lyrics, no_spaces};
use ab_glyph::{Font, FontArc, FontRef, FontVec, PxScale, ScaleFont, VariableFont, point};
use image::RgbImage;
use ratatui::buffer::{Buffer, Cell};
use ratatui::layout::Rect;
use ratatui::style::Color;
use ratatui::symbols::pixel::{OCTANTS, QUADRANTS};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock};
use std::time::Duration;

pub type Rgb = [f32; 3];
/// Height of a capital letter in the stored letter pictures.
const CAP: f32 = 64.0;
/// Room above (İ, Ğ) and below (Ş, Ç) the capitals, in capital heights.
const ABOVE: f32 = 0.32;
const BELOW: f32 = 0.28;
const LINE: f32 = 1.34;
const SPACE: f32 = 0.24;
/// How long a page of words takes to come and to go.
const COME: f64 = 0.16;
const LEAVE: f64 = 0.14;
/// A pause this long brings the record back.
const PAUSE: f64 = 3.0;
const WHITE: Rgb = [255.0; 3];
/// Strength of words that are still to come.
const GHOST: f32 = 0.27;

static POSTER: LazyLock<FontArc> = LazyLock::new(|| FontArc::new(FontRef::try_from_slice(include_bytes!("../font/Anton-Regular.ttf")).expect("bundled font")));

fn ease(p: f32) -> f32 {
    let p = p.clamp(0.0, 1.0);
    p * p * (3.0 - 2.0 * p)
}

fn blend(a: Rgb, b: Rgb, k: f32) -> Rgb {
    [0, 1, 2].map(|i| a[i] + (b[i] - a[i]) * k)
}

fn light(c: &Rgb) -> f32 {
    0.3 * c[0] + 0.59 * c[1] + 0.11 * c[2]
}

fn noise(a: u32, b: u32) -> u32 {
    let mut x = a.wrapping_mul(0x9E37_79B9) ^ b.wrapping_mul(0x85EB_CA6B).rotate_left(13);
    x ^= x >> 15;
    x = x.wrapping_mul(0x2C1B_3C6D);
    x ^ (x >> 12)
}

/// The same, from 0 to 1.
fn chance(a: u32, b: u32) -> f32 {
    noise(a, b) as f32 / u32::MAX as f32
}

// ---------- Letters as pictures ----------

/// Coverage of a letter, stored as a summed-area table so that it can be drawn at any size
/// and at fractions of a pixel without shimmering.
struct Letter {
    w: usize,
    h: usize,
    sums: Vec<u32>,
}

impl Letter {
    fn new(c: char, font: &FontArc) -> (Self, f32) {
        // Scale so that capitals come out CAP high whatever the font.
        let probe = font.outline_glyph(font.glyph_id('H').with_scale(100.0)).map_or(70.0, |g| g.px_bounds().height());
        let scaled = font.as_scaled(PxScale::from(100.0 * CAP / probe));
        let id = font.glyph_id(c);
        let wide = scaled.h_advance(id) + CAP * 0.03;
        let (w, h) = (wide.ceil() as usize + 4, (CAP * (1.0 + ABOVE + BELOW)) as usize);
        let mut px = vec![0u32; w * h];
        if let Some(o) = font.outline_glyph(id.with_scale_and_position(scaled.scale(), point(2.0, CAP * (1.0 + ABOVE)))) {
            let b = o.px_bounds();
            o.draw(|i, j, v| {
                let (i, j) = (i as i32 + b.min.x as i32, j as i32 + b.min.y as i32);
                if i >= 0 && j >= 0 && (i as usize) < w && (j as usize) < h {
                    px[j as usize * w + i as usize] = (v.clamp(0.0, 1.0) * 255.0) as u32;
                }
            });
        }
        let mut sums = vec![0u32; (w + 1) * (h + 1)];
        for y in 0..h {
            let mut row = 0;
            for x in 0..w {
                row += px[y * w + x];
                sums[(y + 1) * (w + 1) + x + 1] = sums[y * (w + 1) + x + 1] + row;
            }
        }
        (Letter { w, h, sums }, wide)
    }

    /// Mean coverage of a box, 0 to 1.
    fn mean(&self, x0: f32, y0: f32, x1: f32, y1: f32) -> f32 {
        let fit = |v: f32, max: usize| ((v + 0.5).max(0.0) as usize).min(max);
        let (a, b, c, d) = (fit(x0, self.w), fit(y0, self.h), fit(x1, self.w), fit(y1, self.h));
        let at = |x: usize, y: usize| self.sums[y * (self.w + 1) + x] as i64;
        ((at(c, d) + at(a, b) - at(a, d) - at(c, b)) as f32 / (255.0 * ((x1 - x0) * (y1 - y0)).max(1.0))).min(1.0)
    }

    /// Calls `f` with every dot of the page (`page`: its size) that the letter covers when its
    /// corner is at `at`: the dot, the place in the picture and how much is covered.
    /// Only the picture's rows between `rows` count.
    fn each(&self, at: (f32, f32), size: f32, rows: (f32, f32), page: (usize, usize), mut f: impl FnMut(usize, usize, f32, f32, f32)) {
        let step = 1.0 / size.max(0.01);
        // Boxes are whole pixels of the picture, or solid letters would look woven.
        let side = |v: f32, max: usize| {
            let a = (v.max(0.0) as usize).min(max);
            (a, ((v + step).max(0.0) as usize).max(a + 1).min(max))
        };
        let fit = |v: f32, max: usize| (v.ceil().max(0.0) as usize).min(max);
        let (x0, x1) = (fit(at.0, page.0), fit(at.0 + self.w as f32 * size, page.0));
        for y in fit(at.1 + rows.0 * size, page.1)..fit(at.1 + (self.h as f32).min(rows.1) * size, page.1) {
            let sy = (y as f32 - at.1) * step;
            let (b, d) = side(sy, self.h);
            let (up, down) = (&self.sums[b * (self.w + 1)..][..=self.w], &self.sums[d * (self.w + 1)..][..=self.w]);
            for x in x0..x1 {
                let sx = (x as f32 - at.0) * step;
                let (a, c) = side(sx, self.w);
                let ink = (down[c] - down[a]) - (up[c] - up[a]);
                if ink > 0 && c > a {
                    f(x, y, sx, sy, ink as f32 / (255 * (c - a) * (d - b).max(1)) as f32);
                }
            }
        }
    }
}

/// A font of this computer that has the character, for scripts the poster font lacks.
fn system_font(c: char) -> Option<FontArc> {
    fn walk(dir: &Path, deep: usize, out: &mut Vec<PathBuf>) {
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let p = e.path();
            if p.is_dir() && deep > 0 {
                walk(&p, deep - 1, out);
            } else if p.extension().and_then(|e| e.to_str()).is_some_and(|e| ["ttf", "otf", "ttc"].contains(&e.to_lowercase().as_str())) {
                out.push(p);
            }
        }
    }
    let home = PathBuf::from(std::env::var("HOME").unwrap_or_default());
    let mut dirs = vec![home.join(".local/share/fonts"), home.join(".fonts"), "/run/current-system/sw/share/X11/fonts".into()];
    let shared = std::env::var("XDG_DATA_DIRS").ok().filter(|d| !d.is_empty()).unwrap_or("/usr/local/share:/usr/share".into());
    dirs.extend(shared.split(':').map(|d| Path::new(d).join("fonts")));
    let mut files = vec![];
    dirs.iter().for_each(|d| walk(d, 4, &mut files));
    // Reading every font of a full system would take seconds, so the likely ones come first.
    let wide = no_spaces(c) || ('\u{1100}'..='\u{D7FF}').contains(&c);
    let score = |p: &PathBuf| {
        let n = p.file_name().and_then(|n| n.to_str()).unwrap_or("").to_lowercase();
        let has = |w: &[&str]| w.iter().any(|w| n.contains(w));
        let right = if wide { has(&["cjk", "sourcehan", "gothic", "wqy", "droidsansfallback", "hei", "nanum", "ipa"]) } else { has(&["dejavusans", "liberationsans", "notosans-", "opensans", "roboto", "ubuntu"]) };
        i32::from(!right) * 8 + i32::from(has(&["italic", "oblique", "mono", "serif", "emoji", "symbol", "nerd"])) * 4 + i32::from(!has(&["bold", "black", "heavy"])) * 2
    };
    files.sort_by_cached_key(|p| (score(p), p.clone()));
    files.into_iter().take(30).find_map(|f| {
        let mut font = FontVec::try_from_vec(std::fs::read(f).ok()?).ok()?;
        font.set_variation(b"wght", 800.0);
        Some(FontArc::new(font)).filter(|f| f.glyph_id(c).0 != 0)
    })
}

// ---------- Meaning ----------

/// What a word does while it is sung.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Act {
    Plain,
    /// Two thumps, like a heart.
    Beat,
    Burn,
    Freeze,
    Wave,
    Shine,
    Fall,
    Rise,
    Break,
    Shake,
    Vanish,
    Dance,
    Rush,
    Grow,
}

/// What drifts behind the words.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Mood {
    Hearts,
    Stars,
    Rain,
    Snow,
    Embers,
    Rays,
    Sea,
}

/// Word starts (or whole words, with a trailing '.') and what they bring.
const HINTS: [(&str, Act, Option<Mood>); 14] = [
    ("aşk aşığ sev. sevd sevg seviy severi sevi. kalb kalp yürek yüreğ gönlü gönlü gönül sarıl öp. öpüc öptü love heart kiss amor corazón", Act::Beat, Some(Mood::Hearts)),
    ("ateş alev yandı yanıyor yanar yansın yangın yak. yaktı yakıyor yakar cehennem küller fire burn flame hell. hot. ashes fuego", Act::Burn, Some(Mood::Embers)),
    ("kar. karlar karlı buz. buzl üşü soğuk kış. kışın dondu donuyor snow ice. cold freez frozen winter", Act::Freeze, Some(Mood::Snow)),
    ("yağmur ağla ağlı gözyaş damla ıslan rain tear. tears cry. crying cried weep lágrimas lluvia", Act::Wave, Some(Mood::Rain)),
    ("deniz dalga okyanus nehir ırmak boğul sea. ocean river wave drown swim sail water su. sular", Act::Wave, Some(Mood::Sea)),
    ("gece mehtap karanlı yıldız rüya uyku uyu. uyur night moon dark. darkness midnight star. stars starlight dream sleep noche luna", Act::Shine, Some(Mood::Stars)),
    ("güneş ışık ışığ ışıl parla parlı parıl aydınl altın sun. sunshine sunlight light. lights shine shining bright diamond gold golden sol.", Act::Shine, Some(Mood::Rays)),
    ("düştü düşer düşüyor düşerim yıkıl yıktı çöktü uçurum dibe fall. falls falling fell. drop drown", Act::Fall, None),
    ("uçuyor uçar uçup uçmak uçtu uçsun uçur kanat kuş. kuşlar yüksel gökyüz bulut fly. flying wings high. higher sky. skies rise. rising heaven", Act::Rise, Some(Mood::Stars)),
    ("kır. kırıl kırdı kırık kırg paramparça parçala parçam bölün break broke shatter crack pieces apart torn", Act::Break, None),
    ("titre kork deprem delir deli. çıldır shake shaking fear scared afraid trembl crazy insane", Act::Shake, None),
    ("gitti gider gidiyor gittin gidersen kaybol kayıp unut silin bitti sessiz elveda veda. yok. yalnız gone. leave leaving lost goodbye forget fade disappear silence alone", Act::Vanish, None),
    ("dans oyna döndü dönüyor müzik şarkı eğlen dance dancing music sing. singing song party groove", Act::Dance, None),
    ("koş. koştu koşu kaçtı kaçar kaçıyor kaçma hızl run. running fast. faster chase race", Act::Rush, None),
];
const BIG: &str = "büyü dünya koca. kocaman sonsuz bağır haykır çığlık herkes big. huge world forever everything infinite scream shout loud";

fn meaning(word: &str) -> (Act, Option<Mood>) {
    let w: String = word.to_lowercase().chars().filter(|c| c.is_alphabetic()).collect();
    let hit = |h: &str| h.strip_suffix('.').map_or_else(|| w.starts_with(h), |whole| w == whole);
    let any = |words: &str| words.split(' ').any(hit);
    HINTS.iter().find(|h| any(h.0)).map(|h| (h.1, h.2)).unwrap_or((if any(BIG) { Act::Grow } else { Act::Plain }, None))
}

// ---------- Cues ----------

struct Word {
    at: f64,
    /// When its last letter is reached.
    end: f64,
    text: String,
    /// Letters and where each starts; empty when no font here has them.
    letters: Vec<(Arc<Letter>, f32)>,
    wide: f32,
    act: Act,
}

/// What is on the page at one moment: a few words.
pub struct Cue {
    /// Shown a little before it is sung, so that it can be read ahead.
    from: f64,
    end: f64,
    words: Vec<Word>,
    mood: Option<Mood>,
    seed: u32,
}

/// Upper case the way the song's language does it: i is İ in Turkish, I elsewhere.
fn upper(s: &str, turkish: bool) -> String {
    let s = s.replace(['’', '‘', '`'], "'");
    if turkish { s.replace('i', "İ").to_uppercase() } else { s.to_uppercase() }
}

/// Slow enough (fonts are looked up and drawn) to be called off the main thread.
pub fn cues(l: &Lyrics) -> Vec<Cue> {
    let turkish = l.lang == "tr" || (l.lang.is_empty() && l.lines.iter().any(|l| l.text.contains(['ğ', 'ı', 'ş', 'İ', 'Ğ', 'Ş'])));
    let mut out: Vec<Cue> = vec![];
    for (n, line) in l.lines.iter().enumerate().filter(|(_, l)| l.at >= 0.0) {
        let (mut used, mut start) = (0, true);
        for (i, (at, w)) in line.words.iter().enumerate() {
            let text = upper(w, turkish);
            let square = text.chars().filter(|c| no_spaces(*c)).count();
            let len = text.chars().count() + square;
            // How long it is held: until the next word, but nobody holds a short one forever.
            let next = line.words.get(i + 1).map_or(line.end.unwrap_or(at + 1.0), |n| n.0);
            let end = next.clamp(at + 0.12, at + 0.5 + 0.22 * len as f64);
            if !start {
                // A breath between words is a good place to change the picture.
                let last = &out[out.len() - 1];
                start = used + 1 + len > 26 || last.words.len() == if square > 0 { 8 } else { 5 } || at - last.words[last.words.len() - 1].end > 1.2;
            }
            if start {
                (used, start) = (0, false);
                out.push(Cue { from: *at, end: 0.0, words: vec![], mood: None, seed: noise(n as u32, out.len() as u32) });
            }
            let cue = out.last_mut().expect("pushed above");
            let (act, mood) = meaning(w);
            cue.mood = cue.mood.or(mood);
            used += len + usize::from(used > 0);
            cue.words.push(Word { at: *at, end, text, letters: vec![], wide: 0.0, act });
            cue.end = end + 1.0;
        }
    }
    for i in 0..out.len() {
        let done = i.checked_sub(1).map_or(-9.0, |p| out[p].words.last().map_or(0.0, |w| w.end));
        let at = out[i].from;
        out[i].from = (at - 0.7).max(done + (at - done) * 0.35).min(at - 0.06).max(0.0);
        if i > 0 && out[i].from - out[i - 1].end < PAUSE {
            // Too short a break for the record: the words stay, the page is never empty.
            out[i - 1].end = out[i].from;
        }
    }
    dress(&mut out);
    out
}

/// Draw every letter that occurs, once.
fn dress(cues: &mut [Cue]) {
    // shortcut: letters are placed one by one, so scripts that join them (Arabic, Hindi) are
    // left to the terminal; use a shaping library if that is ever not enough.
    let joined = |c: char| ('\u{590}'..='\u{DFF}').contains(&c);
    let mut other: Option<FontArc> = None;
    let mut made: HashMap<char, Option<(Arc<Letter>, f32)>> = HashMap::new();
    for w in cues.iter_mut().flat_map(|c| &mut c.words) {
        let mut x = 0.0;
        let mut last = None;
        let letters: Option<Vec<_>> = w
            .text
            .chars()
            .map(|c| {
                let known = made.entry(c).or_insert_with(|| {
                    let has = |f: &FontArc| f.glyph_id(c).0 != 0;
                    if joined(c) {
                        return None;
                    }
                    if !has(&POSTER) && !other.as_ref().is_some_and(has) {
                        other = system_font(c).or(other.take());
                    }
                    let font = if has(&POSTER) { &*POSTER } else { other.as_ref().filter(|f| has(f))? };
                    let (l, wide) = Letter::new(c, font);
                    Some((Arc::new(l), wide))
                });
                let (l, wide) = known.clone()?;
                if let Some(p) = last.replace(c) {
                    x += POSTER.as_scaled(CAP * 1.2).kern(POSTER.glyph_id(p), POSTER.glyph_id(c));
                }
                x += wide;
                Some((l, (x - wide) / CAP))
            })
            .collect();
        w.letters = letters.unwrap_or_default();
        w.wide = x / CAP;
    }
}

pub fn at(cues: &[Cue], t: f64) -> Option<&Cue> {
    cues[..cues.partition_point(|c| c.from <= t)].last().filter(|c| t < c.end)
}

/// How much the record is on show (0 to 1) and, if words are coming, in how many seconds.
pub fn rest(cues: &[Cue], t: f64) -> (f32, Option<f64>) {
    let i = cues.partition_point(|c| c.from <= t);
    let from = i.checked_sub(1).map_or(-9.0, |i| cues[i].end);
    let to = cues.get(i).map(|c| c.from);
    let gap = to.unwrap_or(f64::MAX) - from.max(0.0);
    if gap < PAUSE || t < from {
        return (0.0, None);
    }
    (ease(((t - from) / 0.8).min(to.map_or(1.0, |to| (to - t) / 0.4)) as f32), to.map(|to| to - t))
}

/// Of a row, in capital heights.
fn width(words: &[Word]) -> f32 {
    words.iter().map(|w| w.wide + SPACE).sum::<f32>() - SPACE
}

impl Cue {
    /// The words as plain text, when they cannot be drawn.
    pub fn plain(&self) -> Option<String> {
        self.words.iter().any(|w| w.letters.is_empty()).then(|| self.words.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" "))
    }

    /// Is anything on the page moving at this second?
    fn busy(&self, t: f64) -> bool {
        self.mood.is_some() || t < self.from + COME + 0.1 || t > self.end - LEAVE - 0.05 || self.words.iter().any(|w| t > w.at - 0.05 && t < w.end + if w.act == Act::Plain { 0.35 } else { 2.0 })
    }

    /// Rows of words and their height, broken where the letters come out biggest in this
    /// window. Rows are blown up to the full width, like a poster; now and then all are of
    /// one size and stand on the left instead (the second value).
    fn plan(&self, w: f32, h: f32) -> (Vec<(&[Word], f32)>, bool) {
        let n = self.words.len();
        let mut best = (vec![], false);
        let mut most = -1.0;
        // Every bit is a break after that word; there are eight words at most.
        for breaks in 0..1u32 << n.saturating_sub(1) {
            let aside = breaks > 0 && self.seed.is_multiple_of(4);
            let mut rows: Vec<(&[Word], f32)> = vec![];
            let mut from = 0;
            for i in 1..=n {
                if i == n || breaks >> (i - 1) & 1 == 1 {
                    rows.push((&self.words[from..i], 0.0));
                    from = i;
                }
            }
            let widest = rows.iter().map(|r| width(r.0)).fold(0.1, f32::max);
            for r in &mut rows {
                r.1 = (w * 0.86 / if aside { widest } else { width(r.0).max(0.1) }).min(h * 0.44);
            }
            let shrink = (h * 0.92 / (rows.iter().map(|r| r.1).sum::<f32>() * LINE).max(1.0)).min(1.0);
            rows.iter_mut().for_each(|r| r.1 *= shrink);
            // Big letters, but none much smaller than the rest.
            let small = rows.iter().map(|r| r.1).fold(f32::MAX, f32::min);
            let score = small + 0.3 * rows.iter().map(|r| r.1).sum::<f32>() / rows.len().max(1) as f32;
            if score > most {
                (most, best) = (score, (rows, aside));
            }
        }
        best
    }

    fn draw(&self, c: &mut Canvas, t: f64, look: &Look, bass: f32) {
        let (w, h) = (c.w as f32, c.h as f32);
        let (rows, aside) = self.plan(w, h);
        let tall = rows.iter().map(|r| r.1).sum::<f32>() * LINE;
        let come = ease(((t - self.from) / COME) as f32);
        let gone = 1.0 - ease(((self.end - t) / LEAVE) as f32);
        let side = if self.seed % 2 == 0 { 1.0 } else { -1.0 };
        let mut y = (h - tall) / 2.0 + side * ((1.0 - come) * 0.05 - gone * 0.06) * h;
        let on = come * (1.0 - gone);
        // Most words just stand there: those are drawn once and kept until one of them
        // starts or stops moving.
        let mut places = vec![];
        for (words, cap) in rows {
            let mut x = if aside { w * 0.08 } else { (w - width(words) * cap) / 2.0 };
            for word in words {
                places.push((word, (x, y), cap, if on == 1.0 { word.still(t) } else { None }));
                x += (word.wide + SPACE) * cap;
            }
            y += cap * LINE;
        }
        let sign = places.iter().fold((self.from.to_bits(), 0u64), |s, p| (s.0, s.1 * 3 + p.3.map_or(0, |a| if a < 1.0 { 1 } else { 2 })));
        c.keep(sign, &places);
        for (word, at, cap, _) in places.iter().filter(|p| p.3.is_none()) {
            word.draw(c, *at, *cap, t, on, look, bass);
        }
    }
}

/// A word, where its top left corner is, how tall it is and, if it stands still, how bright.
type Place<'a> = (&'a Word, (f32, f32), f32, Option<f32>);

impl Word {
    /// How bright the word is if nothing about it moves now.
    fn still(&self, t: f64) -> Option<f32> {
        if t < self.at - 0.05 {
            return Some(GHOST);
        }
        (self.act == Act::Plain && t > self.end + 0.4).then_some(1.0)
    }

    /// `on`: how much of the page is here, 0 to 1. `corner`: top left.
    #[allow(clippy::too_many_arguments)]
    fn draw(&self, c: &mut Canvas, corner: (f32, f32), cap: f32, t: f64, on: f32, look: &Look, bass: f32) {
        let s = t as f32;
        let age = (t - self.at) as f32;
        let long = (self.end - self.at) as f32;
        let past = (t - self.end) as f32;
        // How far the voice is, in capital heights from the left; a little ahead of the
        // sound, because light is judged by when it arrives and sound by when it starts.
        let voice = ((age + 0.04) / long).clamp(0.0, 1.0) * (self.wide + 0.3) - 0.15;
        let live = if age < 0.0 { 0.0 } else { 1.0 - ease(past / 0.35) };
        let n = self.letters.len() as f32;
        // The colour of what was just sung.
        let warm = match self.act {
            Act::Burn => [255.0, 150.0, 50.0],
            Act::Freeze => [150.0, 215.0, 255.0],
            Act::Shine => [255.0, 235.0, 160.0],
            _ => look.accent,
        };
        let stay = matches!(self.act, Act::Burn | Act::Freeze);
        let mid = corner.0 + self.wide * cap / 2.0;
        let base = corner.1 + cap * (1.0 + ABOVE);
        if live > 0.05 {
            let strong = if self.act == Act::Shine { 0.55 + 0.25 * (s * 6.0).sin() } else { 0.34 };
            for (l, x) in &self.letters {
                let lit = ((voice - x) / 0.4).clamp(0.0, 1.0);
                c.glow(l, (corner.0 + x * cap, corner.1), cap / CAP, warm, strong * live * lit * on);
            }
        }
        for (i, (l, at)) in self.letters.iter().enumerate() {
            let i = i as f32;
            let seed = (i as u32) << 8 ^ self.at.to_bits() as u32;
            let (mut x, mut y, mut size) = (corner.0 + at * cap, corner.1, cap / CAP);
            let ghost = GHOST * on;
            // Seconds since the voice reached this letter.
            let mine = age - long * (at / self.wide.max(0.1));
            let mut a = on;
            if age >= 0.0 {
                // The voice lifts every letter a little as it passes.
                let near = 1.0 - ((voice - at - 0.2).abs() / 0.5).min(1.0);
                y -= cap * 0.05 * near * live;
                match self.act {
                    Act::Beat => {
                        let thump = |d: f32| (1.0 - ((s * 1.6 + d).fract() * 5.0).min(1.0)) * 0.05;
                        let k = 1.0 + (thump(0.0) + thump(0.7) + 0.05 * bass) * (1.0 - ease((past - 1.0) / 0.5));
                        size *= k;
                        x = mid + (x - mid) * k;
                        y = base + (y - base) * (1.0 + (k - 1.0) * 0.5);
                    }
                    Act::Grow => {
                        let k = 1.0 + 0.12 * ease(age / long.max(0.3));
                        size *= k;
                        x = mid + (x - mid) * k;
                        y = base - cap * 0.5 + (y - base + cap * 0.5) * k;
                    }
                    Act::Wave => y += cap * 0.06 * (s * 5.0 + i * 0.9).sin(),
                    Act::Dance => y -= cap * 0.1 * (s * 7.0 + i * 1.6).sin().max(0.0) * (0.4 + bass),
                    Act::Rise => {
                        let up = ease(mine / 1.4);
                        y -= cap * (0.16 * up + 0.03 * up * (s * 3.0 + i).sin());
                    }
                    Act::Fall => {
                        // Drops in and bounces once.
                        let p = (mine / 0.45).clamp(0.0, 1.0);
                        let q = if p < 0.6 { 1.0 - (p / 0.6).powi(2) } else { 0.16 * (1.0 - ((p - 0.8) / 0.2).powi(2)) };
                        y -= cap * 0.8 * q;
                        a *= (p * 5.0).min(1.0);
                    }
                    Act::Shake => {
                        let k = cap * 0.045 * (1.0 - ease((past - 0.5) / 0.4));
                        let step = (s * 18.0) as u32;
                        x += k * (chance(seed, step) * 2.0 - 1.0);
                        y += k * (chance(seed, step + 99) * 2.0 - 1.0);
                    }
                    Act::Rush => {
                        let far = 1.0 - ease(age / 0.25 + 0.2);
                        for k in 1..4 {
                            c.letter(l, (x - far * cap * (1.0 + 0.35 * k as f32), y), size, warm, Paint { a: a * far * 0.35 / k as f32, ..Paint::default() });
                        }
                        x -= far * cap;
                    }
                    _ => {}
                }
            }
            let paint = Paint { a, ghost, edge: corner.0 + voice * cap, soft: cap * 0.1, ..Paint::default() };
            let color = if stay { blend(warm, WHITE, 0.25) } else { blend(WHITE, warm, live) };
            // A shadow keeps white words readable on light covers.
            let whole = self.act != Act::Break || past < 0.0;
            c.letter(l, (x + cap * 0.035, y + cap * 0.05), size, [0.0; 3], Paint { a: if whole { a * 0.4 } else { 0.0 }, ghost: 0.0, ..paint });
            match self.act {
                Act::Break if past > 0.0 => {
                    // Cracks along a slanted line and the halves slide apart.
                    let off = cap * 0.045 * ease(past / 0.2) * if (i as u32).is_multiple_of(2) { 1.0 } else { -1.0 };
                    let cut = l.h as f32 * (0.42 + 0.2 * chance(seed, 3));
                    c.letter(l, (x - off, y - off.abs() * 0.4), size, color, Paint { bottom: cut, ..paint });
                    c.letter(l, (x + off, y + off.abs() * 0.6), size, color, Paint { top: cut, ..paint });
                }
                Act::Vanish => {
                    let rot = ease((past - 0.15 - 0.4 * i / n.max(1.0)) / 0.9) * 0.8;
                    c.letter(l, (x, y), size, color, Paint { holes: rot, ..paint });
                }
                Act::Burn => c.letter(l, (x, y), size, color, Paint { fire: Some(s), ..paint }),
                _ => c.letter(l, (x, y), size, color, paint),
            }
        }
    }
}

// ---------- Colours and sound ----------

/// Colours of a cover: four for the background, one for what should stand out.
#[derive(Clone)]
pub struct Look {
    back: [Rgb; 4],
    accent: Rgb,
}

impl Default for Look {
    fn default() -> Self {
        Look { back: [[150.0, 30.0, 60.0], [70.0, 30.0, 120.0], [30.0, 50.0, 130.0], [120.0, 40.0, 90.0]], accent: [255.0, 110.0, 130.0] }
    }
}

impl Look {
    pub fn new(cover: &RgbImage) -> Self {
        let mut bins: HashMap<[u8; 3], (f32, Rgb)> = HashMap::new();
        let sat = |c: &Rgb| c[0].max(c[1]).max(c[2]) - c[0].min(c[1]).min(c[2]);
        for p in cover.pixels() {
            let c = p.0.map(f32::from);
            let b = bins.entry(p.0.map(|v| v / 43)).or_insert((0.0, [0.0; 3]));
            b.0 += 1.0;
            (0..3).for_each(|i| b.1[i] += c[i]);
        }
        let mut all: Vec<(f32, Rgb)> = bins.into_values().map(|(n, c)| (n, c.map(|v| v / n))).collect();
        // Vivid colours count for more than their area.
        all.sort_by(|a, b| (b.0 * (30.0 + sat(&b.1))).total_cmp(&(a.0 * (30.0 + sat(&a.1)))).then(a.1[0].total_cmp(&b.1[0])));
        let far = |a: &Rgb, b: &Rgb| (0..3).map(|i| (a[i] - b[i]).abs()).sum::<f32>() > 70.0;
        let mut pick: Vec<Rgb> = vec![];
        for (_, c) in &all {
            if pick.len() < 4 && pick.iter().all(|p| far(p, c)) {
                pick.push(*c);
            }
        }
        let first = pick.first().copied().unwrap_or([90.0; 3]);
        while pick.len() < 4 {
            let k = 0.45 + 0.25 * pick.len() as f32;
            pick.push(first.map(|v| v * k));
        }
        let vivid = all.iter().take(12).map(|c| c.1).max_by(|a, b| sat(a).total_cmp(&sat(b))).unwrap_or(first);
        // Lift it until it reads as light on the dark background.
        let top = vivid.into_iter().fold(1.0, f32::max);
        let accent = vivid.map(|v| (v * 255.0 / top) * 0.55 + 255.0 * 0.45);
        // White words must stay readable on every one of these.
        let back = [0, 1, 2, 3].map(|i| {
            let c: Rgb = pick[i];
            let light = 0.3 * c[0] + 0.59 * c[1] + 0.11 * c[2];
            c.map(|v| v * (105.0 / light.max(1.0)).min(1.0))
        });
        Look { back, accent }
    }
}

/// How loud each band is right now compared to its recent best, 0 to 1.
#[derive(Clone, Default)]
struct Levels {
    best: [f32; BANDS],
    now: [f32; BANDS],
    /// How big the music is at the moment: verse or chorus.
    power: f32,
}

impl Levels {
    /// Levels in decibels, `dt` seconds after the last ones.
    fn hear(&mut self, db: [f32; BANDS], dt: f32) {
        let n = (dt * 30.0).clamp(0.0, 30.0); // tuned in thirtieths of a second
        for (i, db) in db.into_iter().enumerate() {
            let v = (db + 75.0).max(0.0); // below that it is silence
            self.best[i] = (self.best[i] - 0.02 * n).max(v).max(12.0);
            let v = (1.0 - (self.best[i] - v) / 22.0).clamp(0.0, 1.0) * (v / 20.0).min(1.0);
            // Quick up, slow down, so that it dances instead of flickering.
            self.now[i] = if v > self.now[i] { v + (self.now[i] - v) * 0.45f32.powf(n) } else { v.max(self.now[i] * 0.9f32.powf(n)) };
        }
        let all = self.now.iter().sum::<f32>() / BANDS as f32;
        self.power += (all - self.power) * (1.0 - 0.98f32.powf(n));
    }

    fn bass(&self) -> f32 {
        (self.now[0] + self.now[1]) / 2.0
    }
}

// ---------- The page ----------

/// How a letter is painted.
#[derive(Clone, Copy)]
struct Paint {
    a: f32,
    /// Strength of what the voice has not reached yet.
    ghost: f32,
    /// Where the voice is and how soft its edge.
    edge: f32,
    soft: f32,
    /// Rows of the letter's picture to draw.
    top: f32,
    bottom: f32,
    /// Share of the pixels that are missing.
    holes: f32,
    fire: Option<f32>,
}

impl Default for Paint {
    fn default() -> Self {
        Paint { a: 1.0, ghost: 0.0, edge: f32::MAX, soft: 1.0, top: 0.0, bottom: f32::MAX, holes: 0.0, fire: None }
    }
}

/// Dark and bright of a cell's dots.
type Ink = [[u8; 2]; 8];

/// 2 by 4 dots for every cell of the terminal. A cell nobody draws on stays the plain colour
/// of the background and costs nothing.
#[derive(Default)]
struct Canvas {
    w: usize,
    h: usize,
    back: Vec<Rgb>,
    px: Vec<Rgb>,
    used: Vec<bool>,
    /// Words that stand still, which they are, and the cells they cover.
    kept: Vec<(u32, Ink)>,
    sign: (u64, u64),
}

impl Canvas {
    /// Put the words that stand still on the page.
    fn keep(&mut self, sign: (u64, u64), places: &[Place]) {
        let cols = self.w / 2;
        if self.sign != sign {
            self.sign = sign;
            let mut cells: HashMap<u32, Ink> = HashMap::new();
            for (word, at, cap, bright) in places {
                let Some(bright) = bright else { continue };
                let size = cap / CAP;
                // A shadow keeps white words readable; words to come have none.
                for (side, a, off) in [(0, if *bright < 1.0 { 0.0 } else { 0.4 }, cap * 0.05), (1, *bright, 0.0)] {
                    for (l, x) in word.letters.iter().filter(|_| a > 0.0) {
                        l.each((at.0 + x * cap + off * 0.7, at.1 + off), size, (0.0, f32::MAX), (self.w, self.h), |x, y, _, _, ink| {
                            let dot = &mut cells.entry((y / 4 * cols + x / 2) as u32).or_default()[y % 4 * 2 + x % 2][side];
                            *dot = (*dot).max((ink * a * 255.0) as u8);
                        });
                    }
                }
            }
            self.kept = cells.into_iter().collect();
        }
        for n in 0..self.kept.len() {
            let (i, ink) = self.kept[n];
            let (cx, cy) = (i as usize % cols, i as usize / cols);
            self.cell(cx, cy);
            for (k, [dark, bright]) in ink.into_iter().enumerate() {
                let p = &mut self.px[(cy * 4 + k / 2) * self.w + cx * 2 + k % 2];
                let (d, b) = (1.0 - dark as f32 / 255.0, bright as f32 / 255.0);
                *p = p.map(|v| v * d + (255.0 - v * d) * b);
            }
        }
    }

    #[inline]
    fn cell(&mut self, cx: usize, cy: usize) {
        let i = cy * (self.w / 2) + cx;
        if !self.used[i] {
            self.used[i] = true;
            for y in cy * 4..cy * 4 + 4 {
                self.px[y * self.w + cx * 2] = self.back[i];
                self.px[y * self.w + cx * 2 + 1] = self.back[i];
            }
        }
    }

    #[inline]
    fn mix(&mut self, x: i32, y: i32, c: Rgb, a: f32) {
        if x >= 0 && y >= 0 && (x as usize) < self.w && (y as usize) < self.h && a > 0.004 {
            let (x, y) = (x as usize, y as usize);
            self.cell(x / 2, y / 4);
            let p = &mut self.px[y * self.w + x];
            *p = blend(*p, c, a.min(1.0));
        }
    }

    fn letter(&mut self, l: &Letter, at: (f32, f32), size: f32, c: Rgb, p: Paint) {
        l.each(at, size, (p.top, p.bottom), (self.w, self.h), |x, y, sx, sy, ink| {
            let sung = ((p.edge - x as f32) / p.soft + 0.5).clamp(0.0, 1.0);
            let mut a = ink * (p.ghost + (p.a - p.ghost) * sung);
            if p.holes > 0.0 && chance(x as u32, y as u32 ^ 0x5bd1) < p.holes {
                a *= 0.15;
            }
            let mut color = if sung < 1.0 { blend(WHITE, c, sung) } else { c };
            if let Some(t) = p.fire {
                // Yellow at the foot, red on top, licking upwards.
                let lick = (sx * 0.09 + t * 5.0 + (sy * 0.05 + t * 7.0).sin()).sin() * 0.18;
                let k = (sy / l.h as f32 + lick).clamp(0.0, 1.0);
                color = blend(color, blend([255.0, 70.0, 20.0], [255.0, 225.0, 120.0], k), 0.85 * sung);
            }
            self.mix(x as i32, y as i32, color, a);
        });
    }

    /// Light around a letter, worked out once per cell.
    fn glow(&mut self, l: &Letter, at: (f32, f32), size: f32, c: Rgb, a: f32) {
        if a < 0.02 {
            return;
        }
        let r = CAP * 0.42;
        let fit = |v: f32, by: f32, max: usize| ((v / by).max(0.0) as usize).min(max);
        let (cols, rows) = (self.w / 2, self.h / 4);
        for cy in fit(at.1 - r * size, 4.0, rows)..fit(at.1 + (l.h as f32 + r) * size + 4.0, 4.0, rows) {
            for cx in fit(at.0 - r * size, 2.0, cols)..fit(at.0 + (l.w as f32 + r) * size + 2.0, 2.0, cols) {
                let (sx, sy) = (((cx * 2 + 1) as f32 - at.0) / size, ((cy * 4 + 2) as f32 - at.1) / size);
                let k = (l.mean(sx - r, sy - r, sx + r, sy + r) + l.mean(sx - r / 2.0, sy - r / 2.0, sx + r / 2.0, sy + r / 2.0)) * a * 0.55;
                if k > 0.01 {
                    self.cell(cx, cy);
                    for y in cy * 4..cy * 4 + 4 {
                        for x in cx * 2..cx * 2 + 2 {
                            let p = &mut self.px[y * self.w + x];
                            *p = blend(*p, c, k.min(1.0));
                        }
                    }
                }
            }
        }
    }

    fn dot(&mut self, x: f32, y: f32, r: f32, c: Rgb, a: f32) {
        for j in (y - r - 1.0) as i32..=(y + r + 1.0) as i32 {
            for i in (x - r - 1.0) as i32..=(x + r + 1.0) as i32 {
                let d = ((i as f32 + 0.5 - x).powi(2) + (j as f32 + 0.5 - y).powi(2)).sqrt();
                self.mix(i, j, c, a * (r + 0.5 - d).clamp(0.0, 1.0));
            }
        }
    }

    /// Put the page on the screen: every cell shows two colours, split by brightness.
    fn show(&self, buf: &mut Buffer, r: Rect, coarse: bool) {
        const GRAIN: [[f32; 4]; 4] = [[0.0, 2.0, 0.5, 2.5], [3.0, 1.0, 3.5, 1.5], [0.75, 2.75, 0.25, 2.25], [3.75, 1.75, 3.25, 1.25]];
        let cols = self.w / 2;
        for cy in 0..self.h / 4 {
            for cx in 0..cols {
                let i = cy * cols + cx;
                let cell = &mut buf[(r.x + cx as u16, r.y + cy as u16)];
                let g = GRAIN[cy % 4][cx % 4];
                if !self.used[i] {
                    cell.set_char(' ').set_fg(Color::Reset).set_bg(color(self.back[i], g));
                    continue;
                }
                let dots: [Rgb; 8] = std::array::from_fn(|k| self.px[(cy * 4 + k / 2) * self.w + cx * 2 + k % 2]);
                fit(cell, &dots, coarse, g);
            }
        }
    }
}

/// Steps of 4 with a fixed grain `g`: no visible bands, and a slow background does not make
/// the terminal repaint every cell.
fn color(c: Rgb, g: f32) -> Color {
    let [r, g, b] = c.map(|v| ((v.max(0.0) + g) as u16 / 4 * 4).min(255) as u8);
    Color::Rgb(r, g, b)
}

/// The character and the two colours that come closest to these 2 by 4 dots.
pub fn fit(cell: &mut Cell, dots: &[Rgb; 8], coarse: bool, g: f32) {
    let l = dots.map(|d| light(&d));
    let (low, high) = l.iter().fold((f32::MAX, 0f32), |(a, b), v| (a.min(*v), b.max(*v)));
    if high - low < 14.0 {
        let sum = dots.iter().fold([0.0; 3], |s, d| [0, 1, 2].map(|i| s[i] + d[i] / 8.0));
        cell.set_char(' ').set_fg(Color::Reset).set_bg(color(sum, g));
        return;
    }
    let split = (low + high) / 2.0;
    let mut mask = 0;
    for k in 0..8 {
        // Coarse: the upper and the lower four dots each count as two.
        let v = if coarse { (l[k] + l[k ^ 2]) / 2.0 } else { l[k] };
        mask |= usize::from(v > split) << k;
    }
    let mean = |on: bool| {
        let (mut n, mut s) = (0.0, [0.0; 3]);
        for (_, d) in dots.iter().enumerate().filter(|(k, _)| (mask >> k & 1 == 1) == on) {
            n += 1.0;
            (0..3).for_each(|i| s[i] += d[i]);
        }
        s.map(|v| v / f32::max(n, 1.0))
    };
    let sign = if coarse { QUADRANTS[(mask & 3) | (mask >> 4 & 3) << 2] } else { OCTANTS[mask] };
    cell.set_char(sign).set_fg(color(mean(true), 2.0)).set_bg(color(mean(false), 2.0));
}

/// Everything about the page that lasts longer than one picture.
#[derive(Default)]
pub struct Stage {
    /// How long the picture just drawn stays good.
    pub pause: Duration,
    /// Address of the cover the colours were taken from.
    art: String,
    look: Look,
    old: Look,
    turned: f64,
    sound: Levels,
    last: f64,
    clock: f64,
    canvas: Canvas,
    drawn: f64,
    /// Distance and direction from the middle of the record.
    polar: Vec<(f32, f32)>,
    size: (usize, usize),
}

impl Stage {
    /// Middle and radius of the record.
    fn record(&self) -> (f32, f32, f32) {
        let (w, h) = (self.canvas.w as f32, self.canvas.h as f32);
        (w / 2.0, h * 0.42, h.min(w) * 0.23)
    }

    /// `t`: second of the song. `db`: levels at that second.
    #[allow(clippy::too_many_arguments)]
    pub fn draw(&mut self, buf: &mut Buffer, r: Rect, t: f64, cues: &[Cue], db: Option<[f32; BANDS]>, cover: Option<&RgbImage>, art: &str, coarse: bool) {
        let r = r.intersection(buf.area);
        let (w, h) = (r.width as usize * 2, r.height as usize * 4);
        // Own clock, so that the background does not jump when the song does.
        let dt = (t - self.last).clamp(0.0, 0.5);
        self.last = t;
        self.clock += dt;
        self.sound.hear(db.unwrap_or([-120.0; BANDS]), dt as f32);
        if self.art != art
            && let Some(img) = cover
        {
            self.old = std::mem::replace(&mut self.look, Look::new(img));
            self.art = art.into();
            self.turned = self.clock;
        }
        if (self.canvas.w, self.canvas.h) != (w, h) {
            self.canvas = Canvas { w, h, back: vec![[0.0; 3]; w * h / 8], px: vec![[0.0; 3]; w * h], used: vec![false; w * h / 8], kept: vec![], sign: (0, 0) };
            self.drawn = -9.0;
        }
        let turn = ease(((self.clock - self.turned) / 1.2) as f32);
        // Six steps a second are enough for clouds.
        if self.clock - self.drawn > 0.16 || turn < 1.0 {
            self.drawn = self.clock;
            self.background(turn);
        }
        self.canvas.used.fill(false);
        let s = self.clock as f32;
        let (show, coming) = rest(cues, t);
        let mut busy = false;
        if show > 0.0 {
            busy = true;
            self.spin(s, show, cover);
        }
        let c = &mut self.canvas;
        let (fw, fh) = (w as f32, h as f32);
        // Three dots fill up while the next words are on their way.
        if let Some(left) = coming.filter(|l| *l < 4.0 && t > 0.5) {
            for i in 0..3 {
                let on = ((4.0 - left as f32) - i as f32).clamp(0.0, 1.0);
                c.dot(fw / 2.0 + (i as f32 - 1.0) * fh * 0.08, fh * 0.94, fh * 0.014 * (1.0 + 0.4 * on), WHITE, (0.25 + 0.75 * on) * (left as f32 / 0.4).min(1.0));
            }
        }
        let bass = self.sound.bass();
        let cue = at(cues, t);
        if let Some(cue) = cue {
            if let Some(m) = cue.mood {
                drift(c, m, s, ((t - cue.from) * 2.0).min((cue.end - t) * 4.0).clamp(0.0, 1.0) as f32, &self.look);
            }
            cue.draw(c, t, &self.look, bass);
            busy |= cue.busy(t);
        }
        self.canvas.show(buf, r, coarse);
        // Nothing moves: sleep until the next word, or until the clouds take a step.
        let next = cue.and_then(|c| c.words.iter().map(|w| w.at - 0.05).find(|a| *a > t)).unwrap_or(f64::MAX).min(cue.map_or(f64::MAX, |c| c.end - LEAVE - 0.05));
        let still = if show > 0.0 { 0.05 } else { (next - t).clamp(0.033, 0.17) };
        self.pause = Duration::from_secs_f64(if busy && show == 0.0 { 0.033 } else { still });
    }

    /// Four slow clouds of colour, drifting on paths that never line up. Louder is brighter.
    fn background(&mut self, turn: f32) {
        let s = self.clock as f32;
        let c = &mut self.canvas;
        let (cols, rows) = (c.w / 2, c.h / 4);
        let spots: [(f32, f32, Rgb); 4] = std::array::from_fn(|i| {
            let k = i as f32;
            (0.5 + 0.48 * (s * (0.10 + 0.03 * k) + k * 1.9).sin(), 0.5 + 0.48 * (s * (0.09 + 0.035 * k) + k * 2.7).cos(), blend(self.old.back[i], self.look.back[i], turn))
        });
        let power = 0.62 + 0.38 * self.sound.power;
        for y in 0..rows {
            for x in 0..cols {
                let (u, v) = ((x as f32 + 0.5) / cols as f32, (y as f32 + 0.5) / rows as f32);
                let mut sum = [0.0; 3];
                let mut all = 0.12;
                for (a, b, col) in &spots {
                    let k = (-((u - a).powi(2) + (v - b).powi(2)) * 5.0).exp();
                    (0..3).for_each(|i| sum[i] += col[i] * k);
                    all += k;
                }
                let edge = 1.0 - 0.8 * ((u - 0.5).powi(2) + (v - 0.5).powi(2));
                c.back[y * cols + x] = sum.map(|v| v / all * edge * power);
            }
        }
    }

    /// The cover as a record, with rays as long as the music is loud.
    fn spin(&mut self, s: f32, show: f32, cover: Option<&RgbImage>) {
        use std::f32::consts::PI;
        const RAYS: f32 = 30.0;
        let (cx, cy, full) = self.record();
        let reach = full * 0.62;
        let box_ = (full * 1.07 + reach + 2.0).ceil() as i32;
        let side = (box_ * 2) as usize;
        if self.size != (self.canvas.w, self.canvas.h) {
            // Directions are dear to work out and never change.
            self.size = (self.canvas.w, self.canvas.h);
            self.polar = (0..side * side)
                .map(|i| {
                    let (dx, dy) = ((i % side) as f32 + 0.5 - box_ as f32, (i / side) as f32 + 0.5 - box_ as f32);
                    ((dx * dx + dy * dy).sqrt(), dx.atan2(-dy).abs() / PI)
                })
                .collect();
        }
        let r = full * (0.8 + 0.2 * show) * (1.0 + 0.06 * self.sound.bass());
        let (sin, cos) = (s * 0.6).sin_cos();
        // Neighbours pull each other along and nobody drops to nothing: the ring stays a ring.
        let now = |i: usize| self.sound.now[i.min(BANDS - 1)];
        let soft: [f32; BANDS] = std::array::from_fn(|i| 0.14 + 0.86 * (0.5 * now(i) + 0.25 * (now(i.saturating_sub(1)) + now(i + 1))));
        let accent = self.look.accent;
        let c = &mut self.canvas;
        for (i, (d, turn)) in self.polar.iter().enumerate() {
            let (dx, dy) = ((i % side) as i32 - box_, (i / side) as i32 - box_);
            let (x, y) = (cx as i32 + dx, cy as i32 + dy);
            if *d > r + reach + 1.0 {
                continue;
            }
            if *d > r {
                // Low notes on top, high ones below, the same on both sides.
                let ray = (turn * RAYS).floor();
                let at = ray / RAYS * (BANDS - 1) as f32;
                let k = (at as usize).min(BANDS - 2);
                let loud = soft[k] + (soft[k + 1] - soft[k]) * (at - k as f32);
                let long = r * 1.07 + loud.powf(1.4) * reach;
                let gap = (turn * RAYS - ray - 0.5).abs() * PI * d / RAYS; // dots from the ray's middle
                let thick = (PI * d / RAYS * 0.3).max(0.5);
                if *d > r * 1.05 {
                    c.mix(x, y, accent, (long - d + 0.5).clamp(0.0, 1.0) * (thick - gap + 0.5).clamp(0.0, 1.0) * show * 0.92);
                }
                continue;
            }
            // The cover is the label; black vinyl with a few grooves runs around it, and
            // the light of the room lies still on it while it turns.
            let label = r * 0.84;
            let (fx, fy) = (dx as f32 + 0.5, dy as f32 + 0.5);
            let color = match cover {
                Some(img) if *d < label => {
                    let (u, v) = ((fx * cos + fy * sin) / label, (fy * cos - fx * sin) / label);
                    let at = |k: f32, n: u32| (((k + 1.0) / 2.0 * n as f32) as u32).min(n - 1);
                    img.get_pixel(at(u, img.width()), at(v, img.height())).0.map(f32::from)
                }
                _ => {
                    let shine = ((turn * 2.0 * PI + 0.7).cos().max(0.0)).powi(6) * 34.0;
                    [18.0 + 7.0 * (d * 1.6).sin() + shine; 3]
                }
            };
            c.mix(x, y, color, (r - d + 0.5).clamp(0.0, 1.0) * show);
            c.mix(x, y, [12.0; 3], (r * 0.1 - d + 0.5).clamp(0.0, 1.0) * show);
        }
    }
}

fn drift(c: &mut Canvas, m: Mood, s: f32, a: f32, look: &Look) {
    const HEART: [&str; 6] = [".##.##.", "#######", "#######", ".#####.", "..###..", "...#..."];
    let (w, h) = (c.w as f32, c.h as f32);
    let many = (c.w * c.h) as f32;
    let count = match m {
        Mood::Hearts => many / 3200.0,
        Mood::Sea => 0.0,
        Mood::Rays => 7.0,
        _ => many / 520.0,
    };
    for i in 0..count as u32 {
        let r = |k: u32| chance(i, k);
        let speed = 0.5 + r(1);
        match m {
            Mood::Stars => {
                let blink = (s * (1.0 + 2.0 * r(3)) + r(4) * 7.0).sin() * 0.5 + 0.5;
                let (x, y) = ((r(1) * w) as i32, (r(2) * h) as i32);
                let c1 = [255.0, 250.0, 225.0];
                c.mix(x, y, c1, a * blink * 0.95);
                if r(5) > 0.8 {
                    // The bright ones have four points.
                    for (dx, dy) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                        c.mix(x + dx, y + dy, c1, a * blink * blink * 0.5);
                    }
                }
            }
            Mood::Rain => {
                let y = ((r(2) + s * speed * 0.9) % 1.0) * (h + 12.0);
                for k in 0..7 {
                    c.mix((r(3) * w * 1.1 - (y - k as f32) * 0.12) as i32, y as i32 - k, [170.0, 205.0, 255.0], a * 0.55 * (1.0 - k as f32 / 7.0));
                }
            }
            Mood::Snow => {
                let y = ((r(2) + s * speed * 0.10) % 1.0) * (h + 4.0);
                let x = r(3) * w + (s * speed + r(4) * 7.0).sin() * 5.0;
                c.dot(x, y, 0.4 + 0.9 * r(5), [235.0, 245.0, 255.0], a * 0.75);
            }
            Mood::Embers => {
                let y = h - ((r(2) + s * speed * 0.22) % 1.0) * h;
                let x = r(3) * w + (s * speed * 1.5 + r(4) * 7.0).sin() * 5.0;
                c.dot(x, y, 0.3 + 0.7 * r(6) * y / h, [255.0, 110.0 + 100.0 * r(5), 40.0], a * 0.95 * (y / h));
            }
            Mood::Hearts => {
                let y = h - ((r(2) + s * speed * 0.10) % 1.0) * (h + 12.0);
                let x = r(3) * w + (s * speed + r(4) * 7.0).sin() * 5.0;
                for (j, row) in HEART.iter().enumerate() {
                    for (k, _) in row.bytes().enumerate().filter(|b| b.1 == b'#') {
                        c.mix(x as i32 + k as i32, y as i32 + j as i32, look.accent, a * 0.5);
                    }
                }
            }
            Mood::Rays => {
                // Slanted beams from the upper left, breathing one after another.
                let from = w * (0.05 + 0.16 * i as f32 + 0.02 * (s * 0.3 + i as f32).sin());
                let k = a * 0.13 * (0.5 + 0.5 * (s * 0.8 + i as f32 * 1.7).sin());
                for cy in 0..c.h / 4 {
                    let y = cy as f32 * 4.0;
                    let x = from + y * 0.6 - h * 0.2;
                    let half = 2.0 + y * 0.05;
                    for px in ((x - half) as i32)..((x + half) as i32) {
                        for j in 0..4 {
                            c.mix(px, y as i32 + j, [255.0, 236.0, 170.0], k * (1.0 - y / h * 0.6));
                        }
                    }
                }
            }
            Mood::Sea => {}
        }
    }
    if m == Mood::Sea {
        // Three crests roll along the lower edge.
        for x in 0..c.w as i32 {
            for (k, (y0, col)) in [(0.78, [60.0, 120.0, 190.0]), (0.85, [80.0, 155.0, 215.0]), (0.92, [130.0, 195.0, 240.0])].into_iter().enumerate() {
                let f = k as f32;
                let y = h * y0 + h * 0.022 * ((x as f32 * 0.045 + s * (1.1 + 0.3 * f) + f * 2.0).sin() + 0.5 * (x as f32 * 0.11 - s * 1.7 + f).sin());
                c.mix(x, y as i32, col, a * 0.8);
                for j in y as i32 + 1..c.h as i32 {
                    c.mix(x, j, col, a * 0.16);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lyrics::Line;

    /// (start, word) with every line's end a second after its last word.
    fn lyrics(lang: &str, lines: &[&[(f64, &str)]]) -> Lyrics {
        let line = |l: &&[(f64, &str)]| Line { at: l[0].0, end: l.last().map(|w| w.0 + 1.0), text: l.iter().map(|w| w.1).collect::<Vec<_>>().join(" "), words: l.iter().map(|w| (w.0, w.1.to_string())).collect() };
        Lyrics { lang: lang.into(), lines: lines.iter().map(line).collect(), ..Default::default() }
    }

    #[test]
    fn splits_lines_into_small_pictures_in_order() {
        let c = cues(&lyrics("tr", &[&[(10.0, "sen"), (10.4, "hiç"), (10.8, "böyle"), (11.2, "sevdin"), (11.8, "mi,"), (12.2, "sen"), (12.6, "hiç")], &[(16.0, "ışığı"), (16.6, "söndür")]]));
        let text: Vec<&str> = c.iter().flat_map(|c| &c.words).map(|w| w.text.as_str()).collect();
        assert_eq!(text.join(" "), "SEN HİÇ BÖYLE SEVDİN Mİ, SEN HİÇ IŞIĞI SÖNDÜR");
        assert!(c.iter().all(|c| c.words.len() <= 5));
        // Words are on the page before they are sung, and pages never overlap.
        assert!(c.iter().all(|c| c.from < c.words[0].at));
        assert!(c.windows(2).all(|w| w[0].end <= w[1].from && w[0].words.last().unwrap().at < w[1].from));
        assert!(c.iter().any(|c| c.mood == Some(Mood::Hearts)));
        // The bundled font has every Turkish letter.
        assert!("ABCÇDEFGĞHIİJKLMNOÖPRSŞTUÜVYZÂÎÛQWX0123456789.,!?'-\"()&".chars().all(|c| POSTER.glyph_id(c).0 != 0));
    }

    #[test]
    fn rows_fit_the_window_whatever_its_shape() {
        let c = &cues(&lyrics("en", &[&[(1.0, "never"), (1.3, "gonna"), (1.6, "give"), (1.9, "you"), (2.2, "up")]]))[0];
        for (w, h) in [(400.0, 160.0), (160.0, 160.0), (60.0, 300.0)] {
            let rows = c.plan(w, h).0;
            assert_eq!(rows.iter().map(|r| r.0.len()).sum::<usize>(), 5);
            assert!(rows.iter().all(|r| width(r.0) * r.1 < w) && rows.iter().map(|r| r.1).sum::<f32>() * LINE < h);
        }
        assert!(c.plan(400.0, 160.0).0.len() < c.plan(60.0, 300.0).0.len());
    }

    #[test]
    fn words_mean_what_they_say() {
        assert_eq!(meaning("Yağmurlar"), (Act::Wave, Some(Mood::Rain)));
        assert_eq!(meaning("falling,"), (Act::Fall, None));
        assert_eq!(meaning("kırıldı").0, Act::Break);
        // Look alike, mean something else.
        for w in ["yanımda", "karar", "düşünce", "kırmızı", "hotel", "kaç", "suç"] {
            assert_eq!(meaning(w), (Act::Plain, None), "{w}");
        }
    }

    #[test]
    fn the_record_shows_when_nobody_sings() {
        assert_eq!(rest(&[], 5.0), (1.0, None));
        let c = cues(&lyrics("en", &[&[(10.0, "one"), (10.5, "two")], &[(13.0, "three")], &[(30.0, "four")]]));
        assert_eq!(rest(&c, 5.0).0, 1.0);
        assert!((rest(&c, 5.0).1.unwrap() - 4.3).abs() < 0.01);
        assert!(rest(&c, 11.9).0 == 0.0 && at(&c, 11.9).is_some()); // too short a break: words stay
        assert_eq!(rest(&c, 22.0).0, 1.0);
        assert!(rest(&c, 29.2).0 < 0.3);
        assert_eq!(rest(&c, 60.0), (1.0, None));
    }

    #[test]
    fn every_moment_draws_at_any_size() {
        let all = "aşk ateş kar yağmur deniz gece güneş düştü uçuyor kırıldı titre unut dans koştu dünya supercalifragilisticexpialidocious";
        let words: Vec<(f64, &str)> = all.split(' ').enumerate().map(|(i, w)| (4.0 + i as f64 * 0.7, w)).collect();
        let c = cues(&lyrics("", &[&words]));
        let cover = RgbImage::from_fn(96, 96, |x, y| image::Rgb([x as u8 * 2, 40, y as u8 * 2]));
        for (w, h) in [(0, 0), (1, 1), (4, 20), (50, 15)] {
            let area = Rect::new(0, 0, w, h);
            for coarse in [false, true] {
                let (mut s, mut b) = (Stage::default(), Buffer::empty(area));
                for i in 0..120 {
                    s.draw(&mut b, area, i as f64 * 0.17, &c, Some([-20.0; BANDS]), Some(&cover), "x", coarse);
                    assert!(s.canvas.px.iter().flatten().all(|v| v.is_finite() && *v >= -0.5 && *v <= 256.0));
                    assert!(s.pause >= Duration::from_millis(30) && s.pause <= Duration::from_millis(200));
                }
            }
        }
    }

    #[test]
    fn a_sung_word_is_bright_and_an_unsung_one_is_not() {
        let c = cues(&lyrics("en", &[&[(5.0, "hello")]]));
        let area = Rect::new(0, 0, 60, 16);
        let (mut s, mut b) = (Stage::default(), Buffer::empty(area));
        let mut peak = |t| {
            s.draw(&mut b, area, t, &c, None, None, "", false);
            s.canvas.used.iter().enumerate().filter(|u| *u.1).map(|(i, _)| light(&s.canvas.px[(i / 60 * 4 + 1) * 120 + i % 60 * 2])).fold(0.0, f32::max)
        };
        let before = peak(4.9);
        assert!(before > 60.0 && before < 170.0, "{before}");
        assert!(peak(6.5) > 230.0);
    }

    /// Time per picture: cargo test --profile quick speed -- --ignored --nocapture
    #[test]
    #[ignore]
    fn speed() {
        use ratatui::backend::{Backend, CrosstermBackend};
        let area = Rect::new(0, 0, 169, 38);
        let cover = RgbImage::from_fn(128, 128, |x, y| image::Rgb([x as u8, y as u8, 90]));
        for (name, line) in [("record", ""), ("plain words", "never gonna give you up"), ("hearts", "seni çok seviyorum"), ("rays", "güneş parlıyor")] {
            let words: Vec<(f64, &str)> = line.split(' ').filter(|w| !w.is_empty()).enumerate().map(|(i, w)| (1.0 + i as f64 * 0.4, w)).collect();
            let c = if words.is_empty() { vec![] } else { cues(&lyrics("tr", &[&words])) };
            let (mut s, mut old, mut new) = (Stage::default(), Buffer::empty(area), Buffer::empty(area));
            let (mut draw, mut diff, mut write, mut cells, mut out) = (0.0, 0.0, 0.0, 0, vec![]);
            let n = 60;
            for i in 0..n {
                let from = std::time::Instant::now();
                new.reset();
                s.draw(&mut new, area, 1.0 + i as f64 / 30.0, &c, Some([-20.0 - (i % 9) as f32; BANDS]), Some(&cover), "x", false);
                let a = from.elapsed();
                let d = old.diff(&new);
                let b = from.elapsed();
                CrosstermBackend::new(&mut out).draw(d.iter().map(|(x, y, c)| (*x, *y, *c))).unwrap();
                draw += a.as_secs_f64();
                diff += (b - a).as_secs_f64();
                write += (from.elapsed() - b).as_secs_f64();
                cells += d.len();
                std::mem::swap(&mut old, &mut new);
            }
            let ms = |t: f64| t * 1000.0 / n as f64;
            println!("{name:12} draw {:.2} ms, diff {:.2} ms, write {:.2} ms, {} cells, {} KB", ms(draw), ms(diff), ms(write), cells / n, out.len() / n / 1024);
        }
    }

    /// Look at every effect: cargo test pictures -- --ignored, then see target/pictures.
    #[test]
    #[ignore]
    fn pictures() {
        let words = "ateşler yandı|kar yağıyor|yağmurda ağladım|deniz dalgalı|gece yıldızlar|güneş parlıyor|düştü yere|uçuyor kuşlar|kırıldı kalbim|titriyor ellerim|unut gitti|dans ediyor|koştu sana|kocaman dünya|seni seviyorum|never gonna give you up";
        let cover = RgbImage::from_fn(96, 96, |x, y| image::Rgb([200 - x as u8, 60 + y as u8, 90 + (x + y) as u8 / 2]));
        let area = Rect::new(0, 0, 100, 26);
        std::fs::create_dir_all("target/pictures").unwrap();
        for (n, line) in words.split('|').enumerate() {
            let words: Vec<(f64, &str)> = line.split(' ').enumerate().map(|(i, w)| (1.0 + i as f64 * 0.7, w)).collect();
            let c = cues(&lyrics("tr", &[&words]));
            for (k, at) in [1.35, 1.9, 2.6].into_iter().enumerate() {
                let (mut s, mut b) = (Stage::default(), Buffer::empty(area));
                (0..=30).for_each(|i| s.draw(&mut b, area, at - 1.0 + i as f64 / 30.0, &c, Some([-20.0; BANDS]), Some(&cover), "x", false));
                let rgb = |c: Color| if let Color::Rgb(r, g, b) = c { image::Rgb([r, g, b]) } else { image::Rgb([0; 3]) };
                let img = RgbImage::from_fn(200 * 3, 26 * 4 * 3, |x, y| {
                    let (x, y) = (x / 3, y / 3);
                    let cell = &b[((x / 2) as u16, (y / 4) as u16)];
                    let mask = OCTANTS.iter().position(|o| cell.symbol().starts_with(*o)).unwrap_or(0);
                    rgb(if mask >> (y % 4 * 2 + x % 2) & 1 == 1 { cell.fg } else { cell.bg })
                });
                img.save(format!("target/pictures/{}.png", n * 3 + k)).unwrap();
            }
        }
    }

    #[test]
    fn background_never_drowns_white_words() {
        let look = Look::new(&RgbImage::from_pixel(8, 8, image::Rgb([255, 255, 255])));
        assert!(look.back.iter().flatten().all(|v| *v <= 106.0));
    }

    #[test]
    fn loud_bands_rise_and_fall() {
        let mut l = Levels::default();
        l.hear([-20.0, -100.0, -20.0, -20.0, -20.0, -20.0, -20.0, -20.0], 0.033);
        assert!(l.now[0] > 0.5 && l.now[1] == 0.0);
        l.hear([-100.0; BANDS], 1.0);
        assert!(l.now[0] < 0.05);
    }
}
