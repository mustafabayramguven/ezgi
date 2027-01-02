//! The moving "now playing" page: poster-sized words, hollow until they are sung, that move the
//! way their meaning does. They stand on colours taken from the cover, on a strip that follows
//! the voice, or on a page that is all one colour; a drawing goes with some of them. Without
//! words the cover spins like a record and its rays follow the music.
//!
//! It has to cost next to nothing: only cells something was drawn on are worked out, the
//! background moves in slow steps, and the page says itself when it will look different next.
use crate::ear::BANDS;
use crate::feel::{Kind, Motion};
use crate::icons::{Icon, NAMES};
use crate::lyrics::{Lyrics, no_spaces};
use crate::phrase::{PLAIN, TORN, tie, tie_romaji};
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

mod fx;
use fx::Fx;

pub type Rgb = [f32; 3];
/// Height of a capital letter in the stored letter pictures.
const CAP: f32 = 64.0;
/// Room above (İ, Ğ) and below (Ş, Ç) the capitals, in capital heights.
const ABOVE: f32 = 0.32;
const BELOW: f32 = 0.28;
const LINE: f32 = 1.34;
/// The same for rows on strips, which need room for the strip.
const STRIP: f32 = 1.62;
const SPACE: f32 = 0.24;
/// Seconds between two pages of one colour, so that they stay special and never flicker.
const RARE: f64 = 10.0;
/// The same when a line is sung again at once and wants to be louder.
const AGAIN: f64 = 5.0;
/// A page has room for this many letters, and for a few more if only that keeps a phrase whole.
const FULL: usize = 26;
const CRAMMED: usize = 33;
/// A pause this long brings the record back.
const PAUSE: f64 = 3.0;
const WHITE: Rgb = [255.0; 3];
const PAPER: Rgb = [244.0, 241.0, 236.0];
/// Strength of words that are still to come, filled and as an outline.
const GHOST: f32 = 0.42;
const LINED: f32 = 0.66;
/// Where the second plate lies, in capital heights.
const SHADE: (f32, f32) = (0.055, 0.075);
/// Letters smaller than this (in dots) have no room for an outline.
const HOLLOW: f32 = 20.0;

/// Signs that letters pass through: two for bits, the others for secrets.
static SIGNS: LazyLock<Vec<(Letter, f32)>> = LazyLock::new(|| "01#%&$?*+<>/X8".chars().map(|c| Letter::new(c, &POSTER)).collect());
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
    /// First row with ink and the one after the last.
    inked: (f32, f32),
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
        let full = |y: &usize| px[y * w..(y + 1) * w].iter().any(|v| *v > 0);
        let inked = ((0..h).find(full).unwrap_or(0) as f32, (0..h).rfind(full).map_or(0, |y| y + 1) as f32);
        (Letter { w, h, sums, inked }, wide)
    }

    /// Mean coverage of a box, 0 to 1.
    fn mean(&self, x0: f32, y0: f32, x1: f32, y1: f32) -> f32 {
        let fit = |v: f32, max: usize| ((v + 0.5).max(0.0) as usize).min(max);
        let (a, b, c, d) = (fit(x0, self.w), fit(y0, self.h), fit(x1, self.w), fit(y1, self.h));
        let at = |x: usize, y: usize| self.sums[y * (self.w + 1) + x] as i64;
        ((at(c, d) + at(a, b) - at(a, d) - at(c, b)) as f32 / (255.0 * ((x1 - x0) * (y1 - y0)).max(1.0))).min(1.0)
    }

    /// Is this dot on the letter's outline? One if it is inside and a dot beside it is not.
    fn rim(&self, sx: f32, sy: f32, size: f32) -> f32 {
        let step = 1.0 / size;
        let inside = |x: f32, y: f32| {
            let fit = |v: f32, max: usize| (v.max(0.0) as usize).min(max);
            let (a, b) = (fit(x, self.w), fit(y, self.h));
            let (c, d) = (fit(x + step, self.w).max(a + 1).min(self.w), fit(y + step, self.h).max(b + 1).min(self.h));
            let at = |x: usize, y: usize| self.sums[y * (self.w + 1) + x];
            let ink = (at(c, d) - at(a, d)) - (at(c, b) - at(a, b));
            x > -step && y > -step && ink as usize * 2 > 255 * (c - a) * (d - b)
        };
        // Big letters get a thicker line.
        let far = step * (size * CAP / 44.0).round().max(1.0);
        f32::from(inside(sx, sy) && !(inside(sx - far, sy) && inside(sx + far, sy) && inside(sx, sy - far) && inside(sx, sy + far)))
    }

    /// Calls `f` with every dot of the page (`page`: its size) that the letter covers when its
    /// corner is at `at`: the dot, the place in the picture and how much is covered.
    /// Only the picture's rows between `rows` count. On a page with a slope every column of dots
    /// sits a little higher or lower than the one before.
    fn each(&self, at: (f32, f32), size: f32, rows: (f32, f32), page: (usize, usize, f32), mut f: impl FnMut(usize, usize, f32, f32, f32)) {
        let step = 1.0 / size.max(0.01);
        // A third of the picture is room for dots and tails that most letters do not have. A box
        // reaches one step down, or a whole pixel.
        let rows = (rows.0.max(self.inked.0 - step - 1.0), rows.1.min(self.inked.1 + 1.0));
        // Boxes are whole pixels of the picture, or solid letters would look woven.
        let side = |v: f32, max: usize| {
            let a = (v.max(0.0) as i32 as usize).min(max);
            (a, ((v + step).max(0.0) as i32 as usize).max(a + 1).min(max))
        };
        let fit = |v: f32, max: usize| (v.ceil().max(0.0) as usize).min(max);
        let (x0, x1) = (fit(at.0, page.0), fit(at.0 + self.w as f32 * size, page.0));
        if page.2 != 0.0 {
            for x in x0..x1 {
                let sx = (x as f32 - at.0) * step;
                let (a, c) = side(sx, self.w);
                let top = at.1 + page.2 * (x as f32 - page.0 as f32 / 2.0);
                for y in fit(top + rows.0 * size, page.1)..fit(top + (self.h as f32).min(rows.1) * size, page.1) {
                    let sy = (y as f32 - top) * step;
                    let (b, d) = side(sy, self.h);
                    let sum = |x: usize, y: usize| self.sums[y * (self.w + 1) + x];
                    let ink = (sum(c, d) - sum(a, d)) - (sum(c, b) - sum(a, b));
                    if ink > 0 && c > a {
                        f(x, y, sx, sy, ink as f32 / (255 * (c - a) * (d - b).max(1)) as f32);
                    }
                }
            }
            return;
        }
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
    Storm,
    Party,
    Grid,
    Code,
    Hole,
}

/// Word starts (or whole words, with a trailing '.') and what they bring.
const HINTS: [(&str, Act, Option<Mood>); 19] = [
    ("uzay galaksi evren boşluk space. universe galaxy void. gravity", Act::Plain, Some(Mood::Hole)),
    ("robot bilgisayar internet dijital computer digital matrix", Act::Plain, Some(Mood::Code)),
    ("neon disko disco dancefloor", Act::Dance, Some(Mood::Grid)),
    ("aşk aşığ sev. sevd sevg seviy severi sevi. kalb kalp yürek yüreğ gönlü gönlü gönül sarıl öp. öpüc öptü love heart kiss amor corazón", Act::Beat, Some(Mood::Hearts)),
    ("ateş alev yandı yanıyor yanar yansın yangın yak. yaktı yakıyor yakar cehennem küller fire burn flame hell. hot. ashes fuego", Act::Burn, Some(Mood::Embers)),
    ("kar. karlar karlı buz. buzl üşü soğuk kış. kışın dondu donuyor snow ice. cold freez frozen winter", Act::Freeze, Some(Mood::Snow)),
    ("yağmur ağla ağlı gözyaş damla ıslan rain tear. tears cry. crying cried weep lágrimas lluvia", Act::Wave, Some(Mood::Rain)),
    ("deniz dalga okyanus nehir ırmak boğul sea. ocean river wave drown swim sail water su. sular", Act::Wave, Some(Mood::Sea)),
    ("gece mehtap karanlı yıldız rüya uyku uyu. uyur night moon dark. darkness midnight star. stars starlight dream sleep noche luna", Act::Shine, Some(Mood::Stars)),
    ("güneş ışık ışığ ışıl parla parlı parıl aydınl altın. altınlar sun. sunshine sunlight light. lights shine shining bright diamond gold golden", Act::Shine, Some(Mood::Rays)),
    ("düştü düşer düşüyor düşerim yıkıl yıktı çöktü uçurum dibe fall. falls falling fell. drop drown", Act::Fall, None),
    ("uçuyor uçar uçup uçmak uçtu uçsun uçur kanat kuş. kuşlar yüksel gökyüz bulut fly. flying wings sky. skies rise. rising heaven", Act::Rise, Some(Mood::Stars)),
    ("kır. kırıl kırdı kırık kırg paramparça parçala parçam bölün break broke shatter crack pieces apart torn", Act::Break, None),
    ("titre kork deprem delir çıldır shake shaking fear scared afraid trembl crazy insane", Act::Shake, None),
    ("gitti gider gidiyor gittin gidersen kaybol kayıp unut silin bitti elveda veda. gone. leave leaving lost goodbye forget fade disappear", Act::Vanish, None),
    ("fırtına şimşek yıldırım kasırga storm thunder lightning hurricane tormenta", Act::Shake, Some(Mood::Storm)),
    ("parti. partide kutla şenlik festival party partying celebrat firework fiesta", Act::Dance, Some(Mood::Party)),
    ("dans oyna müzik şarkı eğlen dance dancing music sing. singing song groove", Act::Dance, None),
    ("koş. koştu koşu. koşuyo koşar kaçtı kaçar kaçıyor kaçma hızl run. running fast. faster chase race", Act::Rush, None),
];
const BIG: &str = "büyü dünya koca. kocaman sonsuz bağır haykır çığlık herkes big. huge world forever everything infinite scream shout loud";

/// Long enough to stand out, but nothing to shout about.
const SMALL: &str = "it's. that's. there. here. this. they. them. your. with. from. have. just. what. when. were. been. then. than. will. where. don't. didn't. can't. won't. i'll. you're. they're. we're. i've. için. gibi. daha. ama. kadar. sonra. diye. bile. şimdi. böyle. öyle. bunu. onun. bana. sana. beni. seni. benim. senin";

/// Is the word one of these? Words with a trailing '.' must match whole, others its start.
fn starts(word: &str, with: &str) -> bool {
    let w: String = word.to_lowercase().chars().map(|c| if c == '’' { '\'' } else { c }).filter(|c| c.is_alphabetic() || *c == '\'').collect();
    with.split(' ').any(|h| h.strip_suffix('.').map_or_else(|| w.starts_with(h), |whole| w == whole))
}

/// Turkish verbs among the hints, and what makes them say the opposite.
const VERBS: &str = "ağla unut kork yıkıl düş uç koş kaç kırıl kır oyna üşü sil titre gül sarıl yan yak sev öp bit don yüksel parla ıslan uyu dağıl değiş";

/// "Unutma" forgets nothing and "don't cry" is no rain: is this word taken back by itself or by
/// those around it?
fn denied(words: &[(f64, String)], i: usize) -> bool {
    let w = words[i].1.to_lowercase();
    let w = w.trim_matches(|c: char| !c.is_alphabetic());
    // Voice and ability may stand between the verb and its "not": unut-ul-ma, unut-a-ma.
    let off = |s: &str, all: &str| all.split(' ').find_map(|e| s.strip_prefix(e).map(String::from)).unwrap_or(s.into());
    let not = |rest: &str| {
        let rest = off(rest, "tur tür tır tir dur dür dır dir ul ül ıl il un ün ın in t");
        [rest.clone(), off(&rest, "ya ye a e")].iter().any(|r| {
            ["ma", "me", "mam", "mem"].contains(&r.as_str()) || "maz mez mad med mas mes may mey mıy miy muy müy mamış memiş mamak memek".split(' ').any(|n| r.starts_with(n))
        })
    };
    let before = |n: usize, all: &str| words[i.saturating_sub(n)..i].iter().any(|w| starts(&w.1, all));
    VERBS.split(' ').any(|v| w.strip_prefix(v).is_some_and(not))
        || words.get(i + 1).is_some_and(|n| starts(&n.1, "değil"))
        || before(2, "don't. dont. never. not. can't. cannot. won't. ain't. isn't. without. no.")
        // "O zaman", "her zaman": not about time.
        || w == "zaman" && before(1, "o. ne. her. hiçbir. bazı. çoğu.")
}

fn meaning(word: &str) -> (Act, Option<Mood>) {
    let any = |words: &str| starts(word, words);
    HINTS.iter().find(|h| any(h.0)).map(|h| (h.1, h.2)).unwrap_or((if any(BIG) { Act::Grow } else { Act::Plain }, None))
}

fn drawing(word: &str) -> Option<Icon> {
    let (act, mood) = meaning(word);
    Some(match (act, mood) {
        (Act::Beat, _) => Icon::Heart,
        (Act::Burn, _) => Icon::Flame,
        (Act::Freeze, _) => Icon::Flake,
        (Act::Wave, Some(Mood::Sea)) => Icon::Waves,
        (Act::Wave, _) => Icon::Drop,
        (Act::Shine, Some(Mood::Rays)) if starts(word, "güneş ışı aydınl sun light") => Icon::Sun,
        (Act::Shine, Some(Mood::Stars)) => Icon::Moon,
        (Act::Rise, _) if starts(word, "uç kanat fly wings") => Icon::Plane,
        (Act::Break, _) => Icon::Broken,
        (Act::Dance, None) => Icon::Note,
        (Act::Shake, Some(Mood::Storm)) => Icon::Bolt,
        _ => return NAMES.iter().find(|n| starts(word, n.0)).map(|n| n.1),
    })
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
    /// What it costs to part it from the next word.
    tie: f64,
    /// How much it deserves to be the biggest word of a page; 0 is not at all.
    loud: usize,
}

/// What is on the page at one moment: a few words.
pub struct Cue {
    /// Shown a little before it is sung, so that it can be read ahead.
    from: f64,
    end: f64,
    words: Vec<Word>,
    mood: Option<Mood>,
    icon: Option<Icon>,
    style: Style,
    set: Set,
    enter: Enter,
    /// Which effect of its kind of song it comes with, or the one its meaning asks for.
    pick: usize,
    meant: Option<Fx>,
    /// It leaves with an effect too.
    plays: bool,
    /// What it leaves with then, if not with what it came with.
    away: Option<Fx>,
    /// The next page takes this one away; it does not leave by itself.
    joined: bool,
    /// How far the page leans, as a share of its height from one side to the other.
    lean: f32,
    /// Taken from the text: a line looks the same whenever it comes back.
    seed: u32,
}

/// How the rows of a page are set.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Set {
    /// Every row blown up to the full width.
    Block,
    /// One size, all from the left.
    Left,
    /// One size, every row a step further to the right.
    Stairs,
    /// One word as big as the page allows, the others small before and after it.
    Hero,
}

/// How a page comes.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Enter {
    /// Out of torn bands, after the last one has left.
    Torn,
    /// Pushes the last one out: to the left or upwards.
    Left,
    Up,
    /// A page of one colour comes or goes behind a slanted cut.
    Cut,
    /// With one of the effects in `fx`.
    Play,
}

/// A row: its words, how tall they are, and where it starts.
type Row<'a> = (&'a [Word], f32, f32);

/// What the words stand on.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Style {
    /// The colours of the cover.
    Open,
    /// A strip per row whose end is where the voice is.
    Strip,
    /// Nothing but one colour.
    Flood,
}

/// Upper case the way the song's language does it: i is İ in Turkish, I elsewhere.
pub fn upper(s: &str, turkish: bool) -> String {
    let s = s.replace(['’', '‘', '`'], "'");
    if turkish { s.replace('i', "İ").to_uppercase() } else { s.to_uppercase() }
}

/// Slow enough (fonts are looked up and drawn) to be called off the main thread.
pub fn cues(l: &Lyrics) -> Vec<Cue> {
    let turkish = l.lang == "tr" || (l.lang.is_empty() && l.lines.iter().any(|l| l.text.contains(['ğ', 'ı', 'ş', 'İ', 'Ğ', 'Ş'])));
    // Every song keeps to a few effects of its own.
    let song = l.lines.iter().take(4).flat_map(|l| l.text.bytes()).fold(7, |s, b| noise(s, b as u32)) as usize % fx::PAIRS;
    let mut out: Vec<Cue> = vec![];
    for line in l.lines.iter().filter(|l| l.at >= 0.0) {
        let long = |w: &str| {
            let square = w.chars().filter(|c| no_spaces(*c)).count();
            (w.chars().count() + square, square > 0)
        };
        let ends: Vec<f64> = (0..line.words.len())
            .map(|i| {
                // How long it is held: until the next word, but nobody holds a short one forever.
                let (at, w) = &line.words[i];
                let next = line.words.get(i + 1).map_or(line.end.unwrap_or(at + 1.0), |n| n.0);
                next.clamp(at + 0.12, at + 0.5 + 0.22 * long(w).0 as f64)
            })
            .collect();
        let mut open = 0;
        let ties: Vec<f64> = line.words.iter().enumerate().map(|(i, (_, w))| {
            open += w.matches('(').count() as i32 - w.matches(')').count() as i32;
            let next = line.words.get(i + 1).map_or(PLAIN, |n| if l.read.contains(w) || l.read.contains(&n.1) { tie_romaji(w, &n.1) } else { tie(w, &n.1, turkish) });
            if open > 0 { next + TORN } else { next }
        }).collect();
        for page in pages(&line.words.iter().zip(&ends).map(|((at, w), end)| (*at, *end, long(w))).collect::<Vec<_>>(), &ties) {
            let mut cue = Cue { from: line.words[page.start].0, end: ends[page.end - 1] + 1.0, words: vec![], mood: None, icon: None, style: Style::Open, set: Set::Block, enter: Enter::Torn, pick: 0, meant: None, away: None, plays: false, joined: false, lean: 0.0, seed: 0 };
            for i in page {
                let (at, w) = &line.words[i];
                let text = upper(w, turkish);
                // "yakusoku" is a promise, not the Turkish "yak", burn.
                let denied = l.read.contains(w) || denied(&line.words, i);
                let (act, mood) = if denied { (Act::Plain, None) } else { meaning(w) };
                cue.mood = cue.mood.or(mood);
                cue.icon = cue.icon.or_else(|| drawing(w).filter(|_| !denied));
                cue.meant = cue.meant.or_else(|| Fx::said(w).filter(|_| !denied));
                cue.seed = text.bytes().fold(cue.seed, |s, b| noise(s, b as u32));
                let letters = w.chars().filter(|c| c.is_alphabetic()).count();
                let loud = if act != Act::Plain { 100 + letters } else if letters < 4 || starts(w, SMALL) { 0 } else { letters };
                cue.words.push(Word { at: *at, end: ends[i], text, letters: vec![], wide: 0.0, act, tie: ties[i], loud });
            }
            out.push(cue);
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
    let mut flood = -RARE;
    let mut known: HashMap<u32, (Style, Set)> = HashMap::new();
    for i in 0..out.len() {
        let (past, rest) = out.split_at_mut(i);
        let (last, c) = (past.last_mut(), &mut rest[0]);
        if c.icon == Some(Icon::Heart) && c.words.iter().any(|w| w.act == Act::Break) {
            c.icon = Some(Icon::Broken);
        }
        let pick = chance(c.seed, 1);
        let strong = c.words.len() <= 2 || c.words.iter().any(|w| w.act == Act::Grow);
        let again = last.as_ref().is_some_and(|l| l.seed == c.seed && c.from - l.end < 1.0);
        // A line looks the same whenever it comes back, and unlike the one before it.
        let look = known.get(&c.seed).copied().filter(|_| !again);
        let before = last.as_ref().map(|l| (l.style, l.set));
        c.style = if c.mood.is_some() {
            Style::Open // things drift behind these
        } else if again && c.from - flood > AGAIN || c.from - flood > RARE && look.map_or(strong || pick < 0.25, |l| l.0 == Style::Flood) {
            Style::Flood
        } else if let Some((style, _)) = look.filter(|l| l.0 != Style::Flood) {
            style
        } else if pick > 0.4 && before.is_none_or(|b| b.0 != Style::Strip) && c.words.iter().all(|w| w.act == Act::Plain) {
            Style::Strip
        } else {
            Style::Open
        };
        if c.style == Style::Flood {
            flood = c.words.last().map_or(c.from, |w| w.end);
        }
        c.set = look.map_or_else(
            || {
                let sets = [Set::Hero, Set::Stairs, Set::Block, Set::Hero, Set::Left];
                let n = (chance(c.seed, 2) * 5.0) as usize;
                // A drawing already takes the room that these leave empty.
                let fits = |s: &Set| before.is_none_or(|b| b.1 != *s) && (c.icon.is_none() || !matches!(s, Set::Stairs | Set::Left));
                (0..5).map(|k| sets[(n + k) % 5]).find(fits).unwrap_or(Set::Block)
            },
            |l| l.1,
        );
        if !again {
            known.entry(c.seed).or_insert((c.style, c.set));
        }
        // Mostly uphill, like a slogan.
        c.lean = [-0.13, -0.09, -0.11, 0.09, 0.0][(chance(c.seed, 7) * 5.0) as usize % 5];
        if c.style != Style::Strip {
            // A word that is held grows.
            c.words.iter_mut().filter(|w| w.act == Act::Plain && w.end - w.at > 1.3).for_each(|w| w.act = Act::Grow);
        }
        c.pick = song * 2 + usize::from(chance(c.seed, 10) < 0.3);
        c.meant = c.meant.or(Fx::meant(c.mood, c.words.iter().map(|w| w.act)));
        // Without a meaning only a page that has the time for it comes with an effect, as a whole.
        let plays = c.style != Style::Flood && (c.meant.is_some() || c.words[0].at - c.from > 0.4);
        c.away = Some(Fx::Smoke).filter(|_| c.words.iter().any(|w| w.act == Act::Vanish)).or(c.meant);
        c.plays = c.style != Style::Flood && (plays || c.away.is_some());
        if plays {
            c.enter = Enter::Play;
        }
        if let Some(l) = last.filter(|l| l.end >= c.from) {
            c.enter = if c.style == Style::Flood || l.style == Style::Flood {
                Enter::Cut
            } else if plays {
                Enter::Play
            } else {
                [Enter::Left, Enter::Up, Enter::Torn][(chance(c.seed, 8) * 3.0) as usize % 3]
            };
            l.joined = !matches!(c.enter, Enter::Torn | Enter::Play);
        }
    }
    dress(&mut out);
    out
}

/// Share the words of a line, (start, end, (length, without spaces)), among few pages, about
/// equally full, parted where the line itself has a joint: `ties` says what it costs to part a
/// word from the next one. No word is left alone if that can be helped.
fn pages(words: &[(f64, f64, (usize, bool))], ties: &[f64]) -> Vec<std::ops::Range<usize>> {
    // Seconds per letter until the next word: where the voice waits, a thought is over.
    let waits: Vec<f64> = words.windows(2).map(|w| (w[1].0 - w[0].0) / (w[0].2.0 + 2) as f64).collect();
    let usual = waits.iter().sum::<f64>() / waits.len().max(1) as f64;
    let mut best: Vec<(f64, usize)> = vec![(0.0, 0)];
    for to in 1..=words.len() {
        let mut here = (f64::MAX, to - 1);
        let mut used = 0;
        let joint = if to < words.len() { ties.get(to - 1).unwrap_or(&PLAIN) - 1.2 * (waits[to - 1] / usual.max(1e-6) - 1.5).clamp(0.0, 1.0) } else { 0.0 };
        for from in (0..to).rev() {
            used += words[from].2.0 + usize::from(from + 1 < to);
            let count = to - from;
            let many = count > if words[from..to].iter().any(|w| w.2.1) { 8 } else { 6 };
            // A breath between words is a good place to change the picture.
            let breath = from + 1 < to && words[from + 1].0 - words[from].1 > 1.2;
            if from + 1 < to && (used > CRAMMED || many || breath) {
                break;
            }
            let empty = 1.0 - used.min(FULL) as f64 / FULL as f64;
            let short = words[to - 1].1 - words[from].0 < 0.7; // gone before it is read
            let cost = best[from].0 + 10.0 + empty * empty + if used > FULL { 13.0 + 0.2 * (used - FULL) as f64 } else { 0.0 } + if count > 1 { 0.0 } else if used < 5 { 4.0 } else { 0.3 } + if short { 2.0 } else { 0.0 } + if count == 6 { 2.0 } else { 0.0 } + joint;
            if cost < here.0 {
                here = (cost, from);
            }
        }
        best.push(here);
    }
    let mut out = vec![];
    let mut to = words.len();
    while to > 0 {
        out.push(best[to].1..to);
        to = best[to].1;
    }
    out.reverse();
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

/// What the song comes back to again and again, if anything.
fn about(cues: &[Cue]) -> Option<Mood> {
    let mut count: Vec<(Mood, usize)> = vec![];
    for m in cues.iter().filter_map(|c| c.mood) {
        match count.iter_mut().find(|c| c.0 == m) {
            Some(c) => c.1 += 1,
            None => count.push((m, 1)),
        }
    }
    count.into_iter().max_by_key(|c| c.1).filter(|c| c.1 >= 3 && c.1 * 12 >= cues.len()).map(|c| c.0)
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
    fn busy(&self, t: f64, m: &Motion) -> bool {
        self.mood.is_some() || self.enter == Enter::Play && t < self.from + fx::LONG + 0.05 || t < self.from + m.come + if self.icon.is_some() { 0.8 } else if self.style == Style::Flood { 0.3 } else { 0.1 } || t > self.end - self.leave(m) - 0.05 || self.words.iter().any(|w| t > w.at - 0.05 && t < w.end + if w.act == Act::Plain { 0.5 } else { 2.0 })
    }

    /// The rows of the page, broken where the letters come out biggest in this window.
    fn plan(&self, w: f32, h: f32, set: Set) -> Vec<Row<'_>> {
        let line = self.line();
        let n = self.words.len();
        let edge = w * 0.07;
        // The word that means something, else the longest one.
        let hero = (0..n).filter(|_| set == Set::Hero && n > 1).filter(|i| self.words[*i].loud > 0).max_by_key(|i| self.words[*i].loud);
        if let Some(i) = hero {
            // "Mi", "de": too small a word to stand below without the one it belongs to.
            let on = i + 1 + usize::from(self.words[i].tie >= TORN && self.words.get(i + 1).is_some_and(|w| w.text.chars().count() < 4));
            let hero = width(&self.words[i..on]).max(0.1);
            let rest = [&self.words[..i], &self.words[on..]];
            let mut big = (w * 0.86 / hero).min(h * 0.6);
            let small = |big: f32, words: &[Word]| if words.is_empty() { 0.0 } else { (big * 0.45).min(w * 0.86 / width(words)) };
            let tall = (big + rest.iter().map(|r| small(big, r)).sum::<f32>()) * line;
            big *= (h * 0.92 / tall).min(1.0);
            let at = (w - hero * big) / 2.0;
            let [a, b] = rest.map(|r| small(big, r));
            // Small print must stay readable; a long hero with a long tail is no hero.
            if [a, b].iter().all(|s| *s == 0.0 || *s > (h * 0.11).max(9.0)) {
                let right = (at + hero * big - width(rest[1]) * b).clamp(0.0, (w - edge / 2.0 - width(rest[1]) * b).max(0.0));
                let rows = [(rest[0], a, at.min(w - edge / 2.0 - width(rest[0]) * a).max(0.0)), (&self.words[i..on], big, at), (rest[1], b, right)];
                return rows.into_iter().filter(|r| !r.0.is_empty()).collect();
            }
        }
        let mut best = vec![];
        let mut most = -1.0;
        // Every bit is a break after that word; there are eight words at most.
        for breaks in 0..1u32 << n.saturating_sub(1) {
            let same = breaks > 0 && matches!(set, Set::Left | Set::Stairs);
            let mut rows: Vec<Row> = vec![];
            let mut from = 0;
            for i in 1..=n {
                if i == n || breaks >> (i - 1) & 1 == 1 {
                    rows.push((&self.words[from..i], 0.0, 0.0));
                    from = i;
                }
            }
            let widest = rows.iter().map(|r| width(r.0)).fold(0.1, f32::max);
            let room = w * if same && set == Set::Stairs { 0.72 } else { 0.86 };
            for r in &mut rows {
                r.1 = (room / if same { widest } else { width(r.0).max(0.1) }).min(h * 0.44);
            }
            let shrink = (h * 0.92 / (rows.iter().map(|r| r.1).sum::<f32>() * line).max(1.0)).min(1.0);
            rows.iter_mut().for_each(|r| r.1 *= shrink);
            // Big letters, but none much smaller than the rest.
            let small = rows.iter().map(|r| r.1).fold(f32::MAX, f32::min);
            let score = small + 0.3 * rows.iter().map(|r| r.1).sum::<f32>() / rows.len().max(1) as f32;
            // And no row that ends in the middle of a thought, if there is another way.
            let torn = (0..n.saturating_sub(1)).filter(|i| breaks >> i & 1 == 1).map(|i| 1.0 - 0.02 * self.words[i].tie.clamp(0.0, TORN) as f32);
            let score = score * torn.product::<f32>();
            if score > most {
                let last = rows.len().max(2) - 1;
                // Short rows on the left would leave half the page empty: those climb down instead.
                let wide = rows.iter().any(|r| width(r.0) * r.1 > w * 0.7);
                for (k, r) in rows.iter_mut().enumerate() {
                    let free = w - width(r.0) * r.1;
                    r.2 = match set {
                        Set::Left if same && wide => edge,
                        Set::Left | Set::Stairs if same => edge + (free - 2.0 * edge).max(0.0) * k as f32 / last as f32,
                        _ => free / 2.0,
                    };
                }
                (most, best) = (score, rows);
            }
        }
        best
    }

    /// Distance of two rows, in capital heights.
    fn line(&self) -> f32 {
        if self.style == Style::Strip { STRIP } else { LINE }
    }

    /// Colour of the strip of each row in turn; the first is that of a page of one colour.
    fn papers(&self, look: &Look) -> [Rgb; 3] {
        let mut all = [look.accent, look.second, PAPER];
        all.rotate_left((chance(self.seed, 3) * 3.0) as usize % 3);
        all
    }

    /// How much of the page has come, 0 to 1: whole by the time the first word is sung.
    fn come(&self, t: f64, m: &Motion) -> f32 {
        ((t - self.from) / (self.words[0].at - self.from).clamp(0.08, m.come)).clamp(0.0, 1.0) as f32
    }

    /// Seconds it takes to go; a slow one does not start before the last word is over.
    fn leave(&self, m: &Motion) -> f64 {
        let most = if self.goes() { m.leave.max(0.4) } else { m.leave };
        most.min(self.after().max(0.18))
    }

    /// Seconds between the last word and the next page.
    fn after(&self) -> f64 {
        self.end - self.words.last().map_or(0.0, |w| w.end)
    }

    /// Does it leave with an effect? Never while it is still sung.
    fn goes(&self) -> bool {
        self.plays && !self.joined && self.after() > 0.25
    }

    /// How much of its way home a word sung at `at` has done: all of it well before its time,
    /// and where the lines follow close on each other it is there from the start.
    fn landed(&self, at: f64, t: f64) -> f32 {
        let time = (at - fx::AHEAD - self.from).min(fx::LONG);
        if time < fx::SHORT { 1.0 } else { ((t - self.from) / time).clamp(0.0, 1.0) as f32 }
    }

    /// The effect that the page comes or goes with at this moment, and how much of it is there.
    fn effect(&self, t: f64, gone: f32, m: &Motion) -> Option<(Fx, f32)> {
        if gone > 0.0 {
            return self.goes().then(|| (self.away.unwrap_or(Fx::come(m.kind, self.pick)), 1.0 - gone));
        }
        let fx = Some(self.meant.unwrap_or(Fx::come(m.kind, self.pick))).filter(|_| self.enter == Enter::Play)?;
        // The last word has the most time.
        let p = self.landed(self.words.last()?.at, t);
        (p < 1.0).then_some((fx, p))
    }

    /// `by`: how far the whole page is pushed aside. `over`: how much of it the next one took.
    fn draw(&self, c: &mut Canvas, t: f64, look: &Look, m: &Motion, bass: f32, by: (f32, f32), over: f32) {
        let (w, h) = (c.w as f32, c.h as f32);
        let come = if m.grain { ease(self.come(t, m)) } else if matches!(self.enter, Enter::Left | Enter::Up) || self.enter == Enter::Cut && self.style != Style::Flood { 1.0 } else { ease(self.come(t, m)) };
        let gone = if self.joined { over } else { 1.0 - ease(((self.end - t) / self.leave(m)) as f32) };
        let fx = self.effect(t, gone, m);
        let come = match fx {
            Some(_) => 1.0,
            None if self.enter == Enter::Play => 1.0,
            None => come,
        };
        let papers = self.papers(look);
        let paper = papers[0];
        let ink = paper.map(|v| v * 0.1);
        // Pages of one colour come and go behind a slanted cut, strips close behind the voice.
        let slant = if self.style == Style::Flood { 0.5 } else { 0.0 };
        let cut = |k: f32| k * (w + h * slant + 2.0) - 1.0;
        let drop = if c.coarse { 0.0 } else { self.lean * m.lean * h.min(w * 0.6) };
        c.grain = match fx {
            Some((f, p)) if f.covers() && gone > 0.0 => (1.0 - p, 1.0),
            Some(_) => (0.0, 1.0), // word by word, below
            None if m.grain => (gone, come),
            None => (0.0, 1.0),
        };
        c.order = fx.map(|(f, _)| (f, self.seed, f.heat(look)));
        c.clip = (slant, if m.grain || self.style == Style::Open || fx.is_some_and(|f| f.0.covers()) { f32::MIN } else { cut(gone) }, if self.style == Style::Flood && !m.grain { cut(come) } else { f32::MAX });
        if self.style == Style::Flood {
            c.fill((0.0, 0.0), (w, h), paper, 1.0);
        }
        // A drawing takes a piece of the page if there is one to spare.
        let size = (h * 0.52).min(w * 0.24);
        let icon = self.icon.filter(|_| w > h * 1.5 && size > 24.0);
        let left = chance(self.seed, 4) < 0.5;
        let (from, room) = if icon.is_some() { (if left { size * 1.05 } else { 0.0 }, w - size * 1.05) } else { (0.0, w) };
        if self.style == Style::Flood {
            c.raster(ink, chance(self.seed, 6) < 0.5, ease(((t - self.from) / 0.5) as f32));
        }
        if let Some(i) = icon {
            let at = (by.0 + if left { size * 0.68 } else { w - size * 0.68 }, by.1 + h * (0.4 + 0.2 * chance(self.seed, 5)));
            let (color, under, fill) = if self.style == Style::Flood { (ink, paper, papers[1]) } else { (look.accent, look.accent, look.second) };
            // A cover of one colour has no second one that would show: a darker tone does.
            let near = (0..3).map(|i| (fill[i] - under[i]).abs()).sum::<f32>() < 90.0;
            let fill = if near { under.map(|v| v * 0.62) } else { fill };
            sketch(c, i, at, size * 0.4 * (1.0 + 0.08 * bass), (color, fill), ((t - self.from) / 0.8) as f32, gone, t as f32);
        }
        c.tilt = drop / w.max(1.0);
        let rows = self.plan(room, h - drop.abs() * room / w.max(1.0), self.set);
        let line = self.line();
        let tall = rows.iter().map(|r| r.1).sum::<f32>() * line;
        let still = come >= 1.0 && gone <= 0.0 && by == (0.0, 0.0) && fx.is_none();
        // Torn into bands that slide together, and apart again.
        let torn = match self.style {
            // A bad tape loses its lines.
            _ if fx.is_some_and(|f| f.0 == Fx::Vhs) => 0.25 * (1.0 - fx.map_or(1.0, |f| f.1)),
            _ if m.grain || fx.is_some() => 0.0,
            Style::Flood => 0.0,
            Style::Strip => 1.0 - come,
            Style::Open => (1.0 - come).max(gone),
        };
        // The slope turns around the middle of the window, not of the words.
        let mut y = by.1 + (h - tall) / 2.0 + (line - LINE) / 2.0 - c.tilt * (from + room / 2.0 - w / 2.0);
        // Most words just stand there: those are drawn once and kept until one of them
        // starts or stops moving.
        let mut places = vec![];
        let mut echoes = vec![];
        let alone = rows.len() == 1 && icon.is_none() && self.style != Style::Strip && !c.coarse && rows[0].1 >= HOLLOW;
        for (n, (words, cap, x)) in rows.into_iter().enumerate() {
            let mut x = by.0 + from + x;
            if self.style == Style::Strip {
                let (mut at, mut end) = (x, None);
                for w in words {
                    if t >= w.at - 0.04 {
                        end = Some(at + w.voice(t) * cap);
                    }
                    at += (w.wide + SPACE) * cap;
                }
                if let Some(end) = end {
                    let (from, to) = ((x - cap * 0.16, y + cap * (ABOVE - 0.27)), (end, y + cap * (1.0 + ABOVE + 0.23)));
                    let off = (cap * 0.09).round();
                    c.rip = if c.coarse { 0.0 } else { cap * m.rip };
                    c.fill((from.0 + off, from.1 + off), (to.0 + off, to.1 + off), [0.0; 3], 0.45);
                    // Rows take turns with the colours of the cover.
                    c.fill(from, to, papers[n % 3], 1.0);
                    c.rip = 0.0;
                }
            }
            for word in words {
                let hollow = cap >= HOLLOW && !c.coarse;
                let stands = word.still(t).filter(|_| still).map(|sung| Still { sung, a: if sung { 1.0 } else if hollow { LINED } else { GHOST }, hollow: hollow && !sung });
                places.push(Place { word, at: (x, y), cap, still: stands });
                if alone && t > word.end - 0.05 && word.act != Act::Vanish {
                    echoes.push((word, (x, y), cap));
                }
                x += (word.wide + SPACE) * cap;
            }
            y += cap * line;
        }
        // A row that has the page to itself is printed again above and below, fainter each time.
        let on = if self.style == Style::Open && !m.grain { come * (1.0 - gone) } else { 1.0 };
        for (word, at, cap) in echoes {
            let step = cap * 1.16;
            for k in 1..=((h - cap) / 2.0 / step).ceil().min(3.0) as i32 {
                let out = ease(((t - word.end) as f32 + 0.14 - 0.09 * k as f32) / 0.32);
                let a = 0.5 * 0.62f32.powi(k - 1) * on;
                for side in [-1.0, 1.0] {
                    let to = (at.0, at.1 + side * step * (k as f32 - 1.0 + out));
                    if still && out >= 1.0 {
                        places.push(Place { word, at: to, cap, still: Some(Still { sung: false, a, hollow: true }) });
                    } else if out > 0.0 {
                        let from = if self.style == Style::Flood { ink } else { WHITE };
                        for (l, x) in &word.letters {
                            c.letter(l, (to.0 + x * cap, to.1), cap / CAP, from, Paint { a: 0.0, ghost: a * out, from, hollow: true, edge: f32::MIN, ..Paint::default() });
                        }
                    }
                }
            }
        }
        let sign = places.iter().fold((self.from.to_bits().rotate_left(32) ^ self.seed as u64, 0u64), |s, p| (s.0, s.1.wrapping_mul(3) + p.still.as_ref().map_or(0, |s| if s.sung { 2 } else { 1 })));
        let shade = look.shade();
        c.keep(sign, &places, self.style, shade);
        let all = self.words.iter().map(|w| w.letters.len()).sum();
        let mut lit = Lit { style: self.style, ink, shade, torn, on: if fx.is_some() { 1.0 } else if self.style == Style::Strip && !m.grain { come } else { on }, m: *m, fx: None };
        for p in places.iter().filter(|p| p.still.is_none()) {
            if fx.is_some_and(|f| f.0.covers()) && gone <= 0.0 {
                c.grain = (0.0, self.landed(p.word.at, t));
            }
            lit.fx = fx.filter(|f| !f.0.covers()).map(|(f, k)| {
                let k = if gone > 0.0 { k } else { self.landed(p.word.at, t) };
                let before = self.words.iter().take_while(|w| !std::ptr::eq(*w, p.word)).map(|w| w.letters.len()).sum();
                (f, k, before, all)
            });
            p.word.draw(c, p.at, p.cap, t, &lit, look, bass);
        }
        c.grain = (0.0, 1.0);
        if let Some((f, p)) = fx {
            f.trimmings(c, p, self.seed, f.heat(look), look.second);
        }
        c.order = None;
        c.clip = (0.0, f32::MIN, f32::MAX);
        c.grain = (0.0, 1.0);
        c.tilt = 0.0;
    }
}

/// A line drawing, `come` of it drawn and `gone` of it wiped away again. The lines are never
/// quite still, as if every picture had been drawn anew. The second colour fills it from below,
/// a little off, like a plate that slipped in the press.
#[allow(clippy::too_many_arguments)]
fn sketch(c: &mut Canvas, icon: Icon, at: (f32, f32), r: f32, (color, second): (Rgb, Rgb), come: f32, gone: f32, s: f32) {
    let strokes = icon.strokes();
    let long = |l: &[(f32, f32)]| l.windows(2).map(|p| (p[1].0 - p[0].0).hypot(p[1].1 - p[0].1)).sum::<f32>();
    let all: f32 = strokes.iter().map(|l| long(l)).sum();
    let (from, to) = (gone * all, ease(come) * all);
    let beat = (s * 5.0) as u32;
    let turn = match icon {
        Icon::Flake | Icon::Sun => s * 0.25,
        Icon::Waves => 0.0,
        _ => 0.07 * (s * 1.3).sin(),
    };
    let (sin, cos) = turn.sin_cos();
    let place = |(x, y): (f32, f32), k: usize| {
        let shake = |n: u32| (chance(beat, k as u32 * 2 + n) - 0.5) * 0.05;
        let (x, y) = (x + shake(0), y + shake(1));
        (at.0 + (x * cos - y * sin) * r, at.1 + (x * sin + y * cos) * r)
    };
    let off = r * 0.11;
    let body: Vec<Vec<_>> = icon.body().iter().map(|l| l.iter().map(|(x, y)| (at.0 + (x * cos - y * sin) * r + off, at.1 + (x * sin + y * cos) * r + off)).collect()).collect();
    c.shape(&body, at.1 + r * (1.2 - 2.4 * ease(come * 1.4 - 0.4)), second, 0.9 * (1.0 - gone));
    let thick = (r * 0.055).max(0.8);
    let (mut done, mut k) = (0.0, 0);
    for l in &strokes {
        for p in l.windows(2) {
            k += 1;
            let d = long(p);
            // Points of a closed line meet: the last one of a stroke wobbles like its first.
            let (a, b) = (place(p[0], k), place(p[1], k + 1));
            let n = (d * r / thick.min(1.5)).ceil().max(1.0);
            for i in 0..n as usize {
                let q = i as f32 / n;
                if (from..to).contains(&(done + d * q)) {
                    c.dot(a.0 + (b.0 - a.0) * q, a.1 + (b.1 - a.1) * q, thick, color, 1.0);
                }
            }
            done += d;
        }
        k += 1;
    }
}

/// How the words of a page are painted.
struct Lit {
    style: Style,
    /// Colour of sung letters that stand on light paper.
    ink: Rgb,
    /// Colour printed under white letters, a little off, like a second plate.
    shade: Rgb,
    /// How far the letters are torn apart, 0 to 1.
    torn: f32,
    /// How much of the page is here, 0 to 1.
    on: f32,
    m: Motion,
    /// An effect that moves the letters, how much of it is done, and the number of the word's
    /// first letter among all on the page.
    fx: Option<(Fx, f32, usize, usize)>,
}

/// A word, where its top left corner is and how tall it is.
struct Place<'a> {
    word: &'a Word,
    at: (f32, f32),
    cap: f32,
    /// None while something about it moves.
    still: Option<Still>,
}

/// How a word that does not move is painted.
struct Still {
    sung: bool,
    a: f32,
    hollow: bool,
}

impl Word {
    /// Has the word been sung? None while something about it moves.
    fn still(&self, t: f64) -> Option<bool> {
        if t < self.at - 0.05 {
            return Some(false);
        }
        (self.act == Act::Plain && t > self.end + 0.4).then_some(true)
    }

    /// How far the voice is, in capital heights from the left; a little ahead of the sound,
    /// because light is judged by when it arrives and sound by when it starts.
    fn voice(&self, t: f64) -> f32 {
        ((t - self.at + 0.04) / (self.end - self.at)).clamp(0.0, 1.0) as f32 * (self.wide + 0.3) - 0.15
    }

    /// `corner`: top left.
    #[allow(clippy::too_many_arguments)]
    fn draw(&self, c: &mut Canvas, corner: (f32, f32), cap: f32, t: f64, lit: &Lit, look: &Look, bass: f32) {
        let (on, m) = (lit.on, &lit.m);
        let open = lit.style == Style::Open;
        let s = t as f32 * m.pace;
        let age = (t - self.at) as f32;
        let long = (self.end - self.at) as f32;
        let past = (t - self.end) as f32;
        let voice = self.voice(t);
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
        if live > 0.05 && open {
            let strong = if self.act == Act::Shine { 0.55 + 0.25 * (s * 6.0).sin() } else { 0.34 };
            for (l, x) in &self.letters {
                let reached = ((voice - x) / 0.4).clamp(0.0, 1.0);
                c.glow(l, (corner.0 + x * cap, corner.1), cap / CAP, warm, strong * live * reached * on);
            }
        }
        for (i, (l, at)) in self.letters.iter().enumerate() {
            let i = i as f32;
            let seed = (i as u32) << 8 ^ self.at.to_bits() as u32;
            let (mut x, mut y, mut size) = (corner.0 + at * cap, corner.1, cap / CAP);
            let hollow = cap >= HOLLOW && !c.coarse;
            let ghost = if hollow { LINED } else { GHOST } * on;
            // Seconds since the voice reached this letter.
            let mine = age - long * (at / self.wide.max(0.1));
            let mut a = on;
            if age >= 0.0 {
                // The voice lifts every letter a little as it passes.
                let near = 1.0 - ((voice - at - 0.2).abs() / 0.5).min(1.0);
                y -= if lit.style == Style::Strip { 0.0 } else { cap * 0.05 * near * live };
                if m.swing {
                    y -= cap * 0.07 * bass * live;
                }
                if m.slam && self.act == Act::Plain {
                    // Shakes from the blow.
                    let k = cap * 0.07 * (1.0 - ease(age / 0.28));
                    let step = (t * 24.0) as u32;
                    x += k * (chance(seed, step) * 2.0 - 1.0);
                    y += k * (chance(seed, step + 99) * 2.0 - 1.0);
                }
                match self.act {
                    Act::Beat => {
                        let thump = |d: f32| (1.0 - ((t as f32 * m.beat + d).fract() * 5.0).min(1.0)) * 0.05;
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
                    Act::Plain if lit.style != Style::Strip => {
                        // Lands a little too big.
                        let k = 1.0 + m.land * (1.0 - ease(age / 0.2));
                        size *= k;
                        x = mid + (x - mid) * k;
                        y = base - cap * 0.5 + (y - base + cap * 0.5) * k;
                    }
                    _ => {}
                }
            }
            let soft = if lit.style == Style::Strip { 1.0 } else { cap * 0.1 };
            let from = if lit.style == Style::Flood { lit.ink } else { WHITE };
            let paint = Paint { a, ghost, hollow, from, edge: corner.0 + voice * cap, soft, ..Paint::default() };
            let color = if !open {
                lit.ink
            } else if stay { blend(warm, WHITE, 0.25) } else { blend(WHITE, warm, live) };
            if let Some((f, p, before, all)) = lit.fx.filter(|f| f.1 < 1.0) {
                let half = (l.w as f32 * size / 2.0, cap * (ABOVE + 0.5));
                let k = i as usize;
                let twin = self.letters.get(k ^ 1).map_or(x + half.0, |o| corner.0 + o.1 * cap + o.0.w as f32 * size / 2.0);
                let spot = fx::Spot { at: (x + half.0, y + half.1), cap, i: before + k, n: all, seed: noise(seed, k as u32), twin, page: (c.w as f32, c.h as f32) };
                let q = f.pose(p, &spot, t as f32);
                let hot = q.hue.map_or(f.heat(look), |h| {
                    let all = [look.accent, look.second, PAPER, look.accent];
                    let at = h.clamp(0.0, 0.999) * 3.0;
                    blend(all[at as usize], all[at as usize + 1], at.fract())
                });
                let heat = if q.hue.is_some() { q.heat.max(0.8) } else { q.heat };
                let sign = q.sign.map(|s| &SIGNS[s as usize % SIGNS.len()].0);
                // No sign is wider than the letter it stands for.
                let small = size * q.size * sign.map_or(1.0, |s| (l.w as f32 / s.w as f32).min(1.0));
                let l = sign.unwrap_or(l);
                let at = (spot.at.0 + q.by.0 - l.w as f32 * small / 2.0, spot.at.1 + q.by.1 - half.1 * small / size.max(1e-6));
                // The voice goes with the letter.
                let edge = if paint.edge > x { at.0 + (paint.edge - x) * q.size } else { f32::MIN };
                // What only changes colour does it with its whole body: an outline is too thin for that.
                let solid = matches!(f, Fx::Highlight | Fx::Shift) && heat > 0.3;
                let hollow = hollow && !solid && sign.is_none() && cap * q.size >= HOLLOW;
                let ghost = ghost * q.a * if hollow || sign.is_some() { 1.0 + 0.4 * heat } else { 0.8 };
                let paint = Paint { a: a * q.a, ghost, hollow, from: blend(from, hot, heat), edge, holes: q.holes, ..paint };
                let color = blend(color, hot, heat);
                if q.split > 0.0 {
                    let cut = l.h as f32 * 0.5;
                    c.letter(l, (at.0 - q.split, at.1), small, color, Paint { bottom: cut, edge: edge - q.split, ..paint });
                    c.letter(l, (at.0 + q.split, at.1), small, color, Paint { top: cut, edge: edge + q.split, ..paint });
                } else if paint.a > 0.0 || paint.ghost > 0.0 {
                    c.letter(l, at, small, color, paint);
                }
                if q.cursor {
                    let x = at.0 + l.w as f32 * small;
                    c.fill((x, at.1 + cap * ABOVE), (x + (cap * 0.12).max(1.0), at.1 + cap * (1.0 + ABOVE)), hot, 0.9);
                }
                continue;
            }
            if lit.torn > 0.0 {
                for band in 0..5u32 {
                    let row = |k: u32| l.h as f32 * k as f32 / 5.0;
                    let off = (chance(self.at.to_bits() as u32, band) - 0.5) * 2.4 * cap * lit.torn;
                    c.letter(l, (x + off, y), size, color, Paint { top: row(band), bottom: row(band + 1), edge: paint.edge + off, ..paint });
                }
                continue;
            }
            // It also keeps white words readable on light covers.
            if open && (self.act != Act::Break || past < 0.0) {
                c.letter(l, (x + cap * SHADE.0, y + cap * SHADE.1), size, lit.shade, Paint { a, ghost: 0.0, ..paint });
            }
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
    /// Another colour of the cover, as unlike the accent as there is; white if there is none.
    second: Rgb,
}

impl Default for Look {
    fn default() -> Self {
        Look { back: [[150.0, 30.0, 60.0], [70.0, 30.0, 120.0], [30.0, 50.0, 130.0], [120.0, 40.0, 90.0]], accent: [255.0, 190.0, 120.0], second: PAPER }
    }
}

impl Look {
    fn shade(&self) -> Rgb {
        self.accent.map(|v| v * v / 255.0 * 0.62)
    }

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
        let lift = |c: Rgb| {
            let top = c.into_iter().fold(1.0, f32::max);
            c.map(|v| (v * 255.0 / top) * 0.55 + 255.0 * 0.45)
        };
        let accent = lift(vivid);
        let apart = |c: &Rgb| (0..3).map(|i| (c[i] - accent[i]).abs()).sum::<f32>();
        let second = all.iter().take(16).filter(|c| sat(&c.1) > 40.0).map(|c| lift(c.1)).max_by(|a, b| apart(a).total_cmp(&apart(b))).filter(|c| apart(c) > 90.0).unwrap_or(PAPER);
        // White words must stay readable on every one of these.
        let back = [0, 1, 2, 3].map(|i| {
            let c: Rgb = pick[i];
            let light = 0.3 * c[0] + 0.59 * c[1] + 0.11 * c[2];
            c.map(|v| v * (105.0 / light.max(1.0)).min(1.0))
        });
        Look { back, accent, second }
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
    /// Colour of that, and whether only its outline is drawn.
    from: Rgb,
    hollow: bool,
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
        Paint { a: 1.0, ghost: 0.0, from: WHITE, hollow: false, edge: f32::MAX, soft: 1.0, top: 0.0, bottom: f32::MAX, holes: 0.0, fire: None }
    }
}

/// Dark and bright of a cell's dots.
type Ink = [[u8; 2]; 8];

/// 2 by 4 dots for every cell of the terminal. A cell nobody draws on stays the plain colour
/// of the background and costs nothing.
struct Canvas {
    w: usize,
    h: usize,
    back: Vec<Rgb>,
    px: Vec<Rgb>,
    used: Vec<bool>,
    /// Words that stand still, which they are, and the cells they cover.
    kept: Vec<(u32, Ink)>,
    sign: (u64, u64),
    /// Printer's dots of a page: for which corner, and where they are how strong.
    dots: (bool, Vec<(u32, f32)>),
    /// Only dots with x + slant * y between the two others are painted: (slant, from, to).
    clip: (f32, f32, f32),
    /// Slope of letters and strips, around the middle of the page.
    tilt: f32,
    /// How far the ends of a filled piece are torn, in dots.
    rip: f32,
    /// Which grains of what is painted are there: those that come after the first and before the
    /// second, 0 to 1. All of them: (0, 1).
    grain: (f32, f32),
    /// The effect whose order the grains follow, its seed and the colour of its edge.
    order: Option<(Fx, u32, Rgb)>,
    coarse: bool,
}

impl Default for Canvas {
    fn default() -> Self {
        Canvas { w: 0, h: 0, back: vec![], px: vec![], used: vec![], kept: vec![], sign: (0, 0), dots: (false, vec![]), clip: (0.0, f32::MIN, f32::MAX), tilt: 0.0, rip: 0.0, grain: (0.0, 1.0), order: None, coarse: false }
    }
}

impl Canvas {
    /// Put the words that stand still on the page.
    fn keep(&mut self, sign: (u64, u64), places: &[Place], style: Style, shade: Rgb) {
        let cols = self.w / 2;
        if self.sign != sign {
            self.sign = sign;
            let mut cells: HashMap<u32, Ink> = HashMap::new();
            for Place { word, at, cap, still } in places {
                let Some(Still { sung, a, hollow }) = still else { continue };
                let size = cap / CAP;
                // Dark on light paper; else white, with a shadow under what has been sung.
                let (dark, off, bright) = match style {
                    Style::Flood => (a * 0.9, 0.0, 0.0),
                    Style::Strip if *sung => (0.9, 0.0, 0.0),
                    _ => (if *sung { 1.0 } else { 0.0 }, *cap, *a),
                };
                for (side, a, off) in [(0, dark, off), (1, bright, 0.0)] {
                    for (l, x) in word.letters.iter().filter(|_| a > 0.0) {
                        l.each((at.0 + x * cap + off * SHADE.0, at.1 + off * SHADE.1), size, (0.0, f32::MAX), (self.w, self.h, self.tilt), |x, y, sx, sy, ink| {
                            let ink = if *hollow { l.rim(sx, sy, size) } else { ink };
                            let dot = &mut cells.entry((y / 4 * cols + x / 2) as u32).or_default()[y % 4 * 2 + x % 2][side];
                            *dot = (*dot).max((ink * a * 255.0) as u8);
                        });
                    }
                }
            }
            self.kept = cells.into_iter().collect();
        }
        let under = if style == Style::Open { shade } else { [0.0; 3] };
        for n in 0..self.kept.len() {
            let (i, ink) = self.kept[n];
            let (cx, cy) = (i as usize % cols, i as usize / cols);
            self.cell(cx, cy);
            for (k, [dark, bright]) in ink.into_iter().enumerate() {
                let p = &mut self.px[(cy * 4 + k / 2) * self.w + cx * 2 + k % 2];
                *p = blend(blend(*p, under, dark as f32 / 255.0), WHITE, bright as f32 / 255.0);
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

    /// Is the grain there, and how close is it to the edge of what is (1 is on it)? Without an
    /// effect they come in no order, but those on the left a little earlier.
    fn there(&self, x: i32, y: i32) -> Option<f32> {
        let (gone, come) = self.grain;
        let Some((fx, seed, _)) = self.order else {
            let when = 0.65 * chance(x as u32, y as u32 ^ 0x2f0b) + 0.35 * x as f32 / self.w as f32;
            return (when >= gone && when < come).then_some(0.0);
        };
        let when = fx.when(x as f32, y as f32, (self.w as f32, self.h as f32), seed);
        let edge = if gone > 0.0 { when - gone } else { come - when };
        (edge >= 0.0).then(|| (1.0 - edge / 0.09).max(0.0))
    }

    #[inline]
    fn mix(&mut self, x: i32, y: i32, c: Rgb, a: f32) {
        let cut = x as f32 + self.clip.0 * y as f32;
        if x >= 0 && y >= 0 && (x as usize) < self.w && (y as usize) < self.h && a > 0.004 && cut >= self.clip.1 && cut < self.clip.2 {
            let mut c = c;
            if self.grain != (0.0, 1.0) {
                let Some(edge) = self.there(x, y) else { return };
                if let Some(o) = self.order.filter(|_| edge > 0.0) {
                    c = blend(c, o.2, edge);
                }
            }
            let (x, y) = (x as usize, y as usize);
            self.cell(x / 2, y / 4);
            let p = &mut self.px[y * self.w + x];
            *p = blend(*p, c, a.min(1.0));
        }
    }

    /// One colour from corner to corner, within the clip. Whole cells become background.
    fn fill(&mut self, from: (f32, f32), to: (f32, f32), c: Rgb, a: f32) {
        let (slant, lo, hi) = self.clip;
        // Coarse pictures have half as many rows; an edge between two of them would be grey.
        let row = |v: f32| if self.coarse { (v / 2.0).round() * 2.0 } else { v.round() };
        let (x0, x1, y0, y1) = (from.0.round(), to.0.round(), row(from.1), row(to.1));
        let (mid, tilt) = (self.w as f32 / 2.0, self.tilt);
        let drop = tilt.abs() * mid;
        let within = |v: f32, max: usize| (v.max(0.0) as usize).min(max);
        // Torn by hand: long bites with small teeth.
        let rip = self.rip;
        let tear = |y: f32, end: u32| {
            let y = y.max(0.0) as u32;
            rip * (0.65 * chance(y / 5, end) + 0.35 * chance(y, end + 2))
        };
        for cy in within(y0 - drop, self.h) / 4..within(y1 + drop + 1.0, self.h).div_ceil(4) {
            for cx in within(x0 - rip, self.w) / 2..within(x1 + rip, self.w).div_ceil(2) {
                let cover: [f32; 8] = std::array::from_fn(|k| {
                    let (x, y) = ((cx * 2 + k % 2) as f32, (cy * 4 + k / 2) as f32);
                    let (cut, up) = (x + slant * y, y - tilt * (x - mid));
                    let (x0, x1) = if rip > 0.0 { (x0 - tear(up - y0, 1), x1 + tear(up - y0, 2)) } else { (x0, x1) };
                    let inside = x >= x0 && x < x1 && cut >= lo && cut < hi;
                    if inside { (up - y0 + 1.0).min(y1 - up).clamp(0.0, 1.0) } else { 0.0 }
                });
                let i = cy * (self.w / 2) + cx;
                if !self.used[i] && cover == [1.0; 8] && self.grain == (0.0, 1.0) {
                    self.back[i] = blend(self.back[i], c, a);
                    continue;
                }
                for (k, k_a) in cover.into_iter().enumerate() {
                    self.mix((cx * 2 + k % 2) as i32, (cy * 4 + k / 2) as i32, c, a * k_a);
                }
            }
        }
    }

    /// One colour inside these closed lines, from the row `top` down.
    fn shape(&mut self, lines: &[Vec<(f32, f32)>], top: f32, c: Rgb, a: f32) {
        let ys = || lines.iter().flatten().map(|p| p.1);
        let (y0, y1) = (ys().fold(f32::MAX, f32::min).max(top).max(0.0), ys().fold(0.0, f32::max).min(self.h as f32));
        for y in y0.ceil() as i32..y1.ceil() as i32 {
            for line in lines {
                let mut cuts: Vec<f32> = (0..line.len())
                    .filter_map(|i| {
                        let (p, q, y) = (line[i], line[(i + 1) % line.len()], y as f32);
                        ((p.1 <= y) != (q.1 <= y)).then(|| p.0 + (y - p.1) / (q.1 - p.1) * (q.0 - p.0))
                    })
                    .collect();
                cuts.sort_by(f32::total_cmp);
                for x in cuts.chunks_exact(2).flat_map(|c| c[0].round() as i32..c[1].round() as i32) {
                    self.mix(x, y, c, a);
                }
            }
        }
    }

    /// Printer's dots that grow towards one of the lower corners. `come`: how much of their grain
    /// is there, so that they develop like a photograph.
    fn raster(&mut self, c: Rgb, left: bool, come: f32) {
        const APART: f32 = 5.0;
        let (w, h) = (self.w as f32, self.h as f32);
        if self.dots.0 != left || self.dots.1.is_empty() {
            // They never change, only the window does.
            let all = (0..self.w * self.h).filter_map(|i| {
                let (fx, fy) = ((i % self.w) as f32, (i / self.w) as f32);
                let near = if left { 1.0 - fx / w } else { fx / w };
                let r = (near * 0.7 + fy / h - 1.0) * APART * 0.75;
                let (u, v) = ((fx + fy) / (2.0 * APART), (fx - fy) / (2.0 * APART));
                let d = (u - u.round()).hypot(v - v.round()) * APART * std::f32::consts::SQRT_2;
                let a = (r - d + 0.5).clamp(0.0, 1.0) * 0.16;
                (r > 0.0 && a > 0.0).then_some((i as u32, a))
            });
            self.dots = (left, all.collect());
        }
        let dots = std::mem::take(&mut self.dots);
        for (i, a) in dots.1.iter().filter(|d| come >= 1.0 || chance(d.0, 5) < come) {
            self.mix((*i as usize % self.w) as i32, (*i as usize / self.w) as i32, c, *a);
        }
        self.dots = dots;
    }

    fn letter(&mut self, l: &Letter, at: (f32, f32), size: f32, c: Rgb, p: Paint) {
        if p.ghost <= 0.0 && at.0 >= p.edge + p.soft / 2.0 {
            return; // the voice is not there yet
        }
        l.each(at, size, (p.top, p.bottom), (self.w, self.h, self.tilt), |x, y, sx, sy, ink| {
            let sung = ((p.edge - x as f32) / p.soft + 0.5).clamp(0.0, 1.0);
            let ghost = if p.hollow && sung < 1.0 && p.ghost > 0.0 { p.ghost * l.rim(sx, sy, size) } else { p.ghost * ink };
            let mut a = ghost + (p.a * ink - ghost) * sung;
            if p.holes > 0.0 && chance(x as u32, y as u32 ^ 0x5bd1) < p.holes {
                a *= 0.15;
            }
            let mut color = if sung < 1.0 { blend(p.from, c, sung) } else { c };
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
        let at = (at.0, at.1 + self.tilt * (at.0 + l.w as f32 * size / 2.0 - self.w as f32 / 2.0));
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

/// The colours of everything around the page, taken from the cover like the page's own.
#[derive(Clone, Copy)]
pub struct Inks {
    /// What strips are made of and what is written on them.
    pub strip: Color,
    pub other: Color,
    pub ink: Color,
    /// Dark, with a breath of the strip's colour.
    pub ground: Color,
    /// A strip the voice has not reached.
    pub empty: Color,
    pub paper: Color,
    pub dim: Color,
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
    /// How things move for this song, and a clock that runs as fast as they do.
    pub motion: Motion,
    flow: f32,
    canvas: Canvas,
    drawn: f64,
    /// The colours of the cover, before anything is laid over them.
    clouds: Vec<Rgb>,
    /// Distance and direction from the middle of the record.
    polar: Vec<(f32, f32)>,
    size: (usize, usize),
    /// Ink and paper while the page is all one colour: room for small print.
    pub print: Option<(Color, Color)>,
    /// Letters of headlines.
    type_: HashMap<char, (Arc<Letter>, f32)>,
}

impl Stage {
    /// Take the colours from this cover.
    pub fn tint(&mut self, cover: Option<&RgbImage>, art: &str) {
        if self.art != art
            && let Some(img) = cover
        {
            self.old = std::mem::replace(&mut self.look, Look::new(img));
            self.art = art.into();
            self.turned = self.clock;
        }
    }

    pub fn inks(&self) -> Inks {
        let a = self.look.accent;
        let ground = a.map(|v| v * 0.09);
        let c = |c: Rgb| color(c, 2.0);
        Inks { strip: c(a), other: c(self.look.second), ink: c(a.map(|v| v * 0.1)), ground: c(ground), empty: c(a.map(|v| v * 0.3)), paper: c(PAPER), dim: c(blend(ground, PAPER, 0.52)) }
    }

    /// A headline in the letters of the lyrics, from the left edge of `r` and as high as it.
    /// False if it would be too small to read or needs letters the poster font lacks.
    #[allow(clippy::too_many_arguments)]
    pub fn headline(&mut self, buf: &mut Buffer, r: Rect, text: &str, fg: Color, ground: Color, hollow: bool, cursor: bool, coarse: bool) -> bool {
        let r = r.intersection(buf.area);
        let rgb = |c: Color| if let Color::Rgb(r, g, b) = c { [r, g, b].map(f32::from) } else { WHITE };
        let (mut x, mut last) = (0.0, None);
        let mut letters = vec![];
        for c in text.chars() {
            if c.is_whitespace() {
                (x, last) = (x + SPACE * CAP, None);
                continue;
            }
            if POSTER.glyph_id(c).0 == 0 {
                return false;
            }
            let (l, wide) = self.type_.entry(c).or_insert_with(|| {
                let (l, wide) = Letter::new(c, &POSTER);
                (Arc::new(l), wide)
            });
            if let Some(p) = last.replace(c) {
                x += POSTER.as_scaled(CAP * 1.2).kern(POSTER.glyph_id(p), POSTER.glyph_id(c));
            }
            letters.push((l.clone(), x / CAP));
            x += *wide;
        }
        let (w, h) = (r.width as usize * 2, r.height as usize * 4);
        // Small letters need a dot more between them.
        let wide = x / CAP + if cursor { 0.3 } else { 0.0 };
        let cap = (h as f32 / (1.0 + ABOVE + BELOW)).min((w as f32 - letters.len() as f32) / wide.max(0.1)).floor();
        if cap < if coarse { 14.0 } else { 9.0 } {
            return false;
        }
        let mut c = Canvas { w, h, back: vec![rgb(ground); w * h / 8], px: vec![[0.0; 3]; w * h], used: vec![false; w * h / 8], coarse, ..Canvas::default() };
        let top = ((h as f32 - cap * (1.0 + ABOVE + BELOW)) / 2.0).round();
        let page = (w, h, 0.0);
        let mut at = 0.0;
        for (i, (l, x)) in letters.iter().enumerate() {
            at = (x * cap).round() + i as f32;
            // Whole dots only: soft edges would drown letters this small.
            l.each((at, top), cap / CAP, (0.0, f32::MAX), page, |x, y, _, _, ink| {
                if ink > 0.5 {
                    c.mix(x as i32, y as i32, rgb(fg), if hollow { 0.4 } else { 1.0 });
                }
            });
            at += l.w as f32 * cap / CAP;
        }
        if cursor {
            c.fill((at + 1.0, top + cap * ABOVE), (at + 1.0 + (cap * 0.14).max(2.0), top + cap * (1.0 + ABOVE)), rgb(fg), 1.0);
        }
        c.show(buf, r, coarse);
        true
    }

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
        let m = self.motion;
        self.flow += dt as f32 * m.pace;
        self.sound.hear(db.unwrap_or([-120.0; BANDS]), dt as f32);
        self.tint(cover, art);
        if (self.canvas.w, self.canvas.h) != (w, h) {
            self.canvas = Canvas { w, h, back: vec![[0.0; 3]; w * h / 8], px: vec![[0.0; 3]; w * h], used: vec![false; w * h / 8], ..Canvas::default() };
            self.clouds = vec![[0.0; 3]; w * h / 8];
            self.drawn = -9.0;
        }
        let turn = ease(((self.clock - self.turned) / 1.2) as f32);
        // Six steps a second are enough for clouds.
        if self.clock - self.drawn > 0.16 || turn < 1.0 {
            self.drawn = self.clock;
            self.background(turn);
        }
        self.canvas.used.fill(false);
        self.canvas.back.copy_from_slice(&self.clouds);
        if self.canvas.coarse != coarse {
            (self.canvas.coarse, self.canvas.sign) = (coarse, (0, 0));
        }
        let s = self.flow;
        let (show, coming) = rest(cues, t);
        let mut busy = false;
        if show > 0.0 {
            busy = true;
            self.scene(s, show, about(cues));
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
            let i = cues.partition_point(|c| c.from <= t) - 1;
            let raw = cue.come(t, &m);
            let come = ease(raw);
            // How far a page that pushes is in: it may swing over its place, or slam into it.
            let far = if m.swing { 1.0 + 1.7 * (raw - 1.0).powi(3) + 0.7 * (raw - 1.0).powi(2) } else if m.slam { 1.0 - (1.0 - raw).powi(3) } else { come };
            // While a page comes, the one that it takes the place of is still there.
            let last = i.checked_sub(1).map(|i| &cues[i]).filter(|l| l.joined && raw < 1.0);
            let push = match cue.enter {
                _ if m.grain => (0.0, 0.0),
                Enter::Left => (fw, 0.0),
                Enter::Up => (0.0, fh),
                _ => (0.0, 0.0),
            };
            let by = |k: f32| (push.0 * k, push.1 * k);
            if let Some(m) = cue.mood {
                drift(c, m, s, bass, ((t - cue.from) * 2.0).min((cue.end - t) * 4.0).clamp(0.0, 1.0) as f32, &self.look);
            }
            // A page of one colour lies on top, whether it comes or goes.
            let on_top = last.is_some_and(|l| l.style == Style::Flood) && cue.style != Style::Flood;
            if let Some(l) = last.filter(|_| !on_top) {
                // Under a page of one colour it just stays until it is covered.
                l.draw(c, t, &self.look, &m, bass, by(-far), if m.grain && cue.style != Style::Flood { come } else { 0.0 });
            }
            cue.draw(c, t, &self.look, &m, bass, by(1.0 - far), 0.0);
            if let Some(l) = last.filter(|_| on_top) {
                l.draw(c, t, &self.look, &m, bass, (0.0, 0.0), come);
            }
            busy |= cue.busy(t, &m);
        }
        self.canvas.show(buf, r, coarse);
        self.print = cue.filter(|c| c.style == Style::Flood && t > c.from + m.come && t < c.end - c.leave(&m)).map(|c| c.papers(&self.look)[0]).map(|p| (color(p.map(|v| v * 0.1), 2.0), color(p, 2.0)));
        // Nothing moves: sleep until the next word, or until the clouds take a step.
        let next = cue.and_then(|c| c.words.iter().map(|w| w.at - 0.05).find(|a| *a > t)).unwrap_or(f64::MAX).min(cue.map_or(f64::MAX, |c| c.end - c.leave(&m) - 0.05));
        let still = if show > 0.0 { 0.05 } else { (next - t).clamp(0.033, 0.17) };
        self.pause = Duration::from_secs_f64(if busy && show == 0.0 { 0.033 } else { still });
    }

    /// Four slow clouds of colour, drifting on paths that never line up. Louder is brighter.
    fn background(&mut self, turn: f32) {
        let s = self.flow;
        let (cols, rows) = (self.canvas.w / 2, self.canvas.h / 4);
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
                self.clouds[y * cols + x] = sum.map(|v| v / all * edge * power);
            }
        }
    }

    /// Something goes on behind the record: what suits the song, another every half a minute.
    fn scene(&mut self, s: f32, show: f32, about: Option<Mood>) {
        let Some(m) = about.or(match self.motion.kind {
            Kind::Calm => Some(Mood::Stars),
            Kind::Flow => None,
            Kind::Dance => Some(Mood::Party),
            Kind::Hard => Some(Mood::Embers),
        }) else { return };
        drift(&mut self.canvas, m, s, self.sound.bass(), 0.8 * show, &self.look);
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

fn drift(c: &mut Canvas, m: Mood, s: f32, bass: f32, a: f32, look: &Look) {
    const HEART: [&str; 6] = [".##.##.", "#######", "#######", ".#####.", "..###..", "...#..."];
    let (w, h) = (c.w as f32, c.h as f32);
    let many = (c.w * c.h) as f32;
    let count = match m {
        Mood::Hearts => many / 5200.0,
        Mood::Sea | Mood::Grid => 0.0,
        Mood::Rays => 7.0,
        Mood::Party => 5.0,
        Mood::Hole => many / 480.0,
        Mood::Code => w / 6.0,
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
            Mood::Rain | Mood::Storm => {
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
            Mood::Party => {
                // One shell after the other; the bass makes them bigger.
                let turn = s * 0.5 + i as f32 * 0.2;
                let (n, age) = (noise(i, turn as u32), turn.fract());
                let at = (w * (0.08 + 0.84 * chance(n, 1)), h * (0.12 + 0.45 * chance(n, 2)));
                let color = [look.accent, look.second, PAPER][n as usize % 3];
                if age < 0.25 {
                    fx::line(c, (at.0, h - (h - at.1) * age * 4.0), (at.0, h - (h - at.1) * age * 4.0 + 5.0), 0.4, color, a * 0.8);
                } else {
                    let k = (age - 0.25) / 0.75;
                    fx::sparks(c, (at.0, at.1 + h * 0.1 * k * k), h * (0.2 + 0.08 * bass) * (1.0 - (1.0 - k).powi(3)), 20, n, color, a * (1.0 - k));
                }
            }
            Mood::Hole => {
                // Stars that the middle swallows, faster the nearer they are.
                let k = (r(2) + s * speed * 0.06).fract();
                let (far, turn) = ((1.0 - k * k) * 0.62, r(3) * 6.3 + 5.0 * k * k + s * 0.05);
                let dust = blend(look.accent, WHITE, r(5));
                let (sin, cos) = turn.sin_cos();
                c.dot(w / 2.0 + cos * far * w, h * 0.42 + sin * far * w * 0.5, 0.5 + 0.6 * r(6), dust, a * (k * 5.0).min(1.0) * 0.95);
            }
            Mood::Code => {
                let y = ((r(2) + s * speed * 0.16) % 1.0) * (h + 50.0);
                let x = (i * 6 + 1) as i32;
                fx::code(c, x as u32, y, 14, (i * 97) ^ (((s * 1.5 + r(4)) as u32) << 8), look.accent, a * 0.8);
            }
            Mood::Sea | Mood::Grid => {}
        }
    }
    if m == Mood::Storm {
        let turn = s * 0.4;
        let n = noise(turn as u32, 3);
        fx::bolt(c, w * (0.1 + 0.8 * chance(n, 1)), n, [170.0, 205.0, 255.0], a * (1.0 - turn.fract() * 6.0) * (0.6 + 0.4 * bass));
    }
    if m == Mood::Grid {
        // A floor that comes closer, brighter with the bass.
        let (top, a) = (h * 0.75, a * (0.45 + 0.5 * bass));
        for i in 0..6 {
            let k = (i as f32 + (s * 0.5).fract()) / 6.0;
            let y = top + (h - top) * k * k;
            fx::line(c, (0.0, y), (w, y), 0.3, look.accent, a * k);
        }
        for i in -9..=9 {
            let x = i as f32 / 9.0;
            fx::line(c, (w / 2.0 + x * w * 0.35, top), (w / 2.0 + x * w * 1.3, h), 0.3, look.second, a * 0.7);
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
        assert!(c.iter().all(|c| c.words.len() <= 6));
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
            let rows = c.plan(w, h, Set::Block);
            assert_eq!(rows.iter().map(|r| r.0.len()).sum::<usize>(), 5);
            assert!(rows.iter().all(|r| width(r.0) * r.1 < w) && rows.iter().map(|r| r.1).sum::<f32>() * LINE < h);
        }
        assert!(c.plan(400.0, 160.0, c.set).len() < c.plan(60.0, 300.0, c.set).len());
    }

    #[test]
    fn words_mean_what_they_say() {
        assert_eq!(meaning("Yağmurlar"), (Act::Wave, Some(Mood::Rain)));
        assert_eq!(meaning("falling,"), (Act::Fall, None));
        assert_eq!(meaning("kırıldı").0, Act::Break);
        let loud = |text: &str| cues(&lyrics("en", &[&text.split(' ').enumerate().map(|(i, w)| (i as f64 * 0.4, w)).collect::<Vec<_>>()]))[0].words.iter().map(|w| w.loud).collect::<Vec<_>>();
        assert_eq!(loud("it's you and love"), [0, 0, 0, 104]);
        assert_eq!(loud("don't you wonder"), [0, 0, 6]);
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
                    s.motion = crate::feel::Feel { kind: crate::feel::KINDS[i / 3 % 4], bpm: None }.motion();
                    s.draw(&mut b, area, i as f64 * 0.17, &c, Some([-20.0; BANDS]), Some(&cover), "x", coarse);
                    assert!(s.canvas.px.iter().flatten().all(|v| v.is_finite() && *v >= -0.5 && *v <= 256.0));
                    assert!(s.pause >= Duration::from_millis(30) && s.pause <= Duration::from_millis(200));
                }
            }
        }
    }

    #[test]
    fn a_sung_word_is_bright_and_an_unsung_one_is_not() {
        let mut c = cues(&lyrics("en", &[&[(5.0, "hello")]]));
        assert_eq!(c[0].style, Style::Flood);
        c[0].style = Style::Open;
        let area = Rect::new(0, 0, 60, 16);
        let (mut s, mut b) = (Stage::default(), Buffer::empty(area));
        let mut peak = |t| {
            s.draw(&mut b, area, t, &c, None, None, "", false);
            s.canvas.used.iter().enumerate().filter(|u| *u.1).map(|(i, _)| light(&s.canvas.px[(i / 60 * 4 + 1) * 120 + i % 60 * 2])).fold(0.0, f32::max)
        };
        let before = peak(4.9);
        assert!(before > 60.0 && before < 200.0, "{before}");
        assert!(peak(6.5) > 230.0);
    }

    #[test]
    fn a_line_looks_the_same_whenever_it_comes_back() {
        let chorus: Vec<(f64, &str)> = "ben sana ne yaptım söyle".split(' ').enumerate().map(|(i, w)| (i as f64 * 0.4, w)).collect();
        let later: Vec<(f64, &str)> = chorus.iter().map(|w| (w.0 + 60.0, w.1)).collect();
        let c = cues(&lyrics("tr", &[&chorus, &later]));
        assert_eq!((c[0].seed, c[0].style, c[0].set, c[0].icon), (c[1].seed, c[1].style, c[1].set, c[1].icon));
        // Sung twice in a row, the second time is louder.
        let twice: Vec<(f64, &str)> = chorus.iter().map(|w| (w.0 + 2.5, w.1)).collect();
        let c = cues(&lyrics("tr", &[&chorus, &twice]));
        assert!(c[0].style != Style::Flood && c[1].style == Style::Flood && c[0].joined);
    }

    #[test]
    fn no_word_is_left_alone() {
        let words = |text: &str| text.split(' ').enumerate().map(|(i, w)| (i as f64, i as f64 + 0.9, (w.chars().count(), false))).collect::<Vec<_>>();
        assert_eq!(pages(&words("gözlerim yine yolunu gözlüyor"), &[]), [0..2, 2..4]);
        assert_eq!(pages(&words("sen bize gelin gelesin"), &[]).len(), 1);
        assert_eq!(pages(&words("supercalifragilisticexpialidocious"), &[]).len(), 1);
        assert!(pages(&[], &[]).is_empty());
        // A long breath parts them all the same.
        assert_eq!(pages(&[(0.0, 0.5, (3, false)), (4.0, 4.5, (3, false))], &[]), [0..1, 1..2]);
        // Words in brackets stay together.
        assert_eq!(pages(&words("You, moonlight (you're the moonlight)"), &[PLAIN, PLAIN, TORN, TORN, PLAIN]), [0..2, 2..5]);
    }

    #[test]
    fn pages_end_where_a_thought_does() {
        let cut = |lang: &str, text: &str| {
            let words: Vec<(f64, &str)> = text.split(' ').enumerate().map(|(i, w)| (1.0 + i as f64 * 0.45, w)).collect();
            cues(&lyrics(lang, &[&words])).iter().map(|c| c.words.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" ")).collect::<Vec<_>>().join(" | ")
        };
        for (lang, text, want) in [
            ("tr", "sen gittin gideli bir gün bile gülmedim", "SEN GİTTİN GİDELİ | BİR GÜN BİLE GÜLMEDİM"),
            ("tr", "seni çok sevdim ama sen beni hiç anlamadın", "SENİ ÇOK SEVDİM | AMA SEN BENİ HİÇ ANLAMADIN"),
            ("tr", "gözlerinin rengi benim için bir deniz gibi", "GÖZLERİNİN RENGİ | BENİM İÇİN BİR DENİZ GİBİ"),
            ("en", "I was dancing in the dark with you in my arms", "I WAS DANCING IN THE DARK | WITH YOU IN MY ARMS"),
            ("en", "hello darkness my old friend", "HELLO DARKNESS | MY OLD FRIEND"),
        ] {
            assert_eq!(cut(lang, text), want);
        }
    }

    #[test]
    fn a_leaning_page_covers_as_much_as_a_straight_one() {
        let count = |tilt: f32| {
            let mut c = Canvas { w: 120, h: 64, back: vec![[0.0; 3]; 960], px: vec![[0.0; 3]; 7680], used: vec![false; 960], tilt, ..Canvas::default() };
            c.fill((20.0, 20.0), (100.0, 40.0), WHITE, 1.0);
            (0..7680).map(|i| if c.used[i / 120 / 4 * 60 + i % 120 / 2] { c.px[i][0] } else { c.back[i / 120 / 4 * 60 + i % 120 / 2][0] }).sum::<f32>() / 255.0
        };
        assert_eq!(count(0.0), 1600.0);
        assert!((count(0.1) - 1600.0).abs() < 40.0, "{}", count(0.1));
    }

    #[test]
    fn a_page_of_one_colour_is_rare_and_covers_everything() {
        let lines: Vec<Vec<(f64, &str)>> = (0..20).map(|i| vec![(1.0 + i as f64 * 2.0, "hey"), (1.4 + i as f64 * 2.0, "you")]).collect();
        let c = cues(&lyrics("en", &lines.iter().map(Vec::as_slice).collect::<Vec<_>>()));
        let floods: Vec<f64> = c.iter().filter(|c| c.style == Style::Flood).map(|c| c.from).collect();
        assert!(floods.len() > 2 && floods.windows(2).all(|f| f[1] - f[0] > AGAIN));
        let area = Rect::new(0, 0, 60, 16);
        let (mut s, mut b) = (Stage::default(), Buffer::empty(area));
        s.draw(&mut b, area, floods[1] + s.motion.come + 0.05, &c, None, None, "", false);
        assert!(s.canvas.back.iter().all(|p| light(p) > 120.0));
    }

    /// A page that comes with this effect, its first word half a second after the page.
    fn page_with(fx: Fx, line: &str) -> Vec<Cue> {
        let words: Vec<(f64, &str)> = line.split(' ').enumerate().map(|(i, w)| (1.0 + i as f64 * 0.4, w)).collect();
        let mut c = cues(&lyrics("tr", &[&words]));
        for c in &mut c {
            (c.enter, c.meant, c.style, c.from, c.plays) = (Enter::Play, Some(fx), Style::Open, c.words[0].at - 0.6, true);
        }
        c
    }

    #[test]
    fn every_effect_brings_every_letter_home() {
        let page = (300.0, 120.0);
        for fx in fx::ALL {
            for i in 0..9 {
                let spot = |seed| fx::Spot { at: (20.0 + 30.0 * i as f32, 60.0), cap: 30.0, i, n: 9, seed, twin: 50.0, page };
                let q = fx.pose(1.0, &spot(noise(i as u32, 5)), 1.3);
                assert!(q.by.0.abs() < 0.01 && q.by.1.abs() < 0.01 && (q.size - 1.0).abs() < 0.001 && q.a > 0.999 && q.sign.is_none() && q.holes < 0.001 && q.split < 0.001 && !q.cursor, "{fx:?} {i}: {:?} {} {}", q.by, q.size, q.a);
            }
            for i in 0..600 {
                let k = fx.when((i * 7 % 300) as f32, (i % 120) as f32, page, 9);
                assert!((0.0..1.0).contains(&k), "{fx:?}");
            }
        }
        // Each has its occasion: a kind of song or something that is sung about.
        let moods = [Mood::Rain, Mood::Embers, Mood::Rays, Mood::Sea, Mood::Storm, Mood::Party, Mood::Grid, Mood::Code, Mood::Hole];
        let meant: Vec<Fx> = moods.into_iter().filter_map(|m| Fx::meant(Some(m), [].into_iter())).chain([Act::Break, Act::Rush, Act::Fall].into_iter().filter_map(|a| Fx::meant(None, [a].into_iter()))).collect();
        let used = |fx: &Fx| meant.contains(fx) || fx::SAID.iter().any(|s| s.1 == *fx) || crate::feel::KINDS.iter().any(|k| (0..fx::PAIRS * 2).any(|i| Fx::come(*k, i) == *fx));
        assert!(fx::ALL.iter().all(used));
    }

    #[test]
    fn a_page_looks_the_same_whatever_it_came_with() {
        let cover = RgbImage::from_pixel(8, 8, image::Rgb([90, 40, 160]));
        let area = Rect::new(0, 0, 70, 18);
        let draw = |fx, to: f64| {
            let (c, mut s, mut b) = (page_with(fx, "never gonna stop"), Stage::default(), Buffer::empty(area));
            (0..=((to - 0.3) * 30.0) as u32).for_each(|i| s.draw(&mut b, area, 0.3 + i as f64 / 30.0, &c, None, Some(&cover), "x", false));
            (b, s)
        };
        let (want, _) = draw(Fx::Wipe, 1.3);
        for fx in fx::ALL {
            assert!(draw(fx, 1.3).0 == want, "{fx:?} leaves something behind");
            // On its way it is something else, and nothing is out of range.
            let (b, s) = draw(fx, 0.55);
            assert!(b != want && s.canvas.px.iter().flatten().all(|v| v.is_finite() && *v >= -0.5 && *v <= 256.0), "{fx:?}");
        }
    }

    #[test]
    fn words_are_taken_as_they_are_meant() {
        let one = |line: &str| {
            let words: Vec<(f64, &str)> = line.split(' ').enumerate().map(|(i, w)| (1.0 + i as f64 * 0.4, w)).collect();
            let c = cues(&lyrics("tr", &[&words]));
            (c.iter().find_map(|c| c.mood), c.iter().find_map(|c| c.icon), c.iter().find_map(|c| c.meant))
        };
        for l in ["deli gibi sevmedim", "unutma beni", "sakın ağlama", "korkma sönmez", "o zaman gel", "her zaman böyle", "canım gülüm", "yerin altından", "yola döndüm", "sağ sol yok", "ateş değil bu", "please don't cry", "kırmızı gül", "bugün gel", "koşulsuz"] {
            assert_eq!(one(l), (None, None, None), "{l}");
        }
        assert_eq!(one("yağmur yağar"), (Some(Mood::Rain), Some(Icon::Drop), Some(Fx::Rain)));
        assert_eq!(one("yandım yine"), (Some(Mood::Embers), Some(Icon::Flame), Some(Fx::Burn)));
        assert_eq!(one("ağladım durdum").0, Some(Mood::Rain));
        assert_eq!(one("zaman geçti").1, Some(Icon::Clock));
        assert_eq!(one("sana mektup").2, Some(Fx::Typewriter));
        assert_eq!(one("kalbime aşkıma").0, Some(Mood::Hearts));
    }

    #[test]
    fn a_song_keeps_to_its_own_effects() {
        // Breaths between the lines, and nothing in them that could be drawn.
        let all: Vec<Vec<(f64, &str)>> = (0..20).map(|i| ["bana", "anlat", ["biraz", "hemen", "yine", "öyle"][i % 4], ["geldim", "durdum", "sordum", "baktım", "kaldım"][i % 5]].iter().enumerate().map(|(k, w)| (i as f64 * 4.0 + 2.0 + k as f64 * 0.4, *w)).collect()).collect();
        let c = cues(&lyrics("tr", &all.iter().map(|l| &l[..]).collect::<Vec<_>>()));
        for kind in crate::feel::KINDS {
            let mut used: Vec<Fx> = vec![];
            c.iter().filter(|c| c.enter == Enter::Play).map(|c| c.meant.unwrap_or(Fx::come(kind, c.pick))).for_each(|f| if !used.contains(&f) { used.push(f) });
            assert!((1..=2).contains(&used.len()), "{kind:?} {used:?}");
        }
        assert_eq!(about(&c), None);
    }

    /// What real songs come with, and because of which words:
    /// KEEP=folder cargo test occasions -- --ignored --nocapture
    #[test]
    #[ignore]
    fn occasions() {
        let (mut why, mut pages, mut own, mut behind) = (HashMap::<String, usize>::new(), 0, 0, HashMap::<String, usize>::new());
        for f in std::fs::read_dir(std::env::var("KEEP").unwrap()).unwrap() {
            let Ok(l) = serde_json::from_slice::<Lyrics>(&std::fs::read(f.unwrap().path()).unwrap()) else { continue };
            let c = cues(&l);
            *behind.entry(format!("{:?}", about(&c))).or_default() += 1;
            for c in c {
                pages += 1;
                let text = c.words.iter().map(|w| w.text.to_lowercase()).collect::<Vec<_>>().join(" ");
                match c.meant.filter(|_| c.enter == Enter::Play) {
                    Some(f) => *why.entry(format!("{f:?}: {text}")).or_default() += 1,
                    None => own += usize::from(c.enter == Enter::Play),
                }
            }
        }
        println!("{pages} pages, {own} with the song's own effect, {} because of a word; behind the record {behind:?}", why.values().sum::<usize>());
        let mut why: Vec<_> = why.into_iter().collect();
        why.sort();
        why.iter().for_each(|(w, n)| println!("{n:3} {w}"));
    }

    /// No effect may make a word late: it is readable before the voice gets to it, however close
    /// the lines follow on each other.
    #[test]
    fn effects_keep_time() {
        let cover = RgbImage::from_pixel(8, 8, image::Rgb([90, 40, 160]));
        let area = Rect::new(0, 0, 70, 18);
        let words = [(1.0, "never"), (1.25, "gonna"), (1.5, "stop"), (1.8, "falling")];
        let next = [(2.1, "never"), (2.3, "say"), (2.6, "goodbye")];
        let c = cues(&lyrics("en", &[&words, &next]));
        assert!(c.windows(2).all(|p| p[1].from - p[0].words.last().unwrap().end < 0.25 && !p[0].goes()));
        assert_eq!(c[1].landed(c[1].words[0].at, c[1].from), 1.0);
        for c in &c {
            assert!(c.words.iter().all(|w| c.landed(w.at, (w.at - fx::AHEAD).max(c.from) + 1e-6) == 1.0));
        }
        // Not only on paper: nothing of an effect is left on the page by then.
        for from in [0.94, 0.3] {
            let draw = |enter, fx, t: f64| {
                let mut c = cues(&lyrics("en", &[&words]));
                c.truncate(1);
                (c[0].enter, c[0].meant, c[0].style, c[0].from, c[0].mood) = (enter, fx, Style::Open, from, None);
                let (mut s, mut b) = (Stage::default(), Buffer::empty(area));
                s.draw(&mut b, area, t, &c, None, Some(&cover), "x", false);
                b
            };
            let last = cues(&lyrics("en", &[&words]))[0].words.last().unwrap().at - fx::AHEAD + 0.01;
            let want = draw(Enter::Cut, None, last.max(from + 0.1));
            for fx in fx::ALL {
                assert!(draw(Enter::Play, Some(fx), last.max(from + 0.1)) == want, "{fx:?} from {from}");
            }
        }
    }

    /// How many words of real songs come too late to be read, now and as it first was:
    /// KEEP=folder cargo test late_words -- --ignored --nocapture
    #[test]
    #[ignore]
    fn late_words() {
        let (mut all, mut now, mut first, mut pages, mut plays) = (0, 0, 0, 0, 0);
        for f in std::fs::read_dir(std::env::var("KEEP").unwrap()).unwrap() {
            let Ok(l) = serde_json::from_slice::<Lyrics>(&std::fs::read(f.unwrap().path()).unwrap()) else { continue };
            for c in cues(&l) {
                pages += 1;
                let play = c.enter == Enter::Play;
                plays += usize::from(play && c.landed(c.words.last().unwrap().at, c.from) < 1.0);
                for w in &c.words {
                    all += 1;
                    let t = (w.at - 0.1).max(c.from);
                    now += usize::from(play && c.landed(w.at, t) < 1.0);
                    first += usize::from(play && (t - c.from) < (w.at - c.from).clamp(0.22, 0.8));
                }
            }
        }
        println!("{all} words, still on their way 0.1 s before they are sung: {now}, at first {first}; {plays} of {pages} pages come with an effect");
    }

    /// Look at the effects: cargo test effects -- --ignored, then see target/pictures/fx-*.png.
    #[test]
    #[ignore]
    fn effects() {
        let cover = RgbImage::from_fn(96, 96, |x, y| image::Rgb([200 - x as u8, 60 + y as u8, 90 + (x + y) as u8 / 2]));
        let area = Rect::new(0, 0, 110, 26);
        std::fs::create_dir_all("target/pictures").unwrap();
        let (w, h) = (area.width as u32 * 2, area.height as u32 * 4);
        let rgb = |c: Color| if let Color::Rgb(r, g, b) = c { image::Rgb([r, g, b]) } else { image::Rgb([0; 3]) };
        let shot = |img: &mut RgbImage, b: &Buffer, left: u32, top: u32| {
            for (x, y) in (0..w).flat_map(|x| (0..h).map(move |y| (x, y))) {
                let cell = &b[((x / 2) as u16, (y / 4) as u16)];
                let mask = OCTANTS.iter().position(|o| cell.symbol().starts_with(*o)).unwrap_or(0);
                img.put_pixel(left + x, top + y, rgb(if mask >> (y % 4 * 2 + x % 2) & 1 == 1 { cell.fg } else { cell.bg }));
            }
        };
        for (part, all) in fx::ALL.chunks(8).enumerate() {
            let mut img = RgbImage::from_pixel(4 * (w + 4), 8 * (h + 4), image::Rgb([255; 3]));
            for (row, fx) in all.iter().enumerate() {
                for (col, at) in [0.08, 0.18, 0.3, 0.45].into_iter().enumerate() {
                    let (c, mut s, mut b) = (page_with(*fx, "yolun sonu görünüyor"), Stage::default(), Buffer::empty(area));
                    s.draw(&mut b, area, 0.4 + at, &c, None, Some(&cover), "x", false);
                    shot(&mut img, &b, col as u32 * (w + 4), row as u32 * (h + 4));
                }
            }
            img.save(format!("target/pictures/fx-{part}.png")).unwrap();
        }
        // What goes on behind the record.
        let mut img = RgbImage::from_pixel(3 * (w + 4), 4 * (h + 4), image::Rgb([255; 3]));
        for (row, kind) in crate::feel::KINDS.into_iter().enumerate() {
            for part in 0..3 {
                let (mut s, mut b) = (Stage::default(), Buffer::empty(area));
                s.motion = crate::feel::Feel { kind, bpm: None }.motion();
                (s.clock, s.last, s.flow) = (4.0 + 30.0 * part as f64, 4.0, 7.3);
                (0..30).for_each(|i| s.draw(&mut b, area, 4.0 + i as f64 / 30.0, &[], Some([-20.0; BANDS]), Some(&cover), "x", false));
                shot(&mut img, &b, part * (w + 4), row as u32 * (h + 4));
            }
        }
        img.save("target/pictures/fx-scenes.png").unwrap();
    }

    /// Cost of the effects: cargo test --profile quick effect_speed -- --ignored --nocapture
    #[test]
    #[ignore]
    fn effect_speed() {
        let area = Rect::new(0, 0, 169, 38);
        let cover = RgbImage::from_fn(128, 128, |x, y| image::Rgb([x as u8, y as u8, 90]));
        let run = |name: String, c: &[Cue], s: &mut Stage, from: f64, n: u32| {
            let (mut old, mut new, mut cells, mut took, mut worst) = (Buffer::empty(area), Buffer::empty(area), 0, 0.0, 0f64);
            for i in 0..n {
                new.reset();
                let at = std::time::Instant::now();
                s.draw(&mut new, area, from + i as f64 / 30.0, c, Some([-20.0 - (i % 9) as f32; BANDS]), Some(&cover), "x", false);
                let ms = at.elapsed().as_secs_f64() * 1000.0;
                (took, worst) = (took + ms, worst.max(ms));
                cells += old.diff(&new).len();
                std::mem::swap(&mut old, &mut new);
            }
            println!("{name:22} {:.2} ms, worst {worst:.2} ms, {} cells", took / n as f64, cells / n as usize);
        };
        for fx in fx::ALL {
            run(format!("{fx:?}"), &page_with(fx, "never gonna give you up"), &mut Stage::default(), 0.4, 24);
        }
        for kind in crate::feel::KINDS {
            for part in 0..3 {
                let mut s = Stage { clock: 4.0 + 30.0 * part as f64, last: 4.0, flow: 7.3, motion: crate::feel::Feel { kind, bpm: None }.motion(), ..Default::default() };
                run(format!("record {kind:?} {part}"), &[], &mut s, 4.0, 60);
            }
        }
    }

    /// Time per picture: cargo test --profile quick speed -- --ignored --nocapture
    #[test]
    #[ignore]
    fn speed() {
        use ratatui::backend::{Backend, CrosstermBackend};
        let area = Rect::new(0, 0, 169, 38);
        let cover = RgbImage::from_fn(128, 128, |x, y| image::Rgb([x as u8, y as u8, 90]));
        for (name, line) in [("record", ""), ("plain words", "never gonna give you up"), ("hearts", "seni çok seviyorum"), ("rays", "güneş parlıyor"), ("strip", "ben sana ne yaptım söyle"), ("flood", "hey sen"), ("melting", "hey sen")] {
            let words: Vec<(f64, &str)> = line.split(' ').filter(|w| !w.is_empty()).enumerate().map(|(i, w)| (if name == "melting" { 2.0 } else { 1.0 } + i as f64 * 0.4, w)).collect();
            let c = if words.is_empty() { vec![] } else { cues(&lyrics("tr", &[&words])) };
            let (mut s, mut old, mut new) = (Stage::default(), Buffer::empty(area), Buffer::empty(area));
            if name == "melting" {
                s.motion = crate::feel::Feel { kind: crate::feel::Kind::Calm, bpm: None }.motion();
            }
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

    /// Where the lines of real songs are parted: KEEP=folder cargo test breaks -- --ignored --nocapture
    #[test]
    #[ignore]
    fn breaks() {
        for f in std::fs::read_dir(std::env::var("KEEP").unwrap()).unwrap().flatten() {
            let Ok(l) = serde_json::from_slice::<Lyrics>(&std::fs::read(f.path()).unwrap()) else { continue };
            let c = cues(&l);
            for l in l.lines.iter().filter(|l| l.at >= 0.0) {
                let on: Vec<String> = c.iter().filter(|c| l.words.iter().any(|w| w.0 == c.words[0].at)).map(|c| c.words.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" ")).collect();
                if on.len() > 1 {
                    println!("{}", on.join(" | "));
                }
            }
        }
    }

    /// Look at every effect: cargo test pictures -- --ignored, then see target/pictures.
    #[test]
    #[ignore]
    fn pictures() {
        let words = "ateşler yandı|kar yağıyor|yağmurda ağladım|deniz dalgalı|gece yıldızlar|güneş parlıyor|düştü yere|uçuyor kuşlar|kırıldı kalbim|titriyor ellerim|unut gitti|dans ediyor|koştu sana|kocaman dünya|seni seviyorum|never gonna give you up|ben sana ne yaptım söyle|zaman geçiyor|gözlerin aklımda|evim nerede|hey sen|mutlu değilim|kalbim kırıldı|hadi gel artık yanıma";
        // COVER=file: with the colours of a real one.
        let real = std::env::var("COVER").ok().map(|f| image::open(f).unwrap().thumbnail_exact(128, 128).to_rgb8());
        let cover = real.unwrap_or_else(|| RgbImage::from_fn(96, 96, |x, y| image::Rgb([200 - x as u8, 60 + y as u8, 90 + (x + y) as u8 / 2])));
        let area = Rect::new(0, 0, 169, 38);
        std::fs::create_dir_all("target/pictures").unwrap();
        for (n, line) in words.split('|').enumerate() {
            let words: Vec<(f64, &str)> = line.split(' ').enumerate().map(|(i, w)| (1.0 + i as f64 * 0.7, w)).collect();
            let c = cues(&lyrics("tr", &[&words]));
            for (k, at) in [0.45, 1.75, 2.6].into_iter().enumerate() {
                let (mut s, mut b) = (Stage::default(), Buffer::empty(area));
                (0..=30).for_each(|i| s.draw(&mut b, area, at - 1.0 + i as f64 / 30.0, &c, Some([-20.0; BANDS]), Some(&cover), "x", false));
                let rgb = |c: Color| if let Color::Rgb(r, g, b) = c { image::Rgb([r, g, b]) } else { image::Rgb([0; 3]) };
                let img = RgbImage::from_fn(169 * 2 * 3, 38 * 4 * 3, |x, y| {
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
