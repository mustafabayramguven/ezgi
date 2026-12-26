//! Which words, and exactly when.
//!
//! YouTube Music's own timed lines belong to the very recording that is playing, so they are
//! the clock. lrclib knows single words but often for another cut of the song, up to a second
//! off; its words are lined up with YouTube's lines. What neither knows is spread by syllable.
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
}

impl Lyrics {
    /// There are words but nobody timed them.
    pub fn untimed(&self) -> bool {
        self.lines.first().is_some_and(|l| l.at < 0.0)
    }

    /// Lines for `Ear::align`: None where a new stanza starts.
    pub fn stanzas(&self) -> Vec<Option<&str>> {
        self.lines.iter().map(|l| Some(l.text.trim()).filter(|t| !t.is_empty())).collect()
    }

    /// The same words with the times found for them.
    pub fn timed(&self, times: &[(f64, f64)]) -> Lyrics {
        let words = self.lines.iter().filter(|l| !l.text.trim().is_empty());
        let lines = words.zip(times).map(|(l, t)| Line { at: t.0, end: Some(t.1), text: l.text.clone(), words: vec![] }).collect();
        finish(Lyrics { lines, lang: self.lang.clone(), done: self.done, guess: true }, &[])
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
    let ours = if file.is_some() { youtube(&t.id) } else { Ok(vec![]) };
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
    keep(t, dir, &best);
    show(best);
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

fn lrclib(t: &Track) -> Result<Vec<Value>> {
    let v: Value = net::HTTP
        .get("https://lrclib.net/api/search")
        .config()
        .timeout_global(Some(Duration::from_secs(12)))
        .build()
        .query("track_name", clean_title(&t.title))
        .query("artist_name", &t.lead)
        .header("User-Agent", "ezgi")
        .call()?
        .body_mut()
        .read_json()?;
    let off = |r: &Value| (r["duration"].as_f64().unwrap_or(0.0) - t.secs as f64).abs();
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
