//! Which words, and exactly when.
//!
//! YouTube Music's own timed lines belong to the very recording that is playing, so they are
//! the clock. lrclib and lrc.red know single words but often for another cut of the song, up to a
//! second off; their words are lined up with YouTube's lines. What neither knows is spread by syllable.
use crate::ear::Ear;
use crate::net::{self, all, call_as, clean_title};
use crate::phrase::{PLAIN, tie};
use crate::state::Track;
use anyhow::Result;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Goes up when a new source is added: songs without words or times are then looked up once more.
const PLACES: u8 = 1;

#[derive(Clone, Default, Debug, PartialEq, Serialize, Deserialize)]
pub struct Line {
    /// Negative when the lyrics are not timed.
    pub at: f64,
    pub end: Option<f64>,
    pub text: String,
    pub words: Vec<(f64, String)>,
}

#[derive(Clone, Default, Debug, Serialize, Deserialize)]
pub struct Lyrics {
    pub lines: Vec<Line>,
    /// "tr", "en", ... or empty.
    pub lang: String,
    /// Every source answered; nothing better will come.
    pub done: bool,
    /// The times were worked out from the sound, not written down by a person. On untimed
    /// words: that was tried and did not work.
    #[serde(default)]
    pub guess: bool,
    /// The ear has compared written times with the sound.
    #[serde(default)]
    pub checked: bool,
    /// The `PLACES` that were asked.
    #[serde(default)]
    pub places: u8,
    /// Nobody wrote the words down for this singer: those of others who sing a song of this
    /// name. To be shown only once the sound has proved them right.
    #[serde(skip)]
    pub loans: Vec<Lyrics>,
    /// Words that `romaji` wrote in Latin letters; what they look like in other languages is no
    /// more than chance.
    #[serde(skip)]
    pub read: HashSet<String>,
}

impl Lyrics {
    /// There are words but nobody timed them.
    pub fn untimed(&self) -> bool {
        self.lines.first().is_some_and(|l| l.at < 0.0)
    }

    /// Only the words, with an empty line where the song paused.
    fn without_times(self) -> Lyrics {
        let mut lines: Vec<Line> = vec![];
        let mut last = f64::MAX;
        for l in self.lines {
            if l.at >= 0.0 && l.at - last > 8.0 {
                lines.push(Line { at: -1.0, ..Default::default() });
            }
            last = if l.at >= 0.0 { l.at } else { f64::MAX };
            lines.push(Line { at: -1.0, text: l.text, ..Default::default() });
        }
        Lyrics { lines, guess: false, ..self }
    }

    /// Lines for `Ear::align`: None where a new stanza starts.
    pub fn stanzas(&self) -> Vec<Option<&str>> {
        self.lines.iter().map(|l| Some(l.text.trim()).filter(|t| !t.is_empty())).collect()
    }

    /// Words to read while the ear is still working on them.
    pub fn to_read(&self) -> Option<&[Line]> {
        let l = if self.lines.is_empty() { self.loans.first()? } else { self };
        l.untimed().then_some(&l.lines)
    }

    /// The sound still has to say when, or even whether, these words are sung.
    pub fn unheard(&self) -> bool {
        self.untimed() && !self.guess || !self.loans.is_empty() || self.unchecked()
    }

    fn unchecked(&self) -> bool {
        !self.lines.is_empty() && !self.untimed() && !self.guess && !self.checked
    }

    /// Written times often belong to another cut of the song: seconds early, or drifting away.
    /// Moves them to where the ear heard the lines; None if they are right or nothing is certain.
    fn moved(&self, times: &[(f64, f64)]) -> Option<Lyrics> {
        let sung = self.lines.iter().filter(|l| !l.text.trim().is_empty());
        let pairs: Vec<(f64, f64)> = sung.zip(times).map(|(l, t)| (l.at, t.0 - l.at)).collect();
        let middle = |mut v: Vec<f64>| {
            v.sort_by(f64::total_cmp);
            v.get(v.len() / 2).copied().unwrap_or(0.0)
        };
        let n = pairs.len();
        if n < 6 {
            return None;
        }
        // The ear errs now and then for a few lines, so most of them have to agree on one reason.
        let near = |lines: &[(f64, f64)], by: &dyn Fn(f64) -> f64| lines.iter().filter(|p| (p.1 - by(p.0)).abs() < 0.6).count() as f64 / lines.len() as f64;
        let shift = |lines: &[(f64, f64)]| middle(lines.iter().map(|p| p.1).collect());
        // Something was cut out or added at one place.
        let split = (6..n.saturating_sub(5)).map(|i| {
            let (a, b) = pairs.split_at(i);
            let (x, y) = (shift(a), shift(b));
            (near(a, &|_| x).min(near(b, &|_| y)), i, x, y)
        });
        let split = split.filter(|s| s.0 >= 0.8 && (s.2 - s.3).abs() > 1.5).max_by(|a, b| a.0.total_cmp(&b.0));
        // A shift stays the same; at another speed the difference grows evenly.
        let slopes = pairs.iter().enumerate().flat_map(|(i, a)| pairs[i + 1..].iter().filter(|b| b.0 - a.0 > 20.0).map(|b| (b.1 - a.1) / (b.0 - a.0)));
        let slope = middle(slopes.collect()).clamp(-0.08, 0.08);
        let even = [0.0, slope].map(|slope| {
            let shift = middle(pairs.iter().map(|p| p.1 - slope * p.0).collect());
            (near(&pairs, &|at| shift + slope * at), slope, shift)
        });
        let even = if even[1].0 > even[0].0 + 0.05 { even[1] } else { even[0] };
        let right = pairs.iter().filter(|p| p.1.abs() < 0.8).count() * 10 >= n * 3;
        let by: Vec<f64> = match split {
            Some((good, at, x, y)) if good > even.0 => (0..n).map(|i| if i < at { x } else { y }).collect(),
            _ if right || even.0 < 0.7 => return None,
            _ => pairs.iter().map(|p| even.2 + even.1 * p.0).collect(),
        };
        let mut i = 0;
        let lines = self.lines.iter().map(|l| {
            // Lines that the ear has not reached yet move with the last one.
            let by = by[i.min(n - 1)];
            i += !l.text.trim().is_empty() as usize;
            let to = |at: f64| (at + by).max(0.0);
            Line { at: to(l.at), end: l.end.map(to), text: l.text.clone(), words: l.words.iter().map(|w| (to(w.0), w.1.clone())).collect() }
        });
        let mut lines: Vec<Line> = lines.collect();
        lines.sort_by(|a, b| a.at.total_cmp(&b.at));
        Some(Lyrics { lines, ..self.clone() })
    }

    /// Times found by listening; the words of other singers only if they are really sung here.
    pub fn by_ear(self, ear: &Ear) -> Lyrics {
        if self.unchecked() {
            let times = ear.align(&self.clone().without_times().stanzas());
            return Lyrics { checked: true, ..times.and_then(|t| self.moved(&t)).unwrap_or(self) };
        }
        let own = Some(&self).filter(|l| !l.lines.is_empty());
        // Words of this very recording come first; of the others, those that explain the most.
        let fit = own.and_then(|l| Some(l.timed(&ear.align(&l.stanzas())?))).or_else(|| {
            let fits = self.loans.iter().filter_map(|l| Some((l, ear.rate(&l.stanzas())?)));
            fits.max_by(|a, b| a.1.0.total_cmp(&b.1.0)).map(|(l, (_, times))| l.timed(&times))
        });
        fit.unwrap_or(Lyrics { guess: true, loans: vec![], ..self })
    }

    /// The lines heard until now, of the words that `fits` names; it is set once some do.
    pub fn so_far(&self, ear: &Ear, fits: &mut Option<usize>) -> Option<Lyrics> {
        if self.unchecked() {
            let words = self.clone().without_times();
            return self.moved(&ear.align_so_far(&words.stanzas())?);
        }
        let own = Some(self).filter(|l| l.untimed());
        let all: Vec<&Lyrics> = own.into_iter().chain(&self.loans).collect();
        // shortcut: three tries keep a slow computer free; the whole song is tried with all.
        let (n, times) = all.iter().enumerate().take(3).filter(|(i, _)| fits.is_none_or(|f| f == *i)).find_map(|(i, l)| Some((i, ear.align_so_far(&l.stanzas())?)))?;
        *fits = Some(n);
        Some(Lyrics { loans: self.loans.clone(), ..all[n].timed(&times) }).filter(|l| !l.lines.is_empty())
    }

    /// The same words with the times found for them.
    pub fn timed(&self, times: &[(f64, f64)]) -> Lyrics {
        let words = self.lines.iter().filter(|l| !l.text.trim().is_empty());
        let lines = words.zip(times).map(|(l, t)| Line { at: t.0, end: Some(t.1), text: l.text.clone(), words: vec![] }).collect();
        finish(Lyrics { lines, lang: self.lang.clone(), done: self.done, guess: true, checked: true, ..Default::default() }, &[])
    }
}

fn cached(t: &Track, dir: &Path) -> Option<PathBuf> {
    net::is_video_id(&t.id).then(|| dir.join(format!("{}.json", t.id)))
}

/// Calls `show` with the first usable lyrics and again if better ones arrive.
pub fn fetch(t: &Track, dir: &Path, mut show: impl FnMut(Lyrics)) {
    let file = cached(t, dir);
    let known: Option<Lyrics> = file.as_ref().and_then(|f| serde_json::from_slice(&std::fs::read(f).ok()?).ok());
    // Guesses of older versions were worse. What could not be found or timed is tried again after
    // a few days: somebody may have written it down by then.
    let fresh = || file.as_ref().and_then(|f| f.metadata().ok()?.modified().ok()?.elapsed().ok()).is_some_and(|a| a < Duration::from_secs(3 * 86400));
    if let Some(mut l) = known.filter(|l| if l.lines.is_empty() || l.untimed() { fresh() && l.places == PLACES } else { l.checked || !l.guess }) {
        // Never looked up again: the ear may have moved its times to where they belong.
        l.lines.iter_mut().for_each(unheap); // older versions kept such
        return show(l);
    }
    let mut best = find(t, &mut show);
    // A video, or a rare release: the words are often filed under another recording.
    if best.lines.is_empty() || best.untimed() {
        // All places are asked at once: somebody is waiting.
        let none = best.lines.is_empty();
        let (others, lent, heard) = std::thread::scope(|s| {
            let lent = s.spawn(|| if none { loans(t) } else { Ok(vec![]) });
            let heard = s.spawn(|| {
                let videos = if none { same_video(t) } else { Ok(vec![]) };
                let all = videos.is_ok();
                let videos = std::iter::once(t.clone()).chain(videos.unwrap_or_default()).filter(|v| net::is_video_id(&v.id));
                let heard = at_once(videos.collect(), |v| patient(|| net::captions(&v.id)));
                let all = all && heard.iter().all(|h| h.1.is_ok());
                (heard.into_iter().map(|(v, h)| (v, h.unwrap_or_default())).collect::<Vec<_>>(), all)
            });
            let others = same_song(t).map(|o| at_once(o.into_iter().take(3).collect(), |o| find(o, &mut |_| ())));
            (others, lent.join().unwrap_or_else(|_| Ok(vec![])), heard.join().unwrap_or_default())
        });
        let (mut heard, all) = heard;
        if others.is_err() || lent.is_err() || !all {
            best.done &= !none;
        }
        let lent = lent.unwrap_or_default();
        for (o, mut l) in others.unwrap_or_default() {
            // Its times are of use only if it is the same cut.
            if o.secs.abs_diff(t.secs) > 1 {
                l = l.without_times();
            }
            if !l.lines.is_empty() && (best.lines.is_empty() || best.untimed() && !l.untimed()) {
                best = Lyrics { done: best.done, ..l };
            }
        }
        // It now and then takes a song for one in another language and writes nonsense: the language
        // with the most words is the right one. A few words in an instrumental are a mistake.
        heard.iter_mut().filter(|(v, h)| h.words.len() < 12.max(v.secs as usize / 4)).for_each(|h| h.1.words.clear());
        let count = |lang: &str| heard.iter().filter(|h| h.1.lang == lang).map(|h| h.1.words.len()).sum::<usize>();
        let lang = heard.iter().map(|h| h.1.lang.clone()).max_by_key(|l| count(l)).unwrap_or_default();
        heard.iter_mut().filter(|h| h.1.lang != lang).for_each(|h| h.1.words.clear());
        // People write what is sung, YouTube when: together they are right.
        let mut written: Vec<Lyrics> = if best.lines.is_empty() { vec![] } else { vec![best.clone()] };
        let mut own = None;
        if best.lines.is_empty() {
            for (v, h) in &heard {
                let (under, sure) = below(&h.about);
                let texts = [(untimed(&h.written.join("\n")), true), (under, sure)].into_iter().filter(|t| t.0.len() > 3);
                for (lines, sure) in texts {
                    // Named as the words of this song by this singer: worth reading even if the
                    // ear cannot follow them.
                    if sure && own.is_none() && (v.id == t.id || sung_by(v, t)) {
                        own = Some(lines.clone());
                    }
                    written.push(Lyrics { lines, ..Default::default() });
                }
            }
            written.extend(lent);
        }
        let mut found: Vec<(bool, f64, Lyrics)> = vec![];
        for (v, said) in heard.into_iter().filter(|h| !h.1.words.is_empty()) {
            let (l, sure) = corrected(said, &written);
            found.push((v.id == t.id, sure, l));
        }
        found.sort_by(|a, b| b.1.total_cmp(&a.1));
        // Only its own video has the right times; another one of the same length may be another take.
        let here = found.iter().find(|f| f.0 && (best.lines.is_empty() || f.1 > 0.7));
        if let Some((_, sure, l)) = here {
            // If much of it is in no written text, those texts may still fit better.
            let loans = if best.lines.is_empty() && *sure < 0.6 { written } else { vec![] };
            best = Lyrics { done: best.done, loans, ..l.clone() };
        } else if best.lines.is_empty() {
            best.loans = written;
            best.loans.extend(found.into_iter().map(|f| f.2.without_times()));
            best.lines = own.unwrap_or_default();
        }
    }
    keep(t, dir, &best);
    show(best);
}

/// Does the same with every track, all at the same time.
fn at_once<T: Send>(tracks: Vec<Track>, work: impl Fn(&Track) -> T + Sync) -> Vec<(Track, T)> {
    std::thread::scope(|s| {
        let jobs: Vec<_> = tracks.iter().map(|t| s.spawn(|| work(t))).collect();
        let done: Vec<_> = jobs.into_iter().map(|j| j.join().ok()).collect();
        tracks.iter().cloned().zip(done).filter_map(|(t, d)| Some((t, d?))).collect()
    })
}

/// What the sources have for exactly this recording.
fn find(t: &Track, show: &mut impl FnMut(Lyrics)) -> Lyrics {
    std::thread::scope(|s| {
        let title = clean_title(&t.title);
        let others = [s.spawn({ let title = title.clone(); move || ask(&title, &t.lead, t.secs as f64) }), s.spawn(move || red(&title, &t.lead, t.secs as f64))];
        find_with(t, others.map(|o| move || o.join().ok()?.ok()), show)
    })
}

fn find_with(t: &Track, [lrclib, red]: [impl FnOnce() -> Option<Vec<Value>>; 2], show: &mut impl FnMut(Lyrics)) -> Lyrics {
    let ours = if net::is_video_id(&t.id) { patient(|| youtube(&t.id)) } else { Ok(vec![]) };
    let plain = |lines: &[Line]| Lyrics { lines: lines.to_vec(), ..Default::default() };
    let timed = ours.as_ref().is_ok_and(|l| l.first().is_some_and(|l| l.at >= 0.0));
    if let Ok(lines) = &ours
        && timed
    {
        // Better ones may follow in a moment; the ear waits for those.
        show(Lyrics { checked: true, ..finish(plain(lines), &[]) });
    }
    let (hits, more) = (lrclib(), red());
    let all = hits.is_some() && more.is_some();
    let hits = (hits.is_some() || more.is_some()).then(|| nearest(hits.into_iter().chain(more).flatten().collect(), t.secs as f64));
    let other = hits.as_ref().map(|h| if timed { Lyrics::default() } else { pick(h, t.secs as f64) }).unwrap_or_default();
    let mut best = match (&ours, &hits) {
        (Ok(lines), Some(hits)) if timed => fuse(lines, hits),
        (Ok(lines), _) if timed => finish(plain(lines), &[]),
        // Words of this very recording beat untimed words of who knows which.
        (Ok(lines), _) if !lines.is_empty() && (other.lines.is_empty() || other.untimed()) => plain(lines),
        _ => other,
    };
    best.done = ours.is_ok() && all;
    best
}

/// Other recordings of the song on YouTube Music, the likeliest first.
fn same_song(t: &Track) -> Result<Vec<Track>> {
    let title = clean_title(&t.title);
    let mut found = patient(|| net::search(&format!("{title} {}", t.lead)))?;
    if title.contains(['-', '–', '|']) {
        // The title of a video names the artist; its channel would only confuse the search.
        found.extend(patient(|| net::search(&title))?);
    }
    Ok(likely(t, found))
}

/// Those whose title and artist are both named by this track, most words first.
fn likely(t: &Track, found: Vec<Track>) -> Vec<Track> {
    let (title, all) = (words(&t.title), words(&format!("{} {}", t.title, t.artist)));
    let mut out: Vec<(usize, Track)> = vec![];
    for o in found {
        let (name, by) = (words(&clean_title(&o.title)), words(&o.lead));
        let fits = !name.is_empty() && name.iter().all(|w| title.contains(w)) && by.iter().all(|w| all.contains(w));
        if fits && o.id != t.id && out.iter().all(|p| p.1.id != o.id) {
            out.push((name.len(), o));
        }
    }
    out.sort_by_key(|o| std::cmp::Reverse(o.0));
    out.into_iter().map(|o| o.1).collect()
}

/// Remember finished lyrics, so that the next time they are there at once.
pub fn keep(t: &Track, dir: &Path, l: &Lyrics) {
    // Words that the ear has not heard yet are not finished.
    let open = l.untimed() && !l.guess || !l.loans.is_empty();
    if let Some(f) = cached(t, dir).filter(|_| l.done && !open) {
        // shortcut: never cleaned, a song takes ~10 KB; add a limit if that ever matters.
        let _ = save(&f, &Lyrics { places: PLACES, ..l.clone() });
    }
}

fn save(file: &PathBuf, l: &Lyrics) -> Result<()> {
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = file.with_extension("tmp");
    std::fs::write(&tmp, serde_json::to_vec(l)?)?;
    Ok(std::fs::rename(tmp, file)?)
}

// ---------- Sources ----------

/// The lines of YouTube Music, timed if it has times. Empty when the song has none.
fn youtube(id: &str) -> Result<Vec<Line>> {
    let next = call_as("WEB_REMIX", "next", json!({ "videoId": id }), false)?;
    let Some(page) = all(&next, "browseId").into_iter().filter_map(Value::as_str).find(|b| b.starts_with("MPLY")) else { return Ok(vec![]) };
    // Only the phone app is given the times.
    let v = call_as("ANDROID_MUSIC", "browse", json!({ "browseId": page }), false)?;
    let ms = |v: &Value| v.as_str().and_then(|s| s.parse::<f64>().ok()).map(|v| v / 1000.0);
    let mut out: Vec<Line> = all(&v, "timedLyricsData")
        .into_iter()
        .filter_map(Value::as_array)
        .flatten()
        .filter_map(|l| Some(Line { at: ms(&l["cueRange"]["startTimeMilliseconds"])?, end: ms(&l["cueRange"]["endTimeMilliseconds"]), text: l["lyricLine"].as_str()?.trim().into(), words: vec![] }))
        // "♪" marks a break; the stage finds those by itself.
        .filter(|l| l.text.chars().any(char::is_alphanumeric))
        .collect();
    out.sort_by(|a, b| a.at.total_cmp(&b.at));
    if out.is_empty() {
        let v = call_as("WEB_REMIX", "browse", json!({ "browseId": page }), false)?;
        let text: String = all(&v, "musicDescriptionShelfRenderer").first().map(|s| net::runs(&s["description"]).into_iter().map(net::text).collect()).unwrap_or_default();
        out = untimed(&text);
    }
    Ok(out)
}

/// Words without times. Notes in brackets ("[Nakarat]") are not sung.
fn untimed(text: &str) -> Vec<Line> {
    let note = |l: &str| l.starts_with('[') && l.ends_with(']');
    let mut out: Vec<Line> = text.lines().map(str::trim).filter(|l| !note(l)).map(|l| Line { at: -1.0, text: l.into(), ..Default::default() }).collect();
    out.dedup_by(|a, b| a.text.is_empty() && b.text.is_empty());
    let from = out.iter().position(|l| !l.text.is_empty()).unwrap_or(out.len());
    out.drain(..from);
    out
}

fn words(s: &str) -> Vec<String> {
    s.split(|c: char| !c.is_alphanumeric()).map(key).filter(|w| !w.is_empty()).collect()
}

/// What the song may be called: "Artist - Title | Show" holds several names. A single word names
/// many songs that have nothing in common.
fn names(t: &Track) -> Vec<String> {
    let mut title = clean_title(&t.title);
    for mark in ["|", "–", "—", "\"", "“", "”", "•", " I ", " l ", " / ", ": "] {
        title = title.replace(mark, " - ");
    }
    title.split(" - ").map(str::trim).filter(|n| words(n).len() > 1).map(String::from).collect()
}

/// Folk songs and covers: what other singers sing under the same name.
fn loans(t: &Track) -> Result<Vec<Lyrics>> {
    let mut out: Vec<Lyrics> = vec![];
    for name in names(t).iter().take(3) {
        let mut hits = ask(name, "", t.secs as f64)?;
        hits.extend(red(name, "", t.secs as f64).unwrap_or_default());
        let before = out.len();
        for h in hits.iter().filter(|h| h["trackName"].as_str().is_some_and(|n| words(&clean_title(n)) == words(name))) {
            let lines = match (h["syncedLyrics"].as_str(), h["plainLyrics"].as_str()) {
                (Some(s), _) => parse_lrc(s),
                (_, p) => untimed(p.unwrap_or("")),
            };
            let l = Lyrics { lines, done: true, ..Default::default() }.without_times();
            let all = |l: &Lyrics| l.lines.iter().flat_map(|l| words(&l.text)).collect::<Vec<_>>();
            // Some are written with look-alike letters of another alphabet.
            let mixed = l.lines.iter().flat_map(|l| l.text.split_whitespace()).any(|w| w.chars().any(|c| c.is_ascii_alphabetic()) && w.chars().any(|c| ('\u{400}'..'\u{500}').contains(&c)));
            if !l.lines.is_empty() && !mixed && out.iter().all(|o| all(o) != all(&l)) {
                out.push(l);
            }
            if out.len() == before + 5 {
                break;
            }
        }
    }
    Ok(out)
}

/// The video names the singer of this track.
fn sung_by(v: &Track, t: &Track) -> bool {
    let all = words(&format!("{} {}", v.title, v.artist));
    words(&t.lead).iter().all(|w| all.contains(w))
}

/// Videos of the song, by the same singer first; five at most.
fn same_video(t: &Track) -> Result<Vec<Track>> {
    let mut names = names(t);
    // A name of one word says enough only together with the singer.
    let short = names.is_empty();
    if short {
        names.push(clean_title(&t.title));
    }
    let Some(name) = names.last().filter(|n| !words(n).is_empty()) else { return Ok(vec![]) };
    let find = |q: &str| patient(|| net::videos(q));
    let mut found = find(&format!("{name} {}", t.lead))?;
    if short {
        found.retain(|v| sung_by(v, t));
    } else {
        found.extend(find(name)?);
    }
    let mut out: Vec<Track> = vec![];
    for v in found {
        let title = words(&v.title);
        if v.id != t.id && names.iter().any(|n| words(n).iter().all(|w| title.contains(w))) && out.iter().all(|o| o.id != v.id) {
            out.push(v);
        }
    }
    out.sort_by_key(|v| (!sung_by(v, t), v.secs.abs_diff(t.secs)));
    out.truncate(5);
    Ok(out)
}

/// The words of a song from the text below its video, and whether a heading calls them that.
fn below(about: &str) -> (Vec<Line>, bool) {
    let head = |l: &str| {
        let l = words(l).join(" ");
        l.len() < 60 && ["sozleri", "sozler", "sözlər", "sozlər", "lyrics", "lyric"].iter().any(|w| l.ends_with(w))
    };
    let mut rows = about.lines().map(str::trim).skip_while(|l| !head(l)).skip(1).skip_while(|l| l.is_empty());
    // Credits, links and tags follow the words.
    let over = |l: &str| l.contains("http") || l.contains('@') || l.starts_with('#') || l.contains(':');
    let text: Vec<&str> = rows.by_ref().take_while(|l| !over(l)).take(120).collect();
    let mut lines = untimed(&text.join("\n"));
    while lines.last().is_some_and(|l| l.text.is_empty()) {
        lines.pop();
    }
    if lines.len() >= 4 {
        return (lines, true);
    }
    // Often nothing announces them: the longest run of short lines that are no links or credits.
    let other = |l: &str| l.contains("http") || l.contains("www.") || l.contains(['@', '#', '/', '&', ':', '|', '=']) || l.chars().count() > 75;
    let rows: Vec<&str> = about.lines().map(str::trim).collect();
    let run = rows.split(|l| other(l)).map(|r| untimed(&r.join("\n"))).max_by_key(|r| r.iter().filter(|l| !l.text.is_empty()).count()).unwrap_or_default();
    let full: Vec<Vec<String>> = run.iter().map(|l| words(&l.text)).filter(|w| !w.is_empty()).collect();
    // Search terms name the singer in every line.
    let common = full.iter().flatten().map(|w| full.iter().filter(|l| l.contains(w)).count()).max().unwrap_or(0);
    let sung = full.len() >= 8 && common * 10 < full.len() * 7 && full.iter().filter(|l| l.len() > 1).count() * 10 >= full.len() * 7;
    (if sung { run } else { vec![] }, false)
}

/// How much two words or lines without spaces are alike, 1 for the same.
pub fn alike(a: &[char], b: &[char]) -> f64 {
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, x) in a.iter().enumerate() {
        let mut corner = row[0];
        row[0] = i + 1;
        for (j, y) in b.iter().enumerate() {
            let cost = (corner + (x != y) as usize).min(row[j] + 1).min(row[j + 1] + 1);
            corner = row[j + 1];
            row[j + 1] = cost;
        }
    }
    1.0 - row[b.len()] as f64 / a.len().max(b.len()).max(1) as f64
}

/// What YouTube heard, spelled the way people wrote it: every stretch that sounds like a written
/// line becomes that line, in whatever order and however often it is sung. Also says how much of
/// it was found.
fn corrected(said: net::Said, written: &[Lyrics]) -> (Lyrics, f64) {
    let heard: Vec<(f64, String, Vec<char>)> = said.words.into_iter().map(|(at, w)| (at, key(&w).chars().collect(), w)).map(|(at, k, w)| (at, w, k)).collect();
    let mut lines: Vec<(&str, Vec<char>)> = vec![];
    let all: Vec<Vec<char>> = written.iter().flat_map(|l| &l.lines).map(|l| key(&l.text).chars().collect()).collect();
    let usual = |k: &[char]| all.iter().filter(|o| *o == k).count();
    // Which lines come before a line in some text.
    let mut before: Vec<Vec<usize>> = vec![];
    for text in written {
        let mut last = None;
        for l in &text.lines {
            let k: Vec<char> = key(&l.text).chars().collect();
            if k.len() < 4 {
                continue;
            }
            // Who writes lyrics mistypes too: of almost equal lines, the usual spelling counts.
            let which = lines.iter().position(|o| o.1 == k || o.1.len().abs_diff(k.len()) < 3 && alike(&o.1, &k) > 0.93).unwrap_or(lines.len());
            if lines.get(which).is_some_and(|o| usual(&o.1) < usual(&k)) {
                lines[which] = (&l.text, k.clone());
            }
            if which == lines.len() {
                lines.push((&l.text, k));
                before.push(vec![]);
            }
            let known = &mut before[which];
            if let Some(l) = last.filter(|l| !known.contains(l)) {
                known.push(l);
            }
            last = Some(which);
        }
    }
    let known: Vec<(Vec<char>, &str)> = lines.iter().flat_map(|l| l.0.split_whitespace()).map(|w| (key(w).chars().collect(), w)).collect();
    // A word that nobody wrote but that sounds almost like a written one is that one.
    let spelled = |word: &(f64, String, Vec<char>)| {
        let like = known.iter().map(|k| (alike(&word.2, &k.0), k.1)).max_by(|a, b| a.0.total_cmp(&b.0));
        (word.0, like.filter(|l| (0.75..1.0).contains(&l.0)).map_or(word.1.clone(), |l| l.1.to_string()))
    };
    // The best way to cut the words heard into written lines and words that are in none, for every
    // number of words and every line that came last (or none): score, where from, and if by a line.
    let (n, none) = (heard.len(), lines.len());
    let after: Vec<usize> = (0..none).map(|l| before.iter().filter(|b| b.contains(&l)).count()).collect();
    let mut best = vec![vec![(f64::NEG_INFINITY, 0, none, false); none + 1]; n + 1];
    best[0][none].0 = 0.0;
    for i in 0..n {
        for last in 0..=none {
            if best[i][last].0 >= best[i + 1][last].0 {
                best[i + 1][last] = (best[i][last].0, i, last, false);
            }
        }
        let top = |a: &(f64, usize), b: &(f64, usize)| a.0.total_cmp(&b.0);
        let any = (0..=none).map(|l| (best[i][l].0, l)).max_by(top).unwrap_or((0.0, none));
        // Lines sound alike: the usual order decides. A chorus says little, many lines follow it.
        let from: Vec<(f64, usize)> = (0..none)
            .map(|w| before[w].iter().map(|l| (best[i][*l].0 + 0.3 * lines[w].1.len() as f64 / after[*l] as f64, *l)).chain([any]).max_by(top).unwrap_or(any))
            .collect();
        let mut piece: Vec<char> = vec![];
        for j in i..n.min(i + 16) {
            piece.extend(&heard[j].2);
            for (which, (_, line)) in lines.iter().enumerate() {
                if piece.len() * 10 < line.len() * 6 || piece.len() * 6 > line.len() * 10 {
                    continue;
                }
                let like = alike(&piece, line);
                let score = from[which].0 + (like - 0.5) * line.len() as f64;
                if like >= 0.6 && score > best[j + 1][which].0 {
                    best[j + 1][which] = (score, i, from[which].1, true);
                }
            }
        }
    }
    let mut cuts = vec![];
    let (mut at, mut last) = (n, (0..=none).max_by(|a, b| best[n][*a].0.total_cmp(&best[n][*b].0)).unwrap_or(none));
    while at > 0 {
        let (_, from, prior, line) = best[at][last];
        cuts.push((from, at, line.then_some(last)));
        (at, last) = (from, prior);
    }
    cuts.reverse();
    // A word or two that follow at once, like a repeated "aman", belong to the line before.
    let turkish = said.lang == "tr";
    let leave = |out: &mut Vec<Line>, loose: Vec<(f64, String)>| match out.last_mut() {
        Some(l) if !loose.is_empty() && loose.len() < 3 && loose[0].0 < l.end.unwrap_or(l.at) + 4.0 => {
            loose.iter().for_each(|w| l.text += &format!(" {}", w.1));
            l.end = loose.last().map(|w| w.0 + 1.5);
        }
        _ => out.extend(phrases(loose, turkish)),
    };
    let mut out: Vec<Line> = vec![];
    let mut loose: Vec<(f64, String)> = vec![];
    let mut sure = 0;
    for (from, to, which) in cuts {
        let Some(which) = which else {
            loose.push(spelled(&heard[from]));
            continue;
        };
        leave(&mut out, std::mem::take(&mut loose));
        sure += to - from;
        let last = heard[to - 1].0;
        let end = heard.get(to).map_or(last + 1.5, |n| n.0.min(last + 1.5));
        out.push(Line { at: heard[from].0, end: Some(end), text: lines[which].0.into(), words: vec![] });
    }
    leave(&mut out, loose);
    let times: Vec<(f64, String)> = heard.iter().map(|h| (h.0, h.2.iter().collect())).collect();
    (finish(Lyrics { lines: out, lang: said.lang, done: true, guess: true, checked: true, ..Default::default() }, &times), sure as f64 / n.max(1) as f64)
}

/// Lines out of a stream of words: a line ends at a full stop, at a breath or when it is long.
fn phrases(words: Vec<(f64, String)>, turkish: bool) -> Vec<Line> {
    let mut gaps: Vec<f64> = words.windows(2).map(|w| w[1].0 - w[0].0).collect();
    gaps.sort_by(f64::total_cmp);
    let pace = gaps.get(gaps.len() / 2).copied().unwrap_or(0.5);
    let breath = (pace * 2.5).max(1.2);
    let mut out: Vec<Line> = vec![];
    let mut open = false;
    for (i, (at, w)) in words.iter().enumerate() {
        if !open {
            out.push(Line { at: *at, ..Default::default() });
        }
        let Some(l) = out.last_mut() else { continue };
        if !l.text.is_empty() {
            l.text.push(' ');
        }
        l.text += w;
        l.words.push((*at, w.clone()));
        let gap = words.get(i + 1).map_or(f64::MAX, |n| n.0 - at);
        l.end = Some(at + gap.min(breath));
        let n = l.words.len();
        let torn = words.get(i + 1).is_some_and(|next| tie(w, &next.1, turkish) > PLAIN);
        open = gap < breath && (n < 7 || n < 10 && torn) && !(n > 1 && w.ends_with(['.', '!', '?'])) && !(n > 2 && w.ends_with(','));
    }
    out
}

/// Asks again after a pause if the line broke or the server had too much to do: lrclib turns
/// away whoever asks for several songs in a row, and asking again at once only prolongs that.
fn patient<T>(ask: impl Fn() -> Result<T>) -> Result<T> {
    for wait in [1, 3, 8] {
        match ask() {
            // The server understood and said no: that will not change.
            Err(e) if !matches!(e.downcast_ref(), Some(ureq::Error::StatusCode(400..=428 | 430..=499))) => std::thread::sleep(Duration::from_secs(wait)),
            r => return r,
        }
    }
    ask()
}

/// Songs on lrclib, the closest length first. Any singer if `artist` is empty.
fn ask(title: &str, artist: &str, secs: f64) -> Result<Vec<Value>> {
    patient(|| ask_once(title, artist, secs))
}

fn ask_once(title: &str, artist: &str, secs: f64) -> Result<Vec<Value>> {
    let v: Value = net::HTTP
        .get("https://lrclib.net/api/search")
        .config()
        .timeout_global(Some(Duration::from_secs(20)))
        .build()
        .query("track_name", title)
        .query("artist_name", artist)
        .header("User-Agent", "ezgi")
        .call()?
        .body_mut()
        .read_json()?;
    Ok(nearest(if let Value::Array(a) = v { a } else { vec![] }, secs))
}

fn nearest(mut hits: Vec<Value>, secs: f64) -> Vec<Value> {
    let off = |r: &Value| (r["duration"].as_f64().unwrap_or(0.0) - secs).abs();
    hits.sort_by(|a, b| off(a).total_cmp(&off(b)));
    hits
}

/// The same from lrc.red, which knows far more songs, in the shape of lrclib's answers.
fn red(title: &str, artist: &str, secs: f64) -> Result<Vec<Value>> {
    let get = |url: &str, q: &[(&str, &str)]| {
        patient(|| Ok(net::HTTP.get(url).config().timeout_global(Some(Duration::from_secs(20))).build().query_pairs(q.iter().copied()).header("User-Agent", "ezgi").call()?.body_mut().read_to_string()?))
    };
    let (name, by) = (words(title), words(artist));
    let fits = |h: &Value| {
        let (title, artist) = (h["title"].as_str().unwrap_or(""), h["artist"].as_str().unwrap_or(""));
        // Some singers are filed under their Japanese name: there the length has to do.
        let foreign = !artist.chars().any(|c| c.is_ascii_alphabetic()) && (h["duration"].as_f64().unwrap_or(0.0) - secs).abs() < 2.0;
        words(&clean_title(title)) == name && (by.is_empty() || foreign || words(artist).iter().any(|w| by.contains(w)))
    };
    // Asked for both at once it often finds nothing, above all in Turkish, but each alone it knows.
    let both = format!("{title} {artist}");
    let mut hits: Vec<Value> = vec![];
    for q in [both.trim(), title, artist] {
        if hits.is_empty() && !q.is_empty() {
            let v: Value = serde_json::from_str(&get("https://lrc.red/search.json", &[("q", q)])?)?;
            hits.extend(v["hits"].as_array().into_iter().flatten().filter(|h| fits(h)).cloned());
        }
    }
    // Every song is a file of its own; the nearest three are all that could be used.
    let hits: Vec<Value> = nearest(hits, secs).into_iter().take(3).collect();
    let files: Vec<Result<Option<Value>>> = std::thread::scope(|s| {
        let jobs: Vec<_> = hits.iter().map(|h| s.spawn(|| {
            let id = h["isrc"].as_str().filter(|i| i.chars().all(|c| c.is_ascii_alphanumeric())).unwrap_or("-");
            match get(&format!("https://lrc.red/s/{id}.lyricsfile.yaml"), &[]) {
                Ok(f) => Ok(Some(red_song(h, &f))),
                Err(e) if matches!(e.downcast_ref(), Some(ureq::Error::StatusCode(404))) => Ok(None),
                Err(e) => Err(e),
            }
        })).collect();
        jobs.into_iter().map(|j| j.join().unwrap_or(Ok(None))).collect()
    });
    Ok(files.into_iter().collect::<Result<Vec<_>>>()?.into_iter().flatten().collect())
}

/// A file of lrc.red is indented more than lrclib's, and holds the lines and the plain text too.
fn red_song(hit: &Value, file: &str) -> Value {
    let (mut part, mut flat, mut timed, mut plain) = ("", String::new(), String::new(), String::new());
    let (mut text, mut from, mut end) = (String::new(), 0.0, 0.0);
    let stamp = |ms: f64| format!("[{}:{:.3}]", (ms / 60000.0) as u32, ms % 60000.0 / 1000.0);
    for row in file.lines() {
        if !row.is_empty() && !row.starts_with(' ') {
            part = row;
        }
        let inner = row.strip_prefix("  ").unwrap_or("");
        if part.starts_with("plain:") {
            if row == part {
                continue;
            }
            plain += &format!("{inner}\n");
            continue;
        }
        let inside = part == "lines:" && row != part;
        flat += &format!("{}\n", if inside { inner.strip_prefix("    ").map_or(inner.into(), |w| format!("  {w}")) } else { row.to_string() });
        if !inside {
            continue;
        }
        let ms = |v: &str| v.trim().parse::<f64>().unwrap_or(0.0);
        if let Some(t) = inner.strip_prefix("- text: ") {
            text = serde_json::from_str(t.trim()).unwrap_or_else(|_| t.trim().into());
        } else if let Some(v) = inner.strip_prefix("  start_ms: ") {
            from = ms(v);
            // An empty line where it paused.
            if end > 0.0 && from - end > 500.0 {
                timed += &format!("{}\n", stamp(end));
            }
            timed += &format!("{}{text}\n", stamp(from));
        } else if let Some(v) = inner.strip_prefix("  end_ms: ") {
            end = ms(v).max(from);
        }
    }
    let some = |s: String| if s.trim().is_empty() { Value::Null } else { json!(s) };
    json!({ "trackName": hit["title"], "artistName": hit["artist"], "duration": hit["duration"], "hasWordSync": flat.contains("\n  words:"), "lyricsfile": flat, "syncedLyrics": some(timed), "plainLyrics": some(plain) })
}

fn word_timed(hits: &[Value]) -> impl Iterator<Item = (&Value, Lyrics)> {
    hits.iter().filter(|r| r["hasWordSync"] == true).filter_map(|r| Some((r, parse_words(r["lyricsfile"].as_str()?)))).filter(|l| !l.1.lines.is_empty())
}

/// lrclib alone: another cut would run out of step, so only trust a close length.
fn pick(hits: &[Value], secs: f64) -> Lyrics {
    let off = |r: &Value| if secs > 0.0 { (r["duration"].as_f64().unwrap_or(0.0) - secs).abs() } else { 0.0 };
    if let Some((_, l)) = word_timed(hits).find(|(r, _)| off(r) < 2.5) {
        return l;
    }
    let lines = match hits.iter().filter(|r| off(r) < 5.0).find_map(|r| r["syncedLyrics"].as_str()) {
        Some(s) => parse_lrc(s),
        None => untimed(hits.iter().find_map(|r| r["plainLyrics"].as_str()).unwrap_or("")),
    };
    finish(Lyrics { lines, ..Default::default() }, &[])
}

fn parse_lrc(s: &str) -> Vec<Line> {
    let mut out = vec![];
    for line in s.lines() {
        let mut rest = line.trim();
        let mut at = vec![];
        while let Some((tag, tail)) = rest.strip_prefix('[').and_then(|r| r.split_once(']')) {
            if let Some((m, s)) = tag.split_once(':')
                && let (Ok(m), Ok(s)) = (m.parse::<f64>(), s.parse::<f64>())
            {
                at.push(m * 60.0 + s);
            }
            rest = tail.trim();
        }
        out.extend(at.into_iter().map(|at| Line { at, text: rest.to_string(), ..Default::default() }));
    }
    out.sort_by(|a, b| a.at.total_cmp(&b.at));
    // An empty line says when the one before it is over.
    for i in 1..out.len() {
        if out[i].text.is_empty() {
            out[i - 1].end = Some(out[i].at);
        }
    }
    out.retain(|l| !l.text.is_empty());
    out
}

/// Chinese and Japanese are written without spaces between words.
pub fn no_spaces(c: char) -> bool {
    ('\u{2E80}'..='\u{9FFF}').contains(&c) || ('\u{FF00}'..='\u{FFEF}').contains(&c)
}

/// lrclib's word-timed YAML. It is machine-written in one fixed layout, so reading it by
/// line is enough; a word without a trailing space continues in the next entry.
fn parse_words(s: &str) -> Lyrics {
    let mut l = Lyrics::default();
    let mut word: Option<String> = None;
    let mut glue = false;
    let mut inside = false;
    for row in s.lines() {
        if let Some(lang) = row.strip_prefix("  language: ") {
            l.lang = lang.trim_matches(['\'', '"']).into();
        }
        if !row.starts_with([' ', '-']) {
            inside = row == "lines:";
        }
        if !inside {
            continue;
        }
        let ms = |v: &str| v.trim().parse::<f64>().ok().map(|v| v / 1000.0);
        if row.starts_with("- ") {
            l.lines.push(Line::default());
            glue = false;
        }
        let Some(line) = l.lines.last_mut() else { continue };
        if let Some(v) = row.strip_prefix("  start_ms: ") {
            line.at = ms(v).unwrap_or(0.0);
        } else if let Some(v) = row.strip_prefix("  end_ms: ") {
            line.end = ms(v);
        } else if let Some(v) = row.strip_prefix("  - text: ") {
            word = Some(match v.as_bytes().first() {
                Some(b'\'') => v.trim_end().trim_start_matches('\'').strip_suffix('\'').unwrap_or(v).replace("''", "'"),
                Some(b'"') => serde_json::from_str(v.trim_end()).unwrap_or_else(|_| v.trim_matches('"').into()),
                _ => v.into(),
            });
        } else if let Some(at) = row.strip_prefix("    start_ms: ").and_then(ms)
            && let Some(w) = word.take()
        {
            line.text += &w;
            match line.words.last_mut().filter(|_| glue) {
                Some(last) => last.1 += w.trim(),
                None if !w.trim().is_empty() => line.words.push((at, w.trim().into())),
                None => {}
            }
            glue = !w.ends_with(' ') && !w.chars().last().is_some_and(no_spaces);
        }
    }
    l.lines.retain(|l| !l.words.is_empty());
    l
}

// ---------- Timing ----------

/// A word without case, accents and punctuation, to compare two spellings of it.
fn key(w: &str) -> String {
    w.to_lowercase()
        .chars()
        .filter(|c| c.is_alphanumeric())
        .map(|c| match c {
            'ı' | 'î' | 'í' | 'ï' => 'i',
            'ş' => 's',
            'ç' => 'c',
            'ğ' => 'g',
            'ö' | 'ó' | 'ô' => 'o',
            'ü' | 'û' | 'ú' => 'u',
            'â' | 'á' | 'à' | 'ä' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'ñ' => 'n',
            c => c,
        })
        .collect()
}

/// Roughly how long a word takes to sing.
fn weight(w: &str) -> f64 {
    let vowels = key(w).chars().filter(|c| "aeiouy".contains(*c) || no_spaces(*c) || ('\u{400}'..='\u{D7FF}').contains(c)).count();
    vowels.max(1) as f64 + 0.35
}

/// Words, or a few characters at a time where the script does not put spaces.
fn split(line: &str) -> Vec<String> {
    let mut out = vec![];
    for w in line.split_whitespace() {
        let c: Vec<char> = w.chars().collect();
        let size = if c.iter().any(|c| no_spaces(*c)) { 4 } else { c.len() };
        out.extend(c.chunks(size).map(|c| c.iter().collect::<String>()));
    }
    out
}

fn fuse(lines: &[Line], hits: &[Value]) -> Lyrics {
    let mut lang = String::new();
    // A closer length comes first, but any cut will do as long as the words fit.
    for (_, other) in word_timed(hits).take(4) {
        let words: Vec<(f64, String)> = other.lines.iter().flat_map(|l| &l.words).flat_map(|(at, w)| split(w).into_iter().map(|w| (*at, key(&w)))).filter(|w| !w.1.is_empty()).collect();
        lang = other.lang;
        if let Some(shift) = offset(lines, &words) {
            let words: Vec<_> = words.into_iter().map(|(at, w)| (at - shift, w)).collect();
            return finish(Lyrics { lines: lines.to_vec(), lang, ..Default::default() }, &words);
        }
    }
    finish(Lyrics { lines: lines.to_vec(), lang, ..Default::default() }, &[])
}

/// How much later `words` are than `lines`, if they are the same song.
fn offset(lines: &[Line], words: &[(f64, String)]) -> Option<f64> {
    let mut pairs: HashMap<(&str, &str), Vec<f64>> = HashMap::new();
    for w in words.windows(2) {
        pairs.entry((&w[0].1, &w[1].1)).or_default().push(w[0].0);
    }
    let mut diffs = vec![];
    for l in lines {
        let k: Vec<String> = split(&l.text).iter().map(|w| key(w)).filter(|k| !k.is_empty()).take(2).collect();
        if let [a, b] = &k[..] {
            diffs.extend(pairs.get(&(a.as_str(), b.as_str())).into_iter().flatten().map(|at| at - l.at));
        }
    }
    // Repeated lines pair up wrongly in many ways, but rightly only in one.
    diffs.sort_by(f64::total_cmp);
    let near = |d: f64| diffs.iter().filter(|x| (*x - d).abs() < 0.4).count();
    let mode = diffs.iter().copied().max_by_key(|d| near(*d))?;
    if near(mode) < 3.max(lines.len() / 5) {
        return None;
    }
    let close: Vec<f64> = diffs.iter().copied().filter(|x| (x - mode).abs() < 0.4).collect();
    Some(close[close.len() / 2])
}

/// Nobody sings several words at once. Where a source gives them the same time only the first one's
/// is known, and the others are spread by syllable until the next.
fn unheap(line: &mut Line) {
    let w = &mut line.words;
    let mut a = 0;
    while a < w.len() {
        let b = (a + 1..w.len()).find(|b| w[*b].0 - w[a].0 >= 0.03).unwrap_or(w.len());
        if b > a + 1 {
            let (start, sum) = (w[a].0, w[a..b].iter().map(|w| weight(&w.1)).sum::<f64>());
            let stop = w.get(b).map_or(line.end.unwrap_or(f64::MAX), |n| n.0).min(start + 0.4 * sum).max(start);
            let mut at = start;
            for w in &mut w[a..b] {
                w.0 = at;
                at += (stop - start) * weight(&w.1) / sum;
            }
        }
        a = b;
    }
}

/// Give every word of every line a time: from `heard` where it has the word, spread by
/// syllable between those that have one.
fn finish(mut l: Lyrics, heard: &[(f64, String)]) -> Lyrics {
    for i in 0..l.lines.len() {
        let next = l.lines.get(i + 1).map_or(f64::MAX, |n| n.at);
        let line = &mut l.lines[i];
        if line.at < 0.0 {
            continue;
        }
        let words = split(&line.text);
        let total: f64 = words.iter().map(|w| weight(w)).sum();
        // Without an end, or with one far too late, assume an ordinary pace.
        let end = line.end.unwrap_or(f64::MAX).min(next.max(line.at + 0.3)).min(line.at + total * 0.5 + 1.0);
        let from = heard.partition_point(|h| h.0 < line.at - 0.7);
        let to = heard.partition_point(|h| h.0 < next.min(end + 3.0) - 0.1);
        let mut times = common(&words, &heard[from..to.max(from)]);
        let sung = times.iter().flatten().next_back().is_some();
        if times.first().is_some_and(Option::is_none) {
            let first = times.iter().flatten().next().copied().unwrap_or(f64::MAX);
            times[0] = Some(line.at.min(first));
        }
        // Between two known times, and from the last known one to the end.
        let mut a = 0;
        while a < words.len() {
            let b = (a + 1..words.len()).find(|b| times[*b].is_some());
            let start = times[a].unwrap_or(line.at);
            let stop = b.and_then(|b| times[b]).unwrap_or(if sung { (start + 0.4 * words[a..].iter().map(|w| weight(w)).sum::<f64>()).min(next) } else { end }).max(start);
            let b = b.unwrap_or(words.len());
            let sum: f64 = words[a..b].iter().map(|w| weight(w)).sum();
            let mut at = start;
            for k in a..b {
                times[k] = Some(at);
                at += (stop - start) * weight(&words[k]) / sum;
            }
            a = b;
        }
        line.end = Some(if sung { end.max(times.last().copied().flatten().unwrap_or(end) + 0.3) } else { end }.min(next.max(line.at + 0.3)));
        line.words = times.into_iter().map(|t| t.unwrap_or(line.at)).zip(words).collect();
        unheap(line);
    }
    l
}

/// Times of the longest common run of words, in order.
fn common(words: &[String], heard: &[(f64, String)]) -> Vec<Option<f64>> {
    let (n, m) = (words.len(), heard.len());
    let keys: Vec<String> = words.iter().map(|w| key(w)).collect();
    let mut best = vec![vec![0u16; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            best[i][j] = if !keys[i].is_empty() && keys[i] == heard[j].1 { best[i + 1][j + 1] + 1 } else { best[i + 1][j].max(best[i][j + 1]) };
        }
    }
    let mut out = vec![None; n];
    let (mut i, mut j) = (0, 0);
    while i < n && j < m {
        if !keys[i].is_empty() && keys[i] == heard[j].1 {
            out[i] = Some(heard[j].0);
            (i, j) = (i + 1, j + 1);
        } else if best[i + 1][j] >= best[i][j + 1] {
            i += 1;
        } else {
            j += 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(at: f64, end: f64, text: &str) -> Line {
        Line { at, end: Some(end), text: text.into(), words: vec![] }
    }
    fn heard(v: &[(f64, &str)]) -> Vec<(f64, String)> {
        v.iter().map(|(a, w)| (*a, key(w))).collect()
    }

    #[test]
    fn a_title_holds_several_names() {
        let t = |title: &str| names(&Track { title: title.into(), ..serde_json::from_str(r#"{"id":"","title":"","artist":"","lead":"","album":"","secs":0,"art":""}"#).unwrap() });
        assert_eq!(t("Kıraç - Kibar Gelin  I Gölgeler"), ["Kibar Gelin"]);
        assert_eq!(t("Zeynep - Elimden Bir Şey Gelmez (Official Audio)"), ["Elimden Bir Şey Gelmez"]);
        assert!(t("Resim").is_empty());
    }

    #[test]
    fn borrowed_words_can_be_read_until_the_ear_is_done() {
        let loan = Lyrics { lines: untimed("bir\niki"), ..Default::default() };
        let l = Lyrics { loans: vec![loan], ..Default::default() };
        assert!(l.unheard() && l.to_read().is_some_and(|l| l.len() == 2));
        assert!(Lyrics::default().to_read().is_none());
        assert!(Lyrics { lines: vec![line(1.0, 2.0, "bir")], ..l }.to_read().is_none());
    }

    #[test]
    fn misheard_words_are_put_right() {
        let words = "bir şarkı mavisalimanı limandır liman aman uyan alim uyan uyan mağusa limanı limandir liman aman baman".split(' ');
        let said = net::Said { words: words.enumerate().map(|(i, w)| (i as f64, w.to_string())).collect(), lang: "tr".into(), written: vec![], about: String::new() };
        let written = Lyrics { lines: untimed("Mağusa Limanı\nLimandır liman, aman\n\nUyan Ali'm, uyan uyan"), ..Default::default() };
        let (l, sure) = corrected(said, &[written]);
        assert_eq!(l.lines.iter().map(|l| (l.at, l.text.as_str())).collect::<Vec<_>>(), [(0.0, "bir şarkı"), (2.0, "Mağusa Limanı"), (3.0, "Limandır liman, aman"), (6.0, "Uyan Ali'm, uyan uyan"), (10.0, "Mağusa Limanı"), (12.0, "Limandır liman, aman aman")]);
        assert!(sure > 0.8 && l.lines[3].words[2].0 == 8.0);

        // Halfway between two written lines: the one that belongs here.
        let words = "gerdanı benli güzel evlerinin önü lal amman yanar da yüreğim gülhandır".split(' ');
        let said = net::Said { words: words.enumerate().map(|(i, w)| (i as f64, w.to_string())).collect(), ..Default::default() };
        let written = Lyrics { lines: untimed("Evlerinin önü handır aman\nYanar da yüreğim külhandır\nGerdanı benli güzel\nEvlerinin önü lale aman\nBen kül oldum\nGerdanı benli güzel\nEvlerinin önü mersin aman"), ..Default::default() };
        assert_eq!(corrected(said, &[written]).0.lines[1].text, "Evlerinin önü handır aman");
    }

    #[test]
    fn what_was_not_found_is_not_searched_at_every_play() {
        let dir = std::env::temp_dir().join(format!("ezgi-{}-bos", std::process::id()));
        let t = Track { id: "abcdefghijk".into(), title: "Yok".into(), ..Default::default() };
        let kept = |l: Lyrics| {
            let _ = std::fs::remove_dir_all(&dir);
            keep(&t, &dir, &l);
            cached(&t, &dir).unwrap().exists()
        };
        let line = Line { at: -1.0, text: "Bir söz".into(), ..Default::default() };
        // Not if a place did not answer, nor while the ear has something left to try.
        assert!(!kept(Lyrics::default()));
        assert!(!kept(Lyrics { done: true, lines: vec![line.clone()], ..Default::default() }));
        assert!(!kept(Lyrics { done: true, loans: vec![Lyrics::default()], ..Default::default() }));
        assert!(kept(Lyrics { done: true, guess: true, lines: vec![line], ..Default::default() }));
        assert!(kept(Lyrics { done: true, ..Default::default() }));
        // Nothing is asked: this id does not exist, so an answer can only come from the file.
        let mut shown = vec![];
        fetch(&t, &dir, |l| shown.push(l));
        assert!(shown.len() == 1 && shown[0].lines.is_empty() && shown[0].done);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn words_below_a_video_are_found() {
        let about = "Yeni albüm: http://x\n\nŞarkı Sözleri\nZor bu halim\nElimden bir şey gelmez\n\nBu aşka yerim yoksa\nGidiyorum\n\nSöz-Müzik: Biri\n#ilk";
        assert_eq!(below(about).0.iter().map(|l| l.text.as_str()).collect::<Vec<_>>(), ["Zor bu halim", "Elimden bir şey gelmez", "", "Bu aşka yerim yoksa", "Gidiyorum"]);
        assert!(below("Takip edin\nhttp://x").0.is_empty());
        // Without a heading, between credits and links; search terms are no words of a song.
        let bare = "SÖZ & MÜZİK BİRİ\nÖyle bakma yüzüme\nAklım sende kalacak\nBir bıraksam kalbimi\nSana aşık olacak\n\nKim çizdi kaderi\nKim çeldi kalbi\nAllah bilir belki\nÇöpçatan çattı bizi\nhttp://x";
        let (lines, sure) = below(bare);
        assert_eq!((lines.len(), lines[0].text.as_str(), sure), (9, "Öyle bakma yüzüme", false));
        // A heading in capitals or in Azerbaijani, and a chorus that repeats one word.
        assert!(below("SÖZLERİ:\nBir\nİki\nÜç\nDört\n\nBİRİ\n2006").1 && below("Keçid: x\n\nSözlər:\n\nBir\nİki\nÜç\nDört\n#ilk").1);
        let chorus = "1977 / PLAK\n\nNerelerdeydin beni bırakıp\nGiden güzel sevgilim\nBulamadım izini\nBir kez duyamadım\nNerede, nerede, nerede\nNerede olursan ol\nBeni de, beni de\nBeni de al yanına";
        assert_eq!(below(chorus).0.len(), 8);
        assert!(below(&"\nbiri bir şarkı\nbiri canlı\nbiri konser\nbiri klip".repeat(4)).0.is_empty());
    }

    #[test]
    fn times_of_another_cut_are_moved() {
        let texts: Vec<Line> = (0..14).map(|i| Line { at: 10.0 + 8.0 * i as f64, end: None, text: format!("satır {i}"), words: vec![(10.5 + 8.0 * i as f64, "x".into())] }).collect();
        let l = Lyrics { lines: texts, ..Default::default() };
        let ear = |f: &dyn Fn(f64) -> f64| l.lines.iter().map(|l| (f(l.at), f(l.at) + 2.0)).collect::<Vec<_>>();
        assert!(l.moved(&ear(&|t| t + 0.3)).is_none());
        let late = l.moved(&ear(&|t| t + 20.0)).unwrap();
        assert!((late.lines[3].at - 54.0).abs() < 0.01 && (late.lines[3].words[0].0 - 54.5).abs() < 0.01 && !late.guess);
        let slow = l.moved(&ear(&|t| t * 1.02 + 1.0)).unwrap();
        assert!((slow.lines[11].at - 100.96).abs() < 0.1);
        // Something was added in the middle.
        let cut = l.moved(&ear(&|t| if t < 55.0 { t } else { t + 30.0 })).unwrap();
        assert!(cut.lines[0].at == 10.0 && cut.lines[11].at == 128.0);
        // The ear alone lost its way for a while.
        assert!(l.moved(&ear(&|t| if (40.0..75.0).contains(&t) { t + t / 6.0 } else { t })).is_none());
    }

    #[test]
    fn heard_words_become_lines() {
        let w = [(1.0, "Zor"), (1.6, "halim,"), (2.2, "anla"), (2.8, "beni."), (3.4, "Son"), (4.0, "olacak"), (9.0, "isem")].map(|(a, w)| (a, w.to_string()));
        let l = phrases(w.to_vec(), true);
        assert_eq!(l.iter().map(|l| l.text.as_str()).collect::<Vec<_>>(), ["Zor halim, anla beni.", "Son olacak", "isem"]);
        assert!(l[1].end.unwrap() < 6.0 && l[1].words[1].0 == 4.0);
    }

    #[test]
    fn a_video_leads_to_the_song_it_shows() {
        let track = |id: &str, title: &str, by: &str| Track { id: id.into(), title: title.into(), artist: by.into(), lead: by.into(), album: String::new(), secs: 167, art: String::new() };
        let video = track("v", "Kıraç - Kibar Gelin  I Gölgeler", "Manay Tv");
        let found = vec![track("a", "Gölgeler", "Kıraç"), track("b", "Kibar Gelin (Canlı)", "Kıraç"), track("c", "Kibar Gelin", "Başkası"), track("d", "Kibar Gelinim", "Kıraç"), track("v", "Kibar Gelin", "Kıraç")];
        assert_eq!(likely(&video, found).iter().map(|t| t.id.as_str()).collect::<Vec<_>>(), ["b", "a"]);
    }

    /// Words of other singers against the known times of the same song, and what the ear makes of
    /// songs without times: TRACKS=tracks.json cargo test by_ear -- --ignored --nocapture
    #[test]
    #[ignore]
    fn by_ear() {
        let tracks: Vec<Track> = serde_json::from_slice(&std::fs::read(std::env::var("TRACKS").unwrap()).unwrap()).unwrap();
        let next = std::sync::atomic::AtomicUsize::new(0);
        std::thread::scope(|s| {
            for _ in 0..3 {
                s.spawn(|| {
                    while let Some(t) = tracks.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
                        let mut real = Lyrics::default();
                        fetch(t, Path::new("/nonexistent"), |l| real = l);
                        let known = !real.lines.is_empty() && !real.untimed();
                        let l = if known { Lyrics { loans: loans(t).unwrap_or_default(), ..Default::default() } } else { real.clone() };
                        let name = format!("{} - {}", t.lead, t.title);
                        if !l.unheard() {
                            println!("{name}: nothing to try");
                            continue;
                        }
                        let from = std::time::Instant::now();
                        let ear = match crate::sound::Song::open(&t.id).and_then(|s| crate::sound::listen(&s, true, |_| true)) {
                            Ok(e) => e,
                            Err(e) => { println!("{name}: {e}"); continue }
                        };
                        let (own, tried, heard) = (l.lines.len(), l.loans.len(), from.elapsed());
                        let shown = l.lines.len();
                        let found = l.by_ear(&ear);
                        if std::env::var("SHOW").is_ok() { println!("== {name} (written down {shown})"); for f in &found.lines { println!("  {:.1} {}", f.at, f.text); } }
                        let timed = !found.lines.is_empty() && !found.untimed();
                        // Each line against the nearest line of the same words.
                        let mut off: Vec<f64> = found.lines.iter().filter_map(|f| real.lines.iter().filter(|r| known && key(&r.text) == key(&f.text)).map(|r| (r.at - f.at).abs()).min_by(f64::total_cmp)).collect();
                        off.sort_by(f64::total_cmp);
                        println!("{name}: own {own}, others {tried}, timed {timed} ({} lines), same {} off median {:.2} 90% {:.2}, heard {heard:.1?} all {:.1?}", found.lines.len(), off.len(), off.get(off.len() / 2).unwrap_or(&-1.0), off.get(off.len() * 9 / 10).unwrap_or(&-1.0), from.elapsed());
                    }
                });
            }
        });
    }

    /// Known times against what the ear finds for the same words, with the songs on disk:
    /// TRACKS=tracks.json SONGS=folder KEEP=folder cargo test --profile quick tuned -- --ignored --nocapture
    #[test]
    #[ignore]
    fn tuned() {
        let var = |n: &str| std::env::var(n).unwrap();
        let tracks: Vec<Track> = serde_json::from_slice(&std::fs::read(var("TRACKS")).unwrap()).unwrap();
        let next = std::sync::atomic::AtomicUsize::new(0);
        let all = std::sync::Mutex::new(vec![]);
        std::thread::scope(|s| {
            for _ in 0..6 {
                s.spawn(|| {
                    while let Some(t) = tracks.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
                        let mut real = Lyrics::default();
                        fetch(t, Path::new(&var("KEEP")), |l| real = l);
                        let file = format!("{}/{}.m4a", var("SONGS"), t.id);
                        if real.lines.is_empty() || real.untimed() || real.guess || !Path::new(&file).exists() {
                            continue;
                        }
                        let ear = crate::sound::listen(&crate::sound::Song::open(&file).unwrap(), true, |_| true).unwrap();
                        let words = real.clone().without_times();
                        let Some(times) = ear.align(&words.stanzas()) else {
                            println!("{:28.28} not convinced", t.title);
                            continue;
                        };
                        let mut off: Vec<f64> = real.lines.iter().zip(&times).map(|(l, t)| (l.at - t.0).abs()).collect();
                        off.sort_by(f64::total_cmp);
                        println!("{:28.28} median {:.2} 90% {:.2} over 1 s {}/{}", t.title, off[off.len() / 2], off[off.len() * 9 / 10], off.iter().filter(|o| **o > 1.0).count(), off.len());
                        all.lock().unwrap().extend(off);
                    }
                });
            }
        });
        let mut all = all.into_inner().unwrap();
        all.sort_by(f64::total_cmp);
        println!("ALL {} median {:.3} 90% {:.2} over 1 s {:.1}%", all.len(), all[all.len() / 2], all[all.len() * 9 / 10], all.iter().filter(|o| **o > 1.0).count() as f64 * 100.0 / all.len() as f64);
    }

    /// How early half a song is understood, and how far that is from the whole:
    /// SONGS=folder KEEP=folder TRACKS=tracks.json cargo test --profile quick halves -- --ignored --nocapture
    #[test]
    #[ignore]
    fn halves() {
        let var = |n: &str| std::env::var(n).unwrap();
        let tracks: Vec<Track> = serde_json::from_slice(&std::fs::read(var("TRACKS")).unwrap()).unwrap();
        std::thread::scope(|s| {
            for t in &tracks {
                s.spawn(move || {
                    let file = format!("{}/{}.m4a", var("SONGS"), t.id);
                    let mut real = Lyrics::default();
                    fetch(t, Path::new(&var("KEEP")), |l| real = l);
                    let Ok(song) = crate::sound::Song::open(&file) else { return };
                    let l = if real.unheard() { real } else { real.without_times() };
                    let (mut fits, mut next, mut out) = (None, 20.0, vec![]);
                    let Ok(ear) = crate::sound::listen(&song, true, |ear| {
                        if ear.secs() > next {
                            next += 10.0;
                            let from = std::time::Instant::now();
                            out.push((ear.secs(), l.so_far(ear, &mut fits), from.elapsed()));
                        }
                        true
                    }) else { return };
                    let whole = l.by_ear(&ear);
                    let mut text = format!("== {} whole {}\n", t.title, whole.lines.len());
                    for (at, l, took) in out {
                        let l = l.unwrap_or_default();
                        let off = l.lines.iter().zip(&whole.lines).filter(|(a, b)| a.text == b.text && (a.at - b.at).abs() > 0.5).count();
                        text += &format!("  {at:.0} s: {} lines, {off} elsewhere, took {took:.0?}\n", l.lines.len());
                    }
                    println!("{text}");
                });
            }
        });
    }

    /// What each place has for a song: TRACKS=tracks.json cargo test places -- --ignored --nocapture
    #[test]
    #[ignore]
    fn places() {
        let tracks: Vec<Track> = serde_json::from_slice(&std::fs::read(std::env::var("TRACKS").unwrap()).unwrap()).unwrap();
        for t in &tracks {
            println!("== {} - {}, {} s", t.lead, t.title, t.secs);
            for name in names(t) {
                println!("   lrclib, anybody's {name:?}: {:?}", ask(&name, "", 0.0).map(|h| h.len()));
            }
            println!("   lrc.red: {:?}", red(&clean_title(&t.title), &t.lead, t.secs as f64).map(|h| h.iter().map(|h| format!("{} s, words {}, lines {}", h["duration"], h["hasWordSync"], h["syncedLyrics"].is_string())).collect::<Vec<_>>()));
            println!("   lent {:?}", loans(t).map(|l| l.len()));
            let v = same_video(t).inspect_err(|e| println!("   videos: {e}")).unwrap_or_default();
            for (v, h) in at_once(std::iter::once(t.clone()).chain(v).collect(), |v| patient(|| net::captions(&v.id))) {
                let h = h.map(|h| format!("heard {} {:?}, by hand {}, below {:?}", h.words.len(), h.lang, h.written.len(), { let b = below(&h.about); (b.0.len(), b.1) }));
                println!("   {} {:?} {} s, by the singer {}: {h:?}", v.id, v.title, v.secs, sung_by(&v, t));
            }
        }
    }

    /// What lrc.red changes about the times of songs that are known:
    /// KEEP=folder TRACKS=tracks.json cargo test agree -- --ignored --nocapture
    #[test]
    #[ignore]
    fn agree() {
        let var = |n: &str| std::env::var(n).unwrap();
        let tracks: Vec<Track> = serde_json::from_slice(&std::fs::read(var("TRACKS")).unwrap()).unwrap();
        for t in &tracks {
            let title = clean_title(&t.title);
            let (lrclib, red) = (ask(&title, &t.lead, t.secs as f64), red(&title, &t.lead, t.secs as f64));
            let (Ok(a), Ok(b)) = (lrclib, red) else { println!("{}: no answer", t.title); continue };
            let kept: Lyrics = serde_json::from_slice(&std::fs::read(format!("{}/{}.json", var("KEEP"), t.id)).unwrap()).unwrap();
            let hits = |v: Vec<Value>| move || Some(v);
            let without = find_with(t, [hits(a.clone()), hits(vec![])], &mut |_| ());
            let with = find_with(t, [hits(a.clone()), hits(b.clone())], &mut |_| ());
            let flat = |l: &Lyrics| l.lines.iter().flat_map(|l| l.words.iter().map(|w| (w.0, key(&w.1)))).collect::<Vec<_>>();
            let heaped = |l: &Lyrics| l.lines.iter().flat_map(|l| l.words.windows(2)).filter(|w| w[1].0 - w[0].0 < 0.03).count();
            let off = |l: &Lyrics| {
                let (k, l) = (flat(&kept), flat(l));
                let mut d: Vec<f64> = l.iter().filter_map(|w| k.iter().filter(|k| k.1 == w.1).map(|k| (k.0 - w.0).abs()).min_by(f64::total_cmp)).collect();
                d.sort_by(f64::total_cmp);
                if d.is_empty() { "-".into() } else { format!("{:.2}/{:.2}", d[d.len() / 2], d[d.len() * 9 / 10]) }
            };
            println!("{:26.26} kept: guess {} checked {} heaped {} | without: {} words {} off {} heaped {} | with: {} words {} off {} heaped {} | red {}", t.title, kept.guess, kept.checked, heaped(&kept), if without.untimed() { "untimed" } else { "timed" }, flat(&without).len(), off(&without), heaped(&without), if with.untimed() { "untimed" } else { "timed" }, flat(&with).len(), off(&with), heaped(&with), b.iter().map(|h| format!("{:+.1}{}", h["duration"].as_f64().unwrap_or(0.0) - t.secs as f64, if h["hasWordSync"] == true { "w" } else if h["syncedLyrics"].is_string() { "l" } else { "-" })).collect::<Vec<_>>().join(" "));
        }
    }

    /// How many songs get lyrics: TRACKS=tracks.json cargo test coverage -- --ignored --nocapture
    #[test]
    #[ignore]
    fn coverage() {
        let tracks: Vec<Track> = serde_json::from_slice(&std::fs::read(std::env::var("TRACKS").unwrap()).unwrap()).unwrap();
        let next = std::sync::atomic::AtomicUsize::new(0);
        std::thread::scope(|s| {
            for _ in 0..6 {
                s.spawn(|| {
                    while let Some(t) = tracks.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
                        let first = find(t, &mut |_| ());
                        let mut last = Lyrics::default();
                        fetch(t, Path::new("/nonexistent"), |l| last = l);
                        let kind = |l: &Lyrics| if l.lines.is_empty() && !l.loans.is_empty() { "borrowed" } else if l.lines.is_empty() { "none" } else if l.untimed() { "untimed" } else { "timed" };
                        println!("{} {} -> {} | {} - {}", t.id, kind(&first), kind(&last), t.lead, t.title);
                    }
                });
            }
        });
    }

    #[test]
    fn words_of_another_cut_are_moved_to_the_right_place() {
        // The chorus repeats, which must not confuse it; the other cut is 0.9 s late.
        let lines = [line(10.0, 13.0, "Sen hiç böyle"), line(20.0, 23.0, "Baş eğdim yine"), line(30.0, 33.0, "Sen hiç böyle"), line(40.0, 43.0, "Son bir kez")];
        let other: Vec<(f64, String)> = lines.iter().flat_map(|l| l.text.split(' ').enumerate().map(|(i, w)| (l.at + 0.9 + [0.0, 0.3, 1.7][i], key(w))).collect::<Vec<_>>()).collect();
        let d = offset(&lines, &other).unwrap();
        assert!((d - 0.9).abs() < 0.01, "{d}");
        let moved: Vec<_> = other.into_iter().map(|(a, w)| (a - d, w)).collect();
        let l = finish(Lyrics { lines: lines.to_vec(), ..Default::default() }, &moved);
        let t: Vec<f64> = l.lines[2].words.iter().map(|w| (w.0 * 100.0).round() / 100.0).collect();
        assert_eq!(t, [30.0, 30.3, 31.7]);
        assert!(offset(&lines, &heard(&[(1.0, "başka"), (2.0, "bir"), (3.0, "şarkı")])).is_none());
    }

    #[test]
    fn unknown_words_are_filled_in_between() {
        let l = finish(Lyrics { lines: vec![line(5.0, 9.0, "seni çok, ama çok seviyorum")], ..Default::default() }, &heard(&[(5.0, "seni"), (7.0, "seviyorum")]));
        let t: Vec<f64> = l.lines[0].words.iter().map(|w| w.0).collect();
        assert_eq!((t[0], t[4]), (5.0, 7.0));
        assert!(t.windows(2).all(|w| w[0] < w[1]));
        // Nothing known at all: still in order and inside the line.
        let l = finish(Lyrics { lines: vec![line(5.0, 9.0, "bir iki üç"), line(9.0, 9.1, "dört")], ..Default::default() }, &[]);
        assert!(l.lines[0].words.windows(2).all(|w| w[0].0 < w[1].0) && l.lines[0].words[2].0 < 9.0);
        assert_eq!(l.lines[1].words, [(9.0, "dört".to_string())]);
    }

    #[test]
    fn words_heaped_on_one_moment_are_spread() {
        let l = finish(Lyrics { lines: vec![line(5.0, 9.0, "sen benim her şeyim oldun")], ..Default::default() }, &heard(&[(5.0, "sen"), (5.0, "benim"), (5.0, "her"), (7.0, "şeyim"), (7.0, "oldun")]));
        let t: Vec<f64> = l.lines[0].words.iter().map(|w| w.0).collect();
        assert!(t.windows(2).all(|w| w[1] - w[0] > 0.2) && t[0] == 5.0 && t[3] == 7.0 && t[4] < 9.0, "{t:?}");
    }

    #[test]
    fn what_the_ear_moved_is_kept() {
        let dir = std::env::temp_dir().join(format!("ezgi-kept-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let t = Track { id: "abcdefghijk".into(), title: "x".into(), secs: 200, ..Default::default() };
        // As an older version wrote it, before lrc.red was asked.
        let l = Lyrics { lines: vec![Line { at: 50.0, end: Some(52.0), text: "bir iki".into(), words: vec![(50.0, "bir".into()), (51.0, "iki".into())] }], done: true, checked: true, ..Default::default() };
        save(&dir.join("abcdefghijk.json"), &l).unwrap();
        let mut shown = vec![];
        fetch(&t, &dir, |l| shown.push(l));
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(shown.len() == 1 && shown[0].lines == l.lines);
    }

    #[test]
    fn untimed_words_get_the_times_that_were_found() {
        let l = Lyrics { lines: untimed("\n[Nakarat]\nbir iki\n\n\nüç\r\n"), ..Default::default() };
        assert!(l.untimed());
        assert_eq!(l.stanzas(), [Some("bir iki"), None, Some("üç")]);
        let t = l.timed(&[(3.0, 5.0), (8.0, 9.0)]);
        assert!(t.guess && !t.untimed() && t.lines.len() == 2);
        assert_eq!((t.lines[1].at, t.lines[0].words.len()), (8.0, 2));
    }

    #[test]
    fn lrc() {
        let got = parse_lrc("[ar:X]\n[00:12.50] bir\n[00:14.00]\n[01:00.00][00:05.00] iki");
        assert_eq!(got.iter().map(|l| (l.at, l.text.as_str(), l.end)).collect::<Vec<_>>(), [(5.0, "iki", None), (12.5, "bir", Some(14.0)), (60.0, "iki", None)]);
    }

    #[test]
    fn word_timed_lyrics() {
        let y = "version: '1.0'\nmetadata:\n  title: x\n  language: en\nlines:\n- text: I've been\n  start_ms: 27100\n  end_ms: 28198\n  words:\n  - text: 'I''ve '\n    start_ms: 27139\n  - text: be\n    start_ms: 27528\n  - text: \"en \"\n    start_ms: 27600\n- text: call\n  start_ms: 30000\n  words:\n  - text: call\n    start_ms: 30100\nplain: |\n  I've been\n";
        let l = parse_words(y);
        assert_eq!((l.lang.as_str(), l.lines.len(), l.lines[0].end), ("en", 2, Some(28.198)));
        assert_eq!(l.lines[0].words, [(27.139, "I've".to_string()), (27.528, "been".to_string())]);
    }

    #[test]
    fn a_file_of_lrc_red_reads_like_one_of_lrclib() {
        let hit = json!({ "title": "x", "artist": "y", "duration": 200.5 });
        let head = "version: '1.0'\n\nmetadata:\n  title: \"x\"\n  language: \"tr\"\n\nlines:\n";
        let h = red_song(&hit, &format!("{head}  - text: \"Gönül \\\"dağı\\\"\"\n    start_ms: 45208\n    end_ms: 47000\n    words:\n      - text: \"Gö\"\n        start_ms: 45208\n        end_ms: 45300\n      - text: \"nül \"\n        start_ms: 45300\n      - text: \"dağı\"\n        start_ms: 46000\nplain: |\n  Gönül dağı\n"));
        let (_, l) = word_timed(std::slice::from_ref(&h)).next().unwrap();
        assert_eq!((l.lang.as_str(), &l.lines[0].words[..]), ("tr", &[(45.208, "Gönül".to_string()), (46.0, "dağı".to_string())][..]));
        // Only lines are timed.
        let h = red_song(&hit, &format!("{head}  - text: \"bir\"\n    start_ms: 61500\n    end_ms: 63000\n  - text: \"iki\"\n    start_ms: 70000\n    end_ms: 71000\n"));
        assert!(word_timed(std::slice::from_ref(&h)).next().is_none());
        let l = parse_lrc(h["syncedLyrics"].as_str().unwrap());
        assert_eq!(l.iter().map(|l| (l.at, l.end, l.text.as_str())).collect::<Vec<_>>(), [(61.5, Some(63.0), "bir"), (70.0, None, "iki")]);
        // Not timed at all.
        let h = red_song(&hit, "version: '1.0'\n\nplain: |\n  bir\n\n  iki\n");
        assert!(h["syncedLyrics"].is_null() && h["hasWordSync"] == false && h["plainLyrics"] == "bir\n\niki\n");
    }

    #[test]
    fn scripts_without_spaces_are_cut_into_pieces() {
        let l = finish(Lyrics { lines: vec![line(1.0, 5.0, "沈むように溶けてゆくように")], ..Default::default() }, &[]);
        assert_eq!(l.lines[0].words.len(), 4);
    }
}
