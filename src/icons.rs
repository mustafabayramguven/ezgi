//! Line drawings that go with the words: a heart, a moon, a paper plane. Every one is a few
//! strokes in a square from -1 to 1, drawn in order as if by hand.
use std::f32::consts::{PI, TAU};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Icon {
    Heart,
    Broken,
    Flame,
    Flake,
    Drop,
    Waves,
    Moon,
    Sun,
    Plane,
    Note,
    Bolt,
    Clock,
    Eye,
    Smile,
    House,
    Globe,
}

/// Word starts (or whole words, with a trailing '.') that ask for a drawing but do not move.
pub const NAMES: [(&str, Icon); 5] = [
    ("zaman saat. saatler saati dakika saniye time. clock hour minute tonight yarın. bugün. tiempo", Icon::Clock),
    ("göz. gözler gözün gözüm gözleri bakış baktı bakıyor görüyor eye. eyes see. look. looking watch ojos", Icon::Eye),
    ("mutlu gülüş gülüm gülüyor gülümse neşe happy smile smiling laugh joy feliz", Icon::Smile),
    ("evim. evde. evimiz evine yuva. home. house casa.", Icon::House),
    ("dünya world earth mundo", Icon::Globe),
];

type Stroke = Vec<(f32, f32)>;

fn curve(n: usize, f: impl Fn(f32) -> (f32, f32)) -> Stroke {
    (0..=n).map(|i| f(i as f32 / n as f32)).collect()
}

/// Part of an oval, in turns from the right, clockwise.
fn arc(x: f32, y: f32, rx: f32, ry: f32, from: f32, to: f32) -> Stroke {
    curve(28, |k| {
        let a = (from + (to - from) * k) * TAU;
        (x + rx * a.cos(), y + ry * a.sin())
    })
}

fn heart() -> Stroke {
    curve(40, |k| {
        let a = k * TAU + PI;
        (a.sin().powi(3), -(13.0 * a.cos() - 5.0 * (2.0 * a).cos() - 2.0 * (3.0 * a).cos() - (4.0 * a).cos()) / 16.0)
    })
}

impl Icon {
    /// The closed lines that a second colour fills.
    pub fn body(self) -> Vec<Stroke> {
        let mut lines = self.strokes();
        match self {
            Icon::Flake | Icon::Waves => vec![],
            Icon::Plane => vec![vec![(1.0, -0.8), (-0.75, -0.1), (-0.15, 0.2), (0.3, 0.75)]],
            Icon::House => vec![vec![(-1.0, 0.0), (0.0, -0.9), (1.0, 0.0), (0.72, 0.0), (0.72, 0.9), (-0.72, 0.9), (-0.72, 0.0)]],
            Icon::Eye => vec![lines.drain(..2).flatten().collect()],
            Icon::Note => vec![lines.remove(0), lines.remove(1), vec![(-0.32, -0.7), (0.78, -0.95), (0.78, -0.61), (-0.32, -0.36)]],
            _ => lines.drain(..1).collect(),
        }
    }

    pub fn strokes(self) -> Vec<Stroke> {
        match self {
            Icon::Heart => vec![heart()],
            Icon::Broken => vec![heart(), vec![(0.0, -0.42), (-0.2, -0.1), (0.18, 0.12), (-0.12, 0.4), (0.0, 1.0)]],
            Icon::Flame => vec![
                vec![(0.0, 1.0), (-0.5, 0.82), (-0.68, 0.4), (-0.55, 0.0), (-0.3, -0.25), (-0.22, 0.05), (-0.02, -0.4), (0.0, -1.0), (0.4, -0.55), (0.58, -0.05), (0.68, 0.4), (0.5, 0.82), (0.0, 1.0)],
                vec![(0.0, 0.98), (-0.26, 0.72), (-0.16, 0.4), (0.04, 0.1), (0.24, 0.45), (0.26, 0.75), (0.0, 0.98)],
            ],
            Icon::Flake => (0..6)
                .flat_map(|i| {
                    let (s, c) = (i as f32 / 6.0 * TAU).sin_cos();
                    let at = |out: f32, side: f32| (out * c - side * s, out * s + side * c);
                    [vec![(0.0, 0.0), at(1.0, 0.0)], vec![at(0.82, -0.24), at(0.56, 0.0), at(0.82, 0.24)]]
                })
                .collect(),
            Icon::Drop => vec![
                curve(36, |k| {
                    let a = k * TAU;
                    (0.62 * a.sin() * (a / 2.0).sin().powf(1.4), 0.05 - 0.95 * a.cos())
                }),
                arc(0.0, 0.42, 0.34, 0.34, 0.3, 0.46),
            ],
            Icon::Waves => (0..3).map(|i| curve(30, |k| (k * 2.0 - 1.0, i as f32 * 0.5 - 0.5 + 0.17 * (k * 2.5 * TAU + i as f32).sin()))).collect(),
            Icon::Moon => {
                let mut m = arc(-0.1, 0.0, 0.9, 0.9, 0.08, 0.80);
                m.extend(arc(0.32, -0.25, 0.68, 0.68, 0.67, 0.17).into_iter().map(|(x, y)| (x - 0.04, y)));
                let star = |x: f32, y: f32, r: f32| curve(8, |k| {
                    let (s, c) = (k * TAU).sin_cos();
                    let r = if (k * 8.0) as i32 % 2 == 0 { r } else { r * 0.35 };
                    (x + r * s, y - r * c)
                });
                vec![m, star(0.5, -0.3, 0.26), star(0.86, 0.3, 0.15)]
            }
            Icon::Sun => std::iter::once(arc(0.0, 0.0, 0.46, 0.46, 0.0, 1.0))
                .chain((0..8).map(|i| {
                    let (s, c) = (i as f32 / 8.0 * TAU).sin_cos();
                    vec![(0.66 * c, 0.66 * s), (0.98 * c, 0.98 * s)]
                }))
                .collect(),
            Icon::Plane => vec![
                vec![(1.0, -0.8), (-0.75, -0.1), (-0.15, 0.2), (1.0, -0.8), (0.3, 0.75), (-0.15, 0.2), (-0.2, 0.75), (0.05, 0.44)],
                vec![(-0.45, 0.7), (-0.6, 0.78)],
                vec![(-0.75, 0.84), (-0.95, 0.88)],
            ],
            Icon::Note => vec![arc(-0.6, 0.68, 0.28, 0.22, 0.0, 1.0), vec![(-0.32, 0.66), (-0.32, -0.7), (0.78, -0.95), (0.78, 0.42)], arc(0.5, 0.44, 0.28, 0.22, 0.0, 1.0), vec![(-0.32, -0.36), (0.78, -0.61)]],
            Icon::Bolt => vec![vec![(0.25, -1.0), (-0.5, 0.12), (-0.02, 0.12), (-0.25, 1.0), (0.5, -0.2), (0.02, -0.2), (0.25, -1.0)]],
            Icon::Clock => vec![arc(0.0, 0.0, 0.95, 0.95, -0.25, 0.75), vec![(0.0, -0.6), (0.0, 0.0), (0.42, 0.24)]],
            Icon::Eye => vec![curve(20, |k| (k * 2.0 - 1.0, -0.62 * (k * PI).sin())), curve(20, |k| (1.0 - k * 2.0, 0.62 * (k * PI).sin())), arc(0.0, 0.0, 0.32, 0.32, 0.0, 1.0), arc(0.0, 0.0, 0.08, 0.08, 0.0, 1.0)],
            Icon::Smile => vec![arc(0.0, 0.0, 0.95, 0.95, -0.25, 0.75), vec![(-0.33, -0.38), (-0.33, -0.12)], vec![(0.33, -0.38), (0.33, -0.12)], arc(0.0, 0.08, 0.55, 0.5, 0.45, 0.05)],
            Icon::House => vec![vec![(-1.0, 0.0), (0.0, -0.9), (1.0, 0.0)], vec![(-0.72, -0.2), (-0.72, 0.9), (0.72, 0.9), (0.72, -0.2)], vec![(-0.2, 0.9), (-0.2, 0.3), (0.2, 0.3), (0.2, 0.9)]],
            Icon::Globe => vec![arc(0.0, 0.0, 0.95, 0.95, 0.0, 1.0), arc(0.0, 0.0, 0.42, 0.95, 0.0, 1.0), vec![(-0.95, 0.0), (0.95, 0.0)], curve(12, |k| (k * 1.64 - 0.82, -0.48)), curve(12, |k| (k * 1.64 - 0.82, 0.48))],
        }
    }
}
