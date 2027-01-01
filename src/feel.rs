//! How a song feels, judged by its sound and not by what a shop calls its genre: its tempo, how
//! much it makes one move and how hard it is. The lyric stage moves accordingly.
use crate::ear::BANDS;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, PartialEq, Debug, Default, Serialize, Deserialize)]
pub enum Kind {
    Calm,
    #[default]
    Flow,
    Dance,
    Hard,
}

pub const KINDS: [Kind; 4] = [Kind::Calm, Kind::Flow, Kind::Dance, Kind::Hard];

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Feel {
    pub kind: Kind,
    /// Beats per minute, if there is a beat to be sure of.
    pub bpm: Option<f32>,
}

/// How things move on the stage.
#[derive(Clone, Copy, Debug)]
pub struct Motion {
    pub kind: Kind,
    /// Speed of everything that never stops: clouds, rain, the record.
    pub pace: f32,
    /// How often a heart beats in a second.
    pub beat: f32,
    /// Seconds a page of words takes to come and to go.
    pub come: f64,
    pub leave: f64,
    /// Pages melt into each other grain by grain.
    pub grain: bool,
    /// Pages swing a little too far, and words bob with the bass.
    pub swing: bool,
    /// Pages slam into place, and words shake when they land.
    pub slam: bool,
    /// How much too big a word lands.
    pub land: f32,
    /// Share of the slope of a page.
    pub lean: f32,
    /// How far the ends of strips are torn, in capital heights.
    pub rip: f32,
}

impl Default for Motion {
    fn default() -> Self {
        Feel::default().motion()
    }
}

impl Feel {
    pub fn motion(self) -> Motion {
        let q = self.bpm.map_or(1.0, |b| (b / 110.0).sqrt().clamp(0.8, 1.3));
        let mut beat = self.bpm.map_or(1.6, |b| b / 60.0);
        while beat > 2.2 {
            beat /= 2.0;
        }
        let flow = Motion { kind: self.kind, pace: q, beat, come: 0.24 / q as f64, leave: 0.18, grain: false, swing: false, slam: false, land: 0.09, lean: 1.0, rip: 0.13 };
        match self.kind {
            Kind::Calm => Motion { pace: 0.55 * q, come: 0.6, leave: 0.5, grain: true, land: 0.0, lean: 0.4, rip: 0.05, ..flow },
            Kind::Flow => flow,
            Kind::Dance => Motion { pace: 1.25 * q, come: 0.34 / q as f64, leave: 0.16, swing: true, land: 0.16, ..flow },
            Kind::Hard => Motion { pace: 1.15 * q, come: 0.15, leave: 0.1, slam: true, land: 0.24, lean: 1.35, rip: 0.24, ..flow },
        }
    }
}

/// Judge what was heard of a song, in decibels of every band, one set per `step` seconds. None if
/// that is too little. The limits were measured on songs of every kind.
pub fn feel(levels: &[[f32; BANDS]], step: f64) -> Option<Feel> {
    if step <= 0.0 || (levels.len() as f64) * step < 20.0 {
        return None;
    }
    let mean = |v: &[f32]| v.iter().sum::<f32>() / v.len().max(1) as f32;
    let part = |mut v: Vec<f32>, k: f32| {
        v.sort_by(f32::total_cmp);
        v[((v.len() - 1) as f32 * k) as usize]
    };
    // How much louder every moment is than the one before: beats stand out in this.
    let floor = part(levels.iter().map(|l| l.iter().copied().fold(f32::MIN, f32::max)).collect(), 0.95) - 50.0;
    if floor < -120.0 {
        return None; // silence
    }
    let rise: Vec<f32> = levels.windows(2).map(|w| (0..BANDS).map(|i| (w[1][i].max(floor) - w[0][i].max(floor)).clamp(0.0, 20.0)).sum::<f32>() / BANDS as f32).collect();
    let hits: Vec<f32> = (0..rise.len()).map(|i| (rise[i] - mean(&rise[i.saturating_sub(8)..(i + 9).min(rise.len())])).max(0.0)).collect();
    let strong = mean(&hits);
    let even: Vec<f32> = hits.iter().map(|h| h - strong).collect();
    let all = even.iter().map(|v| v * v).sum::<f32>() / even.len() as f32;
    // How alike the song is to itself a little later; high at one beat, two and four.
    let alike: Vec<f32> = (0..(4.3 / step) as usize).map(|by| even.iter().zip(&even[by.min(even.len())..]).map(|(a, b)| a * b).sum::<f32>() / (even.len() - by) as f32 / all.max(1e-6)).collect();
    let at = |secs: f32| {
        let i = secs / step as f32;
        let (a, k) = (i as usize, i.fract());
        alike.get(a).unwrap_or(&0.0) * (1.0 - k) + alike.get(a + 1).unwrap_or(&0.0) * k
    };
    // Feet prefer about two beats a second.
    let (pulse, beat) = (0..370).map(|i| 0.31 + i as f32 * 0.002).map(|p| ((at(p) + 0.5 * at(2.0 * p) + 0.25 * at(4.0 * p)) * (-0.5 * ((p / 0.5).log2() / 0.7).powi(2)).exp(), p)).max_by(|a, b| a.0.total_cmp(&b.0))?;
    let bpm = Some(60.0 / beat).filter(|_| pulse > 0.35);
    // Distorted guitars and cymbals fill the upper bands and leave no gaps.
    let loud: Vec<f32> = levels.iter().map(|l| 10.0 * l.iter().map(|v| 10f32.powf(v.max(floor) / 10.0)).sum::<f32>().log10()).collect();
    let quiet = part(loud.clone(), 0.95) - 30.0;
    let bright: Vec<f32> = levels.iter().zip(&loud).filter(|l| *l.1 > quiet).map(|(l, all)| (l[5].max(floor) + l[6].max(floor)) / 2.0 - all).collect();
    let gaps = part(loud.clone(), 0.9) - part(loud, 0.2);
    let moving = pulse * strong;
    // The brighter it is, the more of a gap is allowed: some riffs stop and go.
    let bright = mean(&bright) + 13.8;
    let kind = if bright > 0.0 && bright > 5.0 * (gaps - 7.0) {
        Kind::Hard
    } else if moving > 0.42 {
        Kind::Dance
    } else if moving < 0.3 && bpm.is_none_or(|b| b < 150.0) {
        Kind::Calm
    } else {
        Kind::Flow
    };
    Some(Feel { kind, bpm })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A song that hits `bpm` times a minute, `deep` decibels above what lies between, with
    /// `high` as the level of its upper bands.
    fn song(bpm: f64, deep: f32, high: f32) -> Vec<[f32; BANDS]> {
        (0..4000)
            .map(|i| {
                let since = (i as f64 * 0.0232 * bpm / 60.0).fract() * 60.0 / bpm;
                let v = -20.0 - deep * (since as f32 * 8.0).min(1.0);
                std::array::from_fn(|b| v + if b > 4 { high } else { 0.0 })
            })
            .collect()
    }

    #[test]
    fn hears_the_tempo_and_the_kind() {
        for bpm in [80.0, 104.0, 128.0, 170.0] {
            let f = feel(&song(bpm, 25.0, -15.0), 0.0232).unwrap();
            assert!((f.bpm.unwrap() - bpm as f32).abs() < 2.5 && matches!(f.kind, Kind::Dance | Kind::Flow), "{bpm}: {f:?}");
        }
        assert_eq!(feel(&song(128.0, 25.0, -15.0), 0.0232).unwrap().kind, Kind::Dance);
        assert_eq!(feel(&song(120.0, 3.0, 0.0), 0.0232).unwrap().kind, Kind::Hard);
        assert_eq!(feel(&song(80.0, 1.0, -15.0), 0.0232).unwrap().kind, Kind::Calm);
        // Nothing to judge.
        assert!(feel(&[], 0.0).is_none() && feel(&[[-20.0; BANDS]; 100], 0.0232).is_none() && feel(&[[-120.0; BANDS]; 2000], 0.0232).is_none());
        assert_eq!(feel(&[[-20.0; BANDS]; 2000], 0.0232).unwrap().bpm, None);
    }
}
