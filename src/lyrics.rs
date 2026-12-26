//! Which words, and exactly when.
//!
//! YouTube Music's own timed lines belong to the very recording that is playing, so they are
//! the clock. lrclib knows single words but often for another cut of the song, up to a second
//! off; its words are lined up with YouTube's lines. What neither knows is spread by syllable.
use crate::ear::Ear;
use crate::net::{self, all, call_as, clean_title};
use crate::state::Track;
use anyhow::Result;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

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
    /// Nobody wrote the words down for this singer: those of others who sing a song of this
    /// name. To be shown only once the sound has proved them right.
    #[serde(skip)]
    pub loans: Vec<Lyrics>,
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
        self.untimed() && !self.guess || !self.loans.is_empty()
    }

    /// Times found by listening; the words of other singers only if they are really sung here.
    pub fn by_ear(self, ear: &Ear) -> Lyrics {
        let own = Some(&self).filter(|l| !l.lines.is_empty());
        let fit = own.into_iter().chain(&self.loans).find_map(|l| Some(l.timed(&ear.align(&l.stanzas())?)));
        fit.unwrap_or(Lyrics { guess: true, loans: vec![], ..self })
    }

    /// The lines heard until now, of the words that `fits` names; it is set once some do.
    pub fn so_far(&self, ear: &Ear, fits: &mut Option<usize>) -> Option<Lyrics> {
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
        finish(Lyrics { lines, lang: self.lang.clone(), done: self.done, guess: true, ..Default::default() }, &[])
    }
}

fn cached(t: &Track, dir: &Path) -> Option<PathBuf> {
    net::is_video_id(&t.id).then(|| dir.join(format!("{}.json", t.id)))
}

/// Calls `show` with the first usable lyrics and again if better ones arrive.
pub fn fetch(t: &Track, dir: &Path, mut show: impl FnMut(Lyrics)) {
    let file = cached(t, dir);
    let known: Option<Lyrics> = file.as_ref().and_then(|f| serde_json::from_slice(&std::fs::read(f).ok()?).ok());
    if let Some(l) = known {
        return show(l);
    }
    let mut best = find(t, &mut show);
    // A video, or a rare release: the words are often filed under another recording.
    if best.lines.is_empty() || best.untimed() {
        // All places are asked at once: somebody is waiting.
        let none = best.lines.is_empty();
        let (others, lent, mut heard) = std::thread::scope(|s| {
            let lent = s.spawn(|| if none { loans(t) } else { vec![] });
            let heard = s.spawn(|| {
                let videos = if none { [vec![t.clone()], same_video(t)].concat() } else { vec![] };
                at_once(videos, written_down).into_iter().filter_map(|(v, l)| Some((v, l?))).collect::<Vec<_>>()
            });
            let others = same_song(t).map(|o| at_once(o.into_iter().take(3).collect(), |o| find(o, &mut |_| ())));
            (others, lent.join().unwrap_or_default(), heard.join().unwrap_or_default())
        });
        if others.is_err() {
            best.done &= !none;
        }
        for (o, mut l) in others.unwrap_or_default() {
            // Its times are of use only if it is the same cut.
            if o.secs.abs_diff(t.secs) > 1 {
                l = l.without_times();
            }
            if !l.lines.is_empty() && (best.lines.is_empty() || best.untimed() && !l.untimed()) {
                best = Lyrics { done: best.done, ..l };
            }
        }
        if best.lines.is_empty() {
            best.loans = lent;
            // It now and then takes a song for one in another language and writes nonsense: the
            // language with the most words is the right one.
            let count = |lang: &str| heard.iter().filter(|h| h.1.lang == lang).map(|h| h.1.lines.iter().map(|l| l.words.len()).sum::<usize>()).sum::<usize>();
            let lang = heard.iter().map(|h| h.1.lang.clone()).max_by_key(|l| count(l)).unwrap_or_default();
            heard.retain(|h| h.1.lang == lang);
            // The same recording has the right times already.
            if let Some((_, l)) = heard.iter().find(|h| h.0.id == t.id || h.0.secs.abs_diff(t.secs) <= 1) {
                best = Lyrics { done: best.done, loans: best.loans, ..l.clone() };
            }
            // Full stops mean that it understood the sentences, and give better lines.
            heard.sort_by_key(|h| std::cmp::Reverse(h.1.lines.iter().filter(|l| l.text.contains(['.', ',', '?'])).count()));
            best.loans.extend(heard.into_iter().map(|h| h.1.without_times()));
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
    let ours = if net::is_video_id(&t.id) { youtube(&t.id) } else { Ok(vec![]) };
    let plain = |lines: &[Line]| Lyrics { lines: lines.to_vec(), ..Default::default() };
    let timed = ours.as_ref().is_ok_and(|l| l.first().is_some_and(|l| l.at >= 0.0));
    if let Ok(lines) = &ours
        && timed
    {
        show(finish(plain(lines), &[]));
    }
    // lrclib drops connections now and then.
    let hits = (0..3).find_map(|_| lrclib(t).ok());
    let other = hits.as_ref().map(|h| if timed { Lyrics::default() } else { pick(h, t.secs as f64) }).unwrap_or_default();
    let mut best = match (&ours, &hits) {
        (Ok(lines), Some(hits)) if timed => fuse(lines, hits),
        (Ok(lines), _) if timed => finish(plain(lines), &[]),
        // Words of this very recording beat untimed words of who knows which.
        (Ok(lines), _) if !lines.is_empty() && (other.lines.is_empty() || other.untimed()) => plain(lines),
        _ => other,
    };
    best.done = ours.is_ok() && hits.is_some();
    best
}

/// Other recordings of the song on YouTube Music, the likeliest first.
fn same_song(t: &Track) -> Result<Vec<Track>> {
    let title = clean_title(&t.title);
    let mut found = net::search(&format!("{title} {}", t.lead))?;
    if title.contains(['-', '–', '|']) {
        // The title of a video names the artist; its channel would only confuse the search.
        found.extend(net::search(&title)?);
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
    // Untimed ones are kept once they have been timed; none at all may still be written.
    if let Some(f) = cached(t, dir).filter(|_| l.done && !l.untimed() && !l.lines.is_empty()) {
        // shortcut: never cleaned, a song takes ~10 KB; add a limit if that ever matters.
        let _ = save(&f, l);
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
fn loans(t: &Track) -> Vec<Lyrics> {
    let mut out: Vec<Lyrics> = vec![];
    for name in names(t).iter().take(3) {
        let hits = (0..3).find_map(|_| ask(name, "", t.secs as f64).ok()).unwrap_or_default();
        let before = out.len();
        for h in hits.iter().filter(|h| h["trackName"].as_str().is_some_and(|n| words(&clean_title(n)) == words(name))) {
            let lines = match (h["syncedLyrics"].as_str(), h["plainLyrics"].as_str()) {
                (Some(s), _) => parse_lrc(s),
                (_, p) => untimed(p.unwrap_or("")),
            };
            let l = Lyrics { lines, done: true, ..Default::default() }.without_times();
            let all = |l: &Lyrics| l.lines.iter().flat_map(|l| words(&l.text)).collect::<Vec<_>>();
            if !l.lines.is_empty() && out.iter().all(|o| all(o) != all(&l)) {
                out.push(l);
            }
            if out.len() == before + 5 {
                break;
            }
        }
    }
    out
}

/// Videos of the song, by the same singer first; three at most.
fn same_video(t: &Track) -> Vec<Track> {
    let names = names(t);
    let Some(name) = names.last() else { return vec![] };
    let found = net::videos(&format!("{name} {}", t.lead)).unwrap_or_default().into_iter().chain(net::videos(name).unwrap_or_default());
    let mut out: Vec<Track> = vec![];
    for v in found {
        let title = words(&v.title);
        if v.id != t.id && names.iter().any(|n| words(n).iter().all(|w| title.contains(w))) && out.iter().all(|o| o.id != v.id) {
            out.push(v);
        }
    }
    let by = words(&t.lead);
    out.sort_by_key(|v| {
        let all = words(&format!("{} {}", v.title, v.artist));
        (!by.iter().all(|w| all.contains(w)), v.secs.abs_diff(t.secs))
    });
    out.truncate(3);
    out
}

/// The words of a video as YouTube wrote them down by listening.
fn written_down(t: &Track) -> Option<Lyrics> {
    net::is_video_id(&t.id).then_some(())?;
    let (words, lang) = net::captions(&t.id).ok()?;
    // A few words in an instrumental are a mistake.
    (words.len() >= 12.max(t.secs as usize / 4)).then(|| Lyrics { lines: phrases(words), lang, done: true, guess: true, ..Default::default() })
}

/// Lines out of a stream of words: a line ends at a full stop, at a breath or when it is long.
fn phrases(words: Vec<(f64, String)>) -> Vec<Line> {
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
        open = gap < breath && n < 7 && !(n > 1 && w.ends_with(['.', '!', '?'])) && !(n > 2 && w.ends_with(','));
    }
    out
}

fn lrclib(t: &Track) -> Result<Vec<Value>> {
    ask(&clean_title(&t.title), &t.lead, t.secs as f64)
}

/// Songs on lrclib, the closest length first. Any singer if `artist` is empty.
fn ask(title: &str, artist: &str, secs: f64) -> Result<Vec<Value>> {
    let v: Value = net::HTTP
        .get("https://lrclib.net/api/search")
        .config()
        .timeout_global(Some(Duration::from_secs(12)))
        .build()
        .query("track_name", title)
        .query("artist_name", artist)
        .header("User-Agent", "ezgi")
        .call()?
        .body_mut()
        .read_json()?;
    let off = |r: &Value| (r["duration"].as_f64().unwrap_or(0.0) - secs).abs();
    let mut hits = match v {
        Value::Array(a) => a,
        _ => vec![],
    };
    hits.sort_by(|a, b| off(a).total_cmp(&off(b)));
    Ok(hits)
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
    fn heard_words_become_lines() {
        let w = [(1.0, "Zor"), (1.6, "halim,"), (2.2, "anla"), (2.8, "beni."), (3.4, "Son"), (4.0, "olacak"), (9.0, "isem")].map(|(a, w)| (a, w.to_string()));
        let l = phrases(w.to_vec());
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
                        let l = if known { Lyrics { loans: loans(t), ..Default::default() } } else { real.clone() };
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
    fn scripts_without_spaces_are_cut_into_pieces() {
        let l = finish(Lyrics { lines: vec![line(1.0, 5.0, "沈むように溶けてゆくように")], ..Default::default() }, &[]);
        assert_eq!(l.lines[0].words.len(), 4);
    }
}
