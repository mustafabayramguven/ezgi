//! Ways for a page of words to come and to go: every effect of tarang (github.com/vyrx-dev/tarang,
//! after TerminalTextEffects), written anew for big letters made of dots and for the fraction of a
//! second that a song leaves between two lines.
//!
//! Some uncover the page in an order of their own (`when`), the others move, turn or swap its
//! letters (`pose`). Both only cost something while the page is on its way.
use super::*;
use crate::feel::Kind;
use std::f32::consts::{PI, TAU};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Fx {
    // Uncover the page.
    Wipe,
    Sweep,
    Beams,
    Burn,
    Smoke,
    Laser,
    Waves,
    Rain,
    Spotlights,
    Grid,
    Vhs,
    Thunder,
    Matrix,
    Print,
    // Move its letters.
    Scattered,
    Expand,
    MiddleOut,
    Slide,
    Slice,
    Pour,
    Spray,
    Volley,
    Overflow,
    Rings,
    Swarm,
    Fireworks,
    Balls,
    Bubbles,
    Crumble,
    Unstable,
    Hole,
    Swap,
    // Change them where they stand.
    Decrypt,
    Binary,
    Typewriter,
    Random,
    Highlight,
    Shift,
}
use Fx::*;

#[cfg(test)]
pub const ALL: [Fx; 38] = [
    Wipe, Sweep, Beams, Burn, Smoke, Laser, Waves, Rain, Spotlights, Grid, Vhs, Thunder, Matrix, Print, Scattered, Expand, MiddleOut, Slide, Slice, Pour, Spray, Volley, Overflow, Rings, Swarm, Fireworks, Balls, Bubbles, Crumble, Unstable, Hole, Swap, Decrypt, Binary,
    Typewriter, Random, Highlight, Shift,
];

/// What goes together: a song keeps to one pair of its kind from beginning to end, the first of
/// the two most of the time. Nothing here tells a story of its own; that is left to the words.
pub const PAIRS: usize = 3;
const COME: [[[Fx; 2]; PAIRS]; 4] = [
    [[Smoke, Random], [Waves, Random], [Highlight, Random]],
    [[Wipe, Sweep], [Slide, MiddleOut], [Sweep, Highlight]],
    [[Balls, Expand], [Slide, Balls], [Expand, Highlight]],
    [[Slice, Slide], [Spray, Slice], [Unstable, Slice]],
];

/// Effects that say something, and the words (as in `HINTS`) that call for them.
pub const SAID: [(&str, Fx); 19] = [
    ("sır. sırrı sırlar gizli şifre secret hidden mystery", Decrypt),
    ("sayılar numara number", Binary),
    ("mektup yazdım yazdın yazıyor kalem defter letter. letters write. writing wrote", Typewriter),
    ("gazete kitap newspaper headline", Print),
    ("film. filmi filmler kaset radyo televizyon video radio tape. movie", Vhs),
    ("kelebek arı. arılar sürü kuşlar birds butterfl bee. bees", Swarm),
    ("dağıl saçıl savrul rüzgar rüzgâr wind. winds scatter", Scattered),
    ("değiş change", Swap),
    ("pervane girdap spin. spinning whirl", Rings),
    ("kurşun vurdu vurul silah bullet gun. guns shoot shot.", Volley),
    ("bıçak kesti keser hançer knife blade", Slice),
    ("gökkuşağı renkl renkler rainbow colors colours", Shift),
    ("sahne spotlight stage.", Spotlights),
    ("toz. tozu toprak kum. kumsal dust sand.", Crumble),
    ("taşar taştı sel. flood overflow", Overflow),
    ("köpük balon bubble balloon", Bubbles),
    ("bomba patla explo bomb boom.", Unstable),
    ("lazer laser", Laser),
    ("büyü koca. kocaman sonsuz big. huge infinite", Expand),
];

/// Seconds an effect lasts at most.
pub const LONG: f64 = 0.5;
/// With less time than this a word is simply there, and a page simply goes.
pub const SHORT: f64 = 0.12;
/// Every word stands still this long before it is sung: it has to be read first.
pub const AHEAD: f64 = 0.2;

/// How a letter stands on its way.
pub struct Pose {
    pub by: (f32, f32),
    pub size: f32,
    pub a: f32,
    /// Another sign in its place.
    pub sign: Option<u32>,
    /// How much of the effect's own colour it has.
    pub heat: f32,
    pub holes: f32,
    /// Its upper half this far to the left, the lower one to the right.
    pub split: f32,
    /// Another colour than the effect's, 0 to 1 through those of the cover.
    pub hue: Option<f32>,
    pub cursor: bool,
}

/// A letter at home: its middle, its number on the page and how many there are.
pub struct Spot {
    pub at: (f32, f32),
    pub cap: f32,
    pub i: usize,
    pub n: usize,
    pub seed: u32,
    /// Middle of the letter it changes places with.
    pub twin: f32,
    pub page: (f32, f32),
}

fn back(p: f32) -> f32 {
    1.0 + 2.2 * (p - 1.0).powi(3) + 1.2 * (p - 1.0).powi(2)
}

fn quick(p: f32) -> f32 {
    1.0 - (1.0 - p).powi(4)
}

fn bounce(p: f32) -> f32 {
    let p = p * 2.75;
    let hop = |at: f32, low: f32| (p - at).powi(2) + low;
    match p {
        p if p < 1.0 => p * p,
        p if p < 2.0 => hop(1.5, 0.75),
        p if p < 2.5 => hop(2.25, 0.9375),
        _ => hop(2.625, 0.984_375),
    }
}

/// Noise without edges, 0 to 1.
fn cloud(x: f32, y: f32, seed: u32) -> f32 {
    let (i, j) = (x.floor(), y.floor());
    let (u, v) = (ease(x - i), ease(y - j));
    let at = |a: f32, b: f32| chance((i + a) as i32 as u32 ^ seed, (j + b) as i32 as u32);
    let row = |b: f32| at(0.0, b) + (at(1.0, b) - at(0.0, b)) * u;
    row(0.0) + (row(1.0) - row(0.0)) * v
}

impl Fx {
    /// What a word itself calls for.
    pub fn said(word: &str) -> Option<Fx> {
        SAID.iter().find(|s| starts(word, s.0)).map(|s| s.1)
    }

    /// What suits the meaning of a page, if one of its words can be seen that way.
    pub fn meant(mood: Option<Mood>, acts: impl Iterator<Item = Act>) -> Option<Fx> {
        acts.into_iter()
            .find_map(|a| match a {
                Act::Break => Some(Unstable),
                Act::Rush => Some(Slide),
                Act::Fall => Some(Pour),
                _ => None,
            })
            .or_else(|| match mood? {
                Mood::Rain => Some(Rain),
                Mood::Embers => Some(Burn),
                Mood::Rays => Some(Beams),
                Mood::Sea => Some(Waves),
                Mood::Storm => Some(Thunder),
                Mood::Party => Some(Fireworks),
                Mood::Grid => Some(Grid),
                Mood::Code => Some(Matrix),
                Mood::Hole => Some(Hole),
                // What drifts behind these says enough.
                Mood::Hearts | Mood::Stars | Mood::Snow => None,
            })
    }

    /// `pick`: the song's pair, times two, plus which of it.
    pub fn come(kind: Kind, pick: usize) -> Fx {
        COME[kind as usize][pick / 2 % PAIRS][pick % 2]
    }

    /// Does it uncover the page? Else it moves the letters.
    pub fn covers(self) -> bool {
        (self as u8) < Scattered as u8
    }

    /// The colour of its edge, its sparks and its hot letters.
    pub fn heat(self, look: &Look) -> Rgb {
        match self {
            Burn | Unstable | Laser => [255.0, 150.0, 50.0],
            Smoke | Crumble => [150.0, 150.0, 155.0],
            Rain | Waves | Thunder => [150.0, 200.0, 255.0],
            Matrix | Binary | Decrypt => [120.0, 235.0, 130.0],
            Swap => [235.0, 80.0, 65.0],
            Vhs | Spotlights | Print | Typewriter | Highlight => WHITE,
            _ => look.accent,
        }
    }

    /// When a dot is uncovered, 0 to 1.
    pub fn when(self, x: f32, y: f32, (w, h): (f32, f32), seed: u32) -> f32 {
        let (u, v) = (x / w, y / h);
        let far = |a: f32, b: f32| ((x - a * w).powi(2) + (y - b * h).powi(2)).sqrt() / w.hypot(h);
        let col = |n: f32| chance((x / n) as u32, seed);
        let k = match self {
            Wipe => (u + v) / 2.0,
            Sweep => 1.0 - u + 0.04 * (v * 9.0).sin(),
            Beams => {
                // Every row has a beam of its own, from one side or the other.
                let row = (y / 12.0) as u32;
                let u = if noise(row, seed) & 1 == 0 { u } else { 1.0 - u };
                0.35 * chance(row, seed ^ 7) + 0.65 * u
            }
            Burn => 0.72 * (1.0 - v) + 0.28 * cloud(x / 7.0, y / 9.0, seed),
            Smoke => 0.8 * far(chance(seed, 1), 1.0) + 0.35 * cloud(x / 12.0, y / 12.0, seed),
            Laser => 0.9 * u + 0.1 * v,
            Waves => 1.7 * far(0.5, 0.5) + 0.05 * (far(0.5, 0.5) * 60.0).sin() + 0.05,
            Rain => 0.5 * col(2.0) + 0.5 * v,
            Spotlights => (0..3).map(|i| 2.2 * far((i as f32 + 0.2 + 0.6 * chance(seed, i)) / 3.0, 0.25 + 0.5 * chance(seed, i + 3))).fold(1.0, f32::min),
            Grid => chance((x / 10.0) as u32 ^ seed, (y / 8.0) as u32),
            Vhs => 0.8 * chance((y / 3.0) as u32, seed) + 0.2 * u,
            Thunder => 0.9 * (u - 0.3 - 0.4 * chance(seed, 1)).abs() + 0.1 * chance(x as u32, y as u32),
            Matrix => 0.45 * col(4.0) + 0.55 * v,
            // Two lines of dots at a time, like the head of an old printer.
            _ => ((v * 5.0).floor() + u) / 5.0,
        };
        k.clamp(0.0, 0.999)
    }

    /// Where a letter is when `p` of its way home is done. `s`: seconds, for what flickers.
    pub fn pose(self, p: f32, l: &Spot, s: f32) -> Pose {
        let (w, h) = l.page;
        let r = |k: u32| chance(l.seed, k);
        let order = l.i as f32 / l.n.max(2).saturating_sub(1) as f32;
        // The later in order, the later it sets off; all are home at the end.
        let late = |order: f32, by: f32| (p * (1.0 + by) - order * by).clamp(0.0, 1.0);
        let mut pose = Pose { by: (0.0, 0.0), size: 1.0, a: 1.0, sign: None, heat: 0.0, holes: 0.0, split: 0.0, hue: None, cursor: false };
        let from = |x: f32, y: f32, k: f32| ((x - l.at.0) * (1.0 - k), (y - l.at.1) * (1.0 - k));
        let tick = (s * 20.0) as u32;
        match self {
            Scattered => {
                let q = late(r(1), 0.3);
                pose.by = from(r(2) * w, r(3) * h, back(q));
                pose.a = (q * 4.0).min(1.0);
            }
            Expand => {
                let k = ease(late(1.0 - (l.at.0 / w * 2.0 - 1.0).abs(), 0.3));
                pose.by = from(w / 2.0, h / 2.0, k);
                pose.size = 0.2 + 0.8 * k;
                pose.a = (p * 3.0).min(1.0);
            }
            MiddleOut => {
                // First along the middle, then up and down.
                pose.by = (from(w / 2.0, 0.0, ease(p * 1.8)).0, from(0.0, h / 2.0, ease(p * 2.0 - 1.0)).1);
                pose.size = 0.35 + 0.65 * ease(p * 2.0 - 1.0);
                pose.a = (p * 3.0).min(1.0);
            }
            Slide => {
                let left = (l.at.1 / l.cap.max(1.0)) as u32 & 1 == 0;
                let k = quick(late(if left { 1.0 - l.at.0 / w } else { l.at.0 / w }, 0.5));
                pose.by.0 = if left { -w } else { w } * (1.0 - k);
            }
            Slice => pose.split = w * 0.6 * (1.0 - quick(p)),
            Pour => {
                let q = late(order, 1.2);
                pose.by.1 = -(l.at.1 + l.cap) * (1.0 - q * q);
            }
            Spray => {
                let k = quick(late(r(1), 0.8));
                pose.by = from(w * 1.05, h * 0.5, k);
                pose.size = 0.3 + 0.7 * k;
            }
            Volley => {
                let q = late(order, 1.5);
                let corner = [(0.0, 0.0), (w, 0.0), (w, h), (0.0, h)][l.i % 4];
                pose.by = from(corner.0, corner.1, quick(q));
                pose.a = (q * 6.0).min(1.0);
                pose.heat = 1.0 - q;
            }
            Overflow => {
                // The page runs by, twice, and stops where it belongs.
                let on = l.at.1 + (1.0 - quick(p)) * 2.0 * h;
                pose.by.1 = on.rem_euclid(h) - l.at.1;
                pose.hue = (p < 0.7).then_some(1.0 - p);
            }
            Rings => {
                let k = ease(p * 1.7 - 0.7);
                let big = h * (0.22 + 0.11 * (l.i % 3) as f32);
                let turn = order * TAU * 2.0 + (1.0 - p) * 5.0 * if l.i.is_multiple_of(2) { 1.0 } else { -1.0 };
                pose.by = from(w / 2.0 + big * 1.4 * turn.cos(), h / 2.0 + big * turn.sin(), k);
                pose.size = 0.55 + 0.45 * k;
                pose.a = (p * 5.0).min(1.0);
                pose.heat = 1.0 - k;
            }
            Swarm => {
                // Three fly together, in a curve.
                let g = (l.i / 3) as u32 ^ l.n as u32;
                let q = late(chance(g, 1), 0.5);
                let k = ease(q);
                pose.by = from(if chance(g, 2) < 0.5 { -0.1 * w } else { 1.1 * w }, chance(g, 3) * h, k);
                pose.by.1 += h * 0.35 * (k * PI).sin() * (chance(g, 4) - 0.5) * 2.0 + l.cap * 0.2 * (s * 9.0 + r(1) * 7.0).sin() * (1.0 - k);
                pose.size = 0.5 + 0.5 * k;
                pose.heat = 1.0 - k;
            }
            Fireworks => {
                let g = l.i % 3;
                let (x, y) = shell(g, (w, h));
                let (up, out) = (ease(p / 0.35), quick(((p - 0.35) / 0.65).clamp(0.0, 1.0)));
                pose.by = if p < 0.35 { (x - l.at.0, h + (y - h) * up - l.at.1) } else { from(x, y, out) };
                pose.size = 0.12 + 0.88 * out;
                pose.heat = 1.0 - out;
            }
            Balls => {
                let q = late(r(1), 0.5);
                pose.by.1 = -(l.at.1 + l.cap) * (1.0 - bounce(q));
                pose.heat = 1.0 - q;
            }
            Bubbles => {
                let q = late(r(1), 0.6);
                let k = ease(q);
                pose.by = (l.cap * 0.35 * (q * 9.0 + r(2) * 7.0).sin() * (1.0 - k), (h + l.cap - l.at.1) * (1.0 - k));
                pose.size = 0.45 + 0.55 * back(k);
                pose.a = 0.3 + 0.7 * k;
            }
            Crumble => {
                let q = late(r(1), 0.7);
                pose.by = (l.cap * 0.5 * (r(2) - 0.5) * (1.0 - q), -(l.at.1 + l.cap) * (1.0 - q).powi(3) + l.cap * 0.25 * (q * PI).sin());
                pose.holes = 0.9 * (1.0 - q);
                pose.heat = 0.7 * (1.0 - q);
            }
            Unstable => {
                let k = quick(p);
                let edge = [(r(2) * w, 0.0), (r(2) * w, h), (0.0, r(2) * h), (w, r(2) * h)][(r(3) * 4.0) as usize % 4];
                let shake = |n: u32| (chance(l.seed ^ tick, n) - 0.5) * l.cap * 0.25 * (1.0 - p);
                pose.by = from(edge.0, edge.1, k);
                pose.by = (pose.by.0 + shake(4), pose.by.1 + shake(5));
                pose.heat = 1.0 - p;
            }
            Hole => {
                // Down a spiral, or out of it.
                let k = ease(late(r(1), 0.3));
                let (sin, cos) = ((1.0 - k) * 4.0).sin_cos();
                let (x, y) = ((l.at.0 - w / 2.0) * k, (l.at.1 - h / 2.0) * k);
                pose.by = (w / 2.0 + x * cos - y * sin - l.at.0, h / 2.0 + x * sin + y * cos - l.at.1);
                pose.size = 0.1 + 0.9 * k;
                pose.heat = 1.0 - k;
            }
            Swap => {
                let k = ease(late(r(1) * 0.5, 0.8) * 1.5 - 0.5);
                pose.by.0 = (l.twin - l.at.0) * (1.0 - k);
                pose.by.1 = -l.cap * 0.3 * (k * PI).sin() * if l.twin > l.at.0 { 1.0 } else { -1.0 };
                pose.a = (p * 5.0).min(1.0);
                pose.heat = if k < 1.0 && l.twin != l.at.0 { 1.0 } else { 0.0 };
            }
            Decrypt => {
                let q = late(r(1), 1.0);
                pose.sign = (q < 1.0).then(|| 2 + noise(l.seed, tick) % 12);
                pose.a = if p * 2.5 > order { 1.0 } else { 0.0 };
                pose.heat = f32::from(q < 1.0);
            }
            Binary => {
                // Around the corner, as along a wire.
                let q = late(r(1), 0.6);
                let side = if r(2) < 0.5 { -0.05 * w } else { 1.05 * w };
                pose.by = (from(side, 0.0, ease(q * 1.6)).0, from(0.0, r(3) * h, ease(q * 1.6 - 0.6)).1);
                pose.sign = (q < 1.0).then(|| noise(l.seed, tick) % 2);
                pose.size = if q < 1.0 { 0.55 } else { 1.0 };
                pose.heat = f32::from(q < 1.0);
            }
            Typewriter => {
                let at = p * (l.n as f32 + 0.5);
                pose.a = f32::from(at >= l.i as f32);
                pose.cursor = p < 1.0 && at as usize == l.i;
            }
            Random => pose.a = ease(late(r(1), 2.0)),
            Highlight => {
                pose.a = (p * 2.5).min(1.0);
                pose.heat = (1.0 - ((l.at.0 / w + l.at.1 / h) / 2.0 - p * 1.3 + 0.15).abs() * 6.0).clamp(0.0, 1.0);
            }
            Shift => {
                pose.a = (p * 2.5).min(1.0);
                pose.hue = (p < 1.0).then(|| (l.at.0 / w + 1.5 * (1.0 - p)).fract());
                pose.heat = 1.0 - ease(p * 2.0 - 1.0);
            }
            _ => {}
        }
        pose
    }

    /// What belongs to the effect besides the letters, `p` of it done.
    pub(super) fn trimmings(self, c: &mut Canvas, p: f32, seed: u32, color: Rgb, other: Rgb) {
        let (w, h) = (c.w as f32, c.h as f32);
        let r = |k: u32| chance(seed, k);
        let rest = 1.0 - p;
        match self {
            Laser => {
                let (x, y) = (p * w, h * (0.5 + 0.35 * (p * 40.0).sin()));
                line(c, (w * 0.5, -2.0), (x, y), 0.6, color, 0.7);
                sparks(c, (x, y), h * 0.12, 9, seed ^ (p * 30.0) as u32, WHITE, 0.9);
            }
            Beams => (0..6).for_each(|i| {
                let (along, at) = (p * 1.3 - 0.3 * r(i + 20), r(i));
                let (k, a) = (r(i + 9) * 2.0 - 1.0, 0.5 * rest);
                if i < 4 {
                    let x = if k < 0.0 { along } else { 1.0 - along } * w;
                    line(c, (x - w * 0.13, at * h), (x + w * 0.13, at * h), 1.1, color, a * 1.3);
                } else {
                    line(c, (at * w, along * h - h * 0.2), (at * w, along * h + h * 0.2), 0.9, other, a * 1.3);
                }
            }),
            Burn => (0..26).for_each(|i| {
                let y = h * (rest - 0.25 * r(i + 40) * p);
                c.dot(r(i) * w + 3.0 * (p * 9.0 + i as f32).sin(), y, 0.4 + 0.8 * r(i + 80), blend(color, [255.0, 230.0, 130.0], r(i + 9)), 0.9 * rest);
            }),
            Rain => (0..34).for_each(|i| {
                let y = (r(i + 50) * 0.6 + p * 1.1) * h;
                line(c, (r(i) * w, y - h * 0.09), (r(i) * w, y), 0.3, color, 0.6 * rest);
            }),
            Spotlights => (0..3).for_each(|i| {
                let at = ((i as f32 + 0.2 + 0.6 * r(i)) / 3.0 * w, (0.25 + 0.5 * r(i + 3)) * h);
                ring(c, at, p * w.hypot(h) / 2.2, 0.8, color, 0.5 * rest);
            }),
            Grid => {
                let a = 0.55 * (p * 5.0).min(1.0) * rest;
                let reach = ease(p * 2.5);
                (0..(w / 20.0) as i32 + 1).for_each(|i| line(c, (i as f32 * 20.0, h * (1.0 - reach)), (i as f32 * 20.0, h), 0.3, color, a));
                (0..(h / 16.0) as i32 + 1).for_each(|i| line(c, (0.0, i as f32 * 16.0), (w * reach, i as f32 * 16.0), 0.3, other, a));
            }
            Vhs => (0..3).for_each(|i| {
                let (tick, y) = ((p * 14.0) as u32, (r(i + (p * 9.0) as u32 * 5) * h) as i32);
                for x in (0..c.w as i32).filter(|x| chance((*x as u32 / 2) ^ (tick << 9), i ^ seed) < 0.5 * rest) {
                    c.mix(x, y, color, 0.7);
                    c.mix(x, y + 1, other, 0.4);
                }
            }),
            Waves => (0..4).for_each(|i| {
                let far = p * 1.15 - 0.09 * i as f32;
                if far > 0.0 {
                    ring(c, (w / 2.0, h / 2.0), far * w.hypot(h) / 1.7, 1.2 - 0.25 * i as f32, blend(color, other, i as f32 / 4.0), (0.85 - 0.2 * i as f32) * rest.sqrt());
                }
            }),
            Thunder => {
                if p < 0.12 || (0.25..0.32).contains(&p) {
                    c.fill((0.0, 0.0), (w, h), color, 0.3);
                }
                let a = (1.0 - p * 1.6) * if (p * 12.0) as u32 % 3 == 1 { 0.4 } else { 1.0 };
                bolt(c, (0.3 + 0.4 * r(1)) * w, seed, color, a);
            }
            Matrix => (0..(w / 8.0) as u32).for_each(|i| {
                let y = (r(i) * -0.5 + p * 1.6) * h;
                code(c, i * 8 + 2, y, 9, seed ^ i ^ (((p * 12.0) as u32) << 8), color, rest.sqrt());
            }),
            Print => {
                let row = (p * 5.0).floor();
                let x = (p * 5.0 - row) * w;
                c.fill((x, row * h / 5.0), (x + h * 0.05, (row + 1.0) * h / 5.0), color, 0.9);
            }
            Volley => (0..4).for_each(|i| {
                let on = (p * 0.6) * w;
                let at = [(on, 1.0), (w - 1.0, p * 0.6 * h), (w - on, h - 2.0), (1.0, h - p * 0.6 * h)][i];
                c.dot(at.0, at.1, h * 0.02 + 1.0, blend(color, other, i as f32 / 3.0), 0.9 * rest);
            }),
            Fireworks if p > 0.3 => (0..3).for_each(|g| {
                let k = (p - 0.3) / 0.7;
                sparks(c, shell(g, (w, h)), h * 0.55 * quick(k), 22, seed ^ g as u32, if g == 1 { other } else { color }, 0.9 * (1.0 - k));
            }),
            Hole => ring(c, (w / 2.0, h / 2.0), h * 0.3 * rest + 1.0, 1.1, color, 0.8 * (rest * 3.0).min(1.0) * (p * 6.0).min(1.0)),
            Bubbles => (0..9).for_each(|i| ring(c, (r(i) * w, h * (1.1 - p * (0.6 + 0.6 * r(i + 9)))), 1.5 + 3.5 * r(i + 20), 0.5, color, 0.5 * rest)),
            Smoke => (0..14).for_each(|i| {
                // Puffs that rise, grow and thin out.
                let at = (r(i) * w, h * (1.05 - p * (0.4 + 0.7 * r(i + 40))));
                c.dot(at.0, at.1, h * (0.05 + 0.1 * p) * (0.6 + r(i + 80)), color, 0.22 * (p * PI).sin());
            }),
            Crumble => (0..30).for_each(|i| c.dot((r(i) + 0.05 * (p * 6.0 + i as f32).sin()) * w, (r(i + 40) - 0.3 * rest) * h, 0.4 + r(i + 80), color, 0.35 * (p * PI).sin())),
            _ => {}
        }
    }
}

/// Where a shell bursts.
fn shell(g: usize, (w, h): (f32, f32)) -> (f32, f32) {
    (w * [0.25, 0.52, 0.78][g % 3], h * [0.4, 0.28, 0.45][g % 3])
}

pub(super) fn line(c: &mut Canvas, a: (f32, f32), b: (f32, f32), r: f32, color: Rgb, alpha: f32) {
    let n = ((b.0 - a.0).abs().max((b.1 - a.1).abs()).ceil() as usize).clamp(1, 2000);
    for i in 0..=n {
        let k = i as f32 / n as f32;
        let (x, y) = (a.0 + (b.0 - a.0) * k, a.1 + (b.1 - a.1) * k);
        if r < 0.55 { c.mix(x as i32, y as i32, color, alpha) } else { c.dot(x, y, r, color, alpha) }
    }
}

pub(super) fn ring(c: &mut Canvas, at: (f32, f32), r: f32, thick: f32, color: Rgb, a: f32) {
    let n = (r * TAU).ceil().clamp(6.0, 1500.0) as usize;
    for i in 0..n {
        let (sin, cos) = (i as f32 / n as f32 * TAU).sin_cos();
        let (x, y) = (at.0 + cos * r, at.1 + sin * r);
        if thick < 0.55 { c.mix(x as i32, y as i32, color, a) } else { c.dot(x, y, thick, color, a) }
    }
}

/// Sparks that flew `far` from where they started, sinking a little.
pub(super) fn sparks(c: &mut Canvas, at: (f32, f32), far: f32, n: u32, seed: u32, color: Rgb, a: f32) {
    for i in 0..n {
        let (sin, cos) = (i as f32 / n as f32 * TAU + chance(seed, 99)).sin_cos();
        let d = far * (0.55 + 0.45 * chance(seed, i));
        let color = if i % 4 == 0 { WHITE } else { color };
        c.dot(at.0 + cos * d, at.1 + sin * d + far * 0.15, 0.9, color, a);
        // And their tails.
        line(c, (at.0 + cos * d * 0.7, at.1 + sin * d * 0.7 + far * 0.08), (at.0 + cos * d, at.1 + sin * d + far * 0.15), 0.3, color, a * 0.45);
    }
}

/// A column of signs of two by three dots that runs down, bright at its foot.
pub(super) fn code(c: &mut Canvas, x: u32, y: f32, long: u32, seed: u32, color: Rgb, a: f32) {
    let foot = (y / 4.0) as i32;
    for k in 0..long {
        let at = (foot - k as i32) * 4;
        let sign = noise(seed, (foot - k as i32) as u32);
        for d in (0..6).filter(|d| sign >> d & 1 == 1) {
            c.mix(x as i32 + d % 2, at + d / 2, if k == 0 { WHITE } else { color }, a * (0.95 - 0.9 * k as f32 / long as f32));
        }
    }
}

pub(super) fn bolt(c: &mut Canvas, x: f32, seed: u32, color: Rgb, a: f32) {
    if a <= 0.0 {
        return;
    }
    let step = c.h as f32 / 8.0;
    let mut from = (x, 0.0);
    for k in 1..=8 {
        let to = (from.0 + (chance(seed, k) - 0.5) * step * 2.2, k as f32 * step);
        line(c, from, to, 1.1, blend(color, WHITE, 0.6), a);
        if k == 3 || k == 5 {
            line(c, to, (to.0 + (chance(seed, k + 20) - 0.5) * step * 4.0, to.1 + step * 1.5), 0.5, color, a * 0.7);
        }
        from = to;
    }
}
