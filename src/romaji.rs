//! Japanese lyrics in Latin letters, for those who want to sing along.
//!
//! How a kanji is read depends on the words around it, so this needs a dictionary: the readings of
//! IPADIC and what it costs to put one word after another, packed into 2 MB. It is opened for songs
//! that are Japanese and closed again when their lines are read; no other song ever touches it.
use crate::lyrics::{Lyrics, no_spaces};
use std::collections::HashSet;
use std::ops::Range;

static PACKED: &[u8] = include_bytes!("../sozluk/ja.bin");

/// The unit of costs, as in sozluk/yap.py.
const UNIT: i32 = 32;
/// Classes and costs of words that are not in the dictionary.
const NOUN: u16 = 1285;
const FOREIGN: i32 = 9461 / UNIT;
const UNKNOWN: i32 = 13069 / UNIT;

/// How a word is joined to the one before it, as in sozluk/yap.py.
const GLUED: u8 = 1;
const FIRST: u8 = 2;
const PARTICLE: u8 = 3;
const HELPER: u8 = 4;
const COPULA: u8 = 5;

fn kana(c: char) -> bool {
    matches!(c, 'ぁ'..='ゖ' | 'ァ'..='ヺ')
}

/// Kana, kanji and the signs that only stand between them.
fn japanese(c: char) -> bool {
    kana(c) || matches!(c, 'ー' | '々' | '〆' | '\u{3400}'..='\u{9FFF}')
}

/// Chinese is written with the same signs, but without kana.
pub fn is_japanese(l: &Lyrics) -> bool {
    let lines = if l.lines.is_empty() { l.loans.first().map_or(&[][..], |l| &l.lines) } else { &l.lines };
    let (mut all, mut own) = (0, 0);
    for c in lines.iter().flat_map(|l| l.text.chars()).filter(|c| japanese(*c)) {
        all += 1;
        own += kana(c) as usize;
    }
    own > 3 && own * 8 > all
}

/// The same lyrics, every Japanese word as it is sung and at the time it is sung.
pub fn latin(l: &Lyrics) -> Option<Lyrics> {
    if !is_japanese(l) {
        return None;
    }
    let book = Book::open()?;
    let mut out = l.clone();
    let mut read = HashSet::new();
    for line in out.lines.iter_mut().chain(out.loans.iter_mut().flat_map(|l| &mut l.lines)) {
        let words = book.read(&line.text);
        let times = times(&line.words, line.end, &words);
        line.text = words.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" ");
        line.words = times.into_iter().zip(&words).map(|(at, w)| (at, w.text.clone())).collect();
        read.extend(words.into_iter().filter(|w| w.read).map(|w| w.text));
    }
    out.read = read;
    Some(out)
}

/// When each of the new words begins. The old ones are a few signs each and cut anywhere.
fn times(old: &[(f64, String)], end: Option<f64>, words: &[Word]) -> Vec<f64> {
    // How long every sign is sung, in the order of the signs.
    let long: Vec<f64> = words.iter().flat_map(|w| std::iter::repeat_n(w.beats / w.signs.max(1) as f64, w.signs)).collect();
    let mut at: Vec<f64> = vec![];
    for (i, (from, text)) in old.iter().enumerate() {
        let signs = text.chars().filter(|c| !c.is_whitespace()).count();
        let long = &long[at.len().min(long.len())..(at.len() + signs).min(long.len())];
        let sum: f64 = long.iter().sum();
        let until = old.get(i + 1).map_or(end.unwrap_or(f64::MAX), |n| n.0).min(from + 0.4 * sum).max(*from);
        let mut t = *from;
        for l in long {
            at.push(t);
            t += (until - from) * l / sum.max(0.1);
        }
    }
    let mut sign = 0;
    let starts = words.iter().map(|w| {
        let t = at.get(sign).or(at.last()).copied();
        sign += w.signs;
        t
    });
    starts.flatten().collect()
}

#[derive(Debug, Clone, PartialEq)]
struct Word {
    text: String,
    /// Signs of the line it stands for, without spaces.
    signs: usize,
    /// Roughly how long it takes to sing.
    beats: f64,
    /// It was Japanese.
    read: bool,
}

/// A word of the dictionary in a line, or what is left between those.
struct Token {
    signs: Range<usize>,
    kana: Option<String>,
    kind: u8,
}

struct Book {
    /// All words one after another, in order, and where each begins.
    text: Vec<u8>,
    at: Vec<u32>,
    /// The first reading of each word.
    first: Vec<u32>,
    cost: Vec<i16>,
    class: Vec<u16>,
    read: Vec<u8>,
    read_at: Vec<u32>,
    kind: Vec<u8>,
    /// What it costs that a word of one class follows one of another.
    follow: Vec<i16>,
    classes: usize,
}

impl Book {
    fn open() -> Option<Book> {
        let (size, packed) = PACKED.split_first_chunk::<4>()?;
        let raw = miniz_oxide::inflate::decompress_to_vec_with_limit(packed, u32::from_le_bytes(*size) as usize).ok()?;
        let mut rest = &raw[..];
        let mut take = |n: usize| rest.split_off(..n);
        let mut head = [0; 5];
        for h in &mut head {
            *h = u32::from_le_bytes(take(4)?.try_into().ok()?) as usize;
        }
        let [words, readings, tails, reads, classes] = head;
        let (shared, added, many, mut tail) = (take(words)?, take(words)?, take(words)?, take(tails)?);
        let pairs = |b: &[u8]| -> Vec<i16> {
            let (low, high) = b.split_at(b.len() / 2);
            low.iter().zip(high).map(|(l, h)| i16::from_le_bytes([*l, *h])).collect()
        };
        let cost = pairs(take(readings * 2)?);
        let class = pairs(take(readings * 2)?).into_iter().map(|c| c as u16).collect();
        let read = take(reads)?.to_vec();
        let kind = take(classes)?.to_vec();
        let mut follow = pairs(take(classes * classes * 2)?);
        for i in classes..follow.len() {
            follow[i] += follow[i - classes];
        }
        let (mut text, mut at, mut first) = (Vec::with_capacity(words * 12), Vec::with_capacity(words + 1), Vec::with_capacity(words + 1));
        let (mut last, mut n) = (0, 0);
        for i in 0..words {
            let here = text.len();
            at.push(here as u32);
            first.push(n);
            n += many[i] as u32;
            text.extend_from_within(last..last + shared[i] as usize);
            text.extend_from_slice(tail.split_off(..added[i] as usize)?);
            last = here;
        }
        at.push(text.len() as u32);
        first.push(n);
        let read_at = std::iter::once(0).chain(read.iter().enumerate().filter(|b| *b.1 == 0).map(|b| b.0 as u32 + 1)).collect();
        Some(Book { text, at, first, cost, class, read, read_at, kind, follow, classes })
    }

    fn word(&self, i: usize) -> &[u8] {
        &self.text[self.at[i] as usize..self.at[i + 1] as usize]
    }

    /// Every word that `text` begins with: how many bytes it has, and its readings.
    fn begins(&self, text: &str, mut found: impl FnMut(usize, Range<u32>)) {
        let (mut from, mut to) = (0, self.at.len() - 1);
        for (i, c) in text.char_indices() {
            let key = &text.as_bytes()[..i + c.len_utf8()];
            let part = |from: usize, to: usize, before: &dyn Fn(&[u8]) -> bool| {
                let (mut a, mut b) = (from, to);
                while a < b {
                    let m = (a + b) / 2;
                    if before(self.word(m)) { a = m + 1 } else { b = m }
                }
                a
            };
            from = part(from, to, &|w| w < key);
            to = part(from, to, &|w| w.starts_with(key));
            if from == to {
                break;
            }
            if self.word(from) == key {
                found(key.len(), self.first[from]..self.first[from + 1]);
            }
        }
    }

    /// The cheapest way through a stretch of Japanese.
    fn walk(&self, text: &str, first_sign: usize) -> Vec<Token> {
        struct Step {
            cost: i32,
            class: u16,
            from: usize,
            last: usize,
            reading: Option<u32>,
        }
        let mut steps: Vec<Vec<Step>> = (0..=text.len()).map(|_| vec![]).collect();
        steps[0].push(Step { cost: 0, class: 0, from: 0, last: 0, reading: None });
        for (at, c) in text.char_indices() {
            if steps[at].is_empty() {
                continue;
            }
            let mut next: Vec<(usize, u16, i32, Option<u32>)> = vec![];
            self.begins(&text[at..], |n, readings| next.extend(readings.map(|r| (n, self.class[r as usize], self.cost[r as usize] as i32, Some(r)))));
            let foreign = |c: char| matches!(c, 'ァ'..='ヺ' | 'ー');
            if foreign(c) || next.is_empty() {
                let same = |d: &char| if foreign(c) { foreign(*d) } else { false };
                let n = c.len_utf8() + text[at..].chars().skip(1).take_while(same).map(char::len_utf8).sum::<usize>();
                next.push((n, NOUN, if foreign(c) { FOREIGN } else { UNKNOWN }, None));
            }
            for (n, class, cost, reading) in next {
                let follow = |s: &Step| s.cost + self.follow[s.class as usize * self.classes + class as usize] as i32;
                let Some((last, best)) = steps[at].iter().map(follow).enumerate().min_by_key(|s| s.1) else { continue };
                steps[at + n].push(Step { cost: best + cost, class, from: at, last, reading });
            }
        }
        let end = |s: &Step| s.cost + self.follow[s.class as usize * self.classes] as i32;
        let mut at = text.len();
        let mut pick = steps[at].iter().enumerate().min_by_key(|s| end(s.1)).map_or(0, |s| s.0);
        let mut out = vec![];
        while let Some(s) = steps[at].get(pick).filter(|_| at > 0) {
            let signs = |to: usize| first_sign + text[..to].chars().count();
            let plain = &text[s.from..at];
            let kana = match s.reading.map(|r| &self.read[self.read_at[r as usize] as usize..self.read_at[r as usize + 1] as usize - 1]) {
                Some(read) if !read.is_empty() => Some(read.iter().filter_map(|b| char::from_u32(0x30A0 + *b as u32)).collect()),
                _ if plain.chars().all(|c| kana(c) || c == 'ー') => Some(plain.chars().map(katakana).collect()),
                _ => None,
            };
            out.push(Token { signs: signs(s.from)..signs(at), kana, kind: if s.reading.is_some() { self.kind[s.class as usize] } else { 0 } });
            (at, pick) = (s.from, s.last);
        }
        out.reverse();
        out
    }

    /// The words of a line in Latin letters, divided the way people write them.
    fn read(&self, line: &str) -> Vec<Word> {
        let mut out: Vec<Word> = vec![];
        for part in line.split_whitespace() {
            let mut signs: Vec<char> = plain(part);
            // "2人" is read like 二人; longer numbers stay numbers.
            for i in 0..signs.len() {
                let alone = !i.checked_sub(1).is_some_and(|i| signs[i].is_ascii_alphanumeric());
                if let Some(n) = signs[i].to_digit(10).filter(|n| *n > 0 && alone && signs.get(i + 1).is_some_and(|c| matches!(c, '\u{3400}'..='\u{9FFF}' | 'つ'))) {
                    signs[i] = ['一', '二', '三', '四', '五', '六', '七', '八', '九'][n as usize - 1];
                }
            }
            let mut open = String::new(); // brackets belong to the word after them
            let mut i = 0;
            let mut fresh = true;
            while i < signs.len() {
                let run = |f: &dyn Fn(char) -> bool| i + signs[i..].iter().take_while(|c| f(**c)).count();
                if japanese(signs[i]) {
                    let to = run(&japanese);
                    let text: String = signs[i..to].iter().collect();
                    for (n, mut w) in join(&self.walk(&text, 0), &signs[i..to]).into_iter().enumerate() {
                        if n == 0 {
                            w.signs += open.chars().count();
                            w.text.insert_str(0, &std::mem::take(&mut open));
                        }
                        out.push(w);
                    }
                    (i, fresh) = (to, false);
                } else if signs[i].is_alphanumeric() {
                    let to = run(&|c| !japanese(c) && !"(\"[".contains(c));
                    let text: String = signs[i..to].iter().collect();
                    out.push(Word { signs: to - i + open.chars().count(), beats: (to - i) as f64 / 2.5, text: std::mem::take(&mut open) + &text, read: false });
                    (i, fresh) = (to, false);
                } else {
                    let c = signs[i];
                    match out.last_mut().filter(|_| !fresh && open.is_empty() && !matches!(c, '(' | '[' | '“')) {
                        Some(w) => {
                            w.text.push(c);
                            w.signs += 1;
                        }
                        None => open.push(c),
                    }
                    i += 1;
                }
            }
            if !open.is_empty() {
                out.push(Word { signs: open.chars().count(), beats: 0.5, text: open, read: false });
            }
        }
        out
    }
}

/// One sign for every sign of the line, so that they can still be counted.
fn plain(part: &str) -> Vec<char> {
    let c = part.chars().map(|c| match c {
        '「' | '『' | '〝' => '“',
        '」' | '』' | '〟' => '”',
        '、' => ',',
        '。' => '.',
        '・' | '〜' | '～' => '-',
        '【' | '〈' | '《' => '[',
        '】' | '〉' | '》' => ']',
        '！'..='～' => char::from_u32(c as u32 - 0xFEE0).unwrap_or(c),
        c => c,
    });
    c.collect()
}

fn katakana(c: char) -> char {
    if matches!(c, 'ぁ'..='ゖ') { char::from_u32(c as u32 + 96).unwrap_or(c) } else { c }
}

/// Puts endings to their words: 溶け|て is "tokete", but よう|に stays "you ni".
fn join(tokens: &[Token], signs: &[char]) -> Vec<Word> {
    let mut groups: Vec<(Range<usize>, Option<String>)> = vec![];
    for (i, t) in tokens.iter().enumerate() {
        let before = i.checked_sub(1).map(|i| &tokens[i]);
        let text: String = signs[t.signs.clone()].iter().collect();
        // 続いて|いる is two words, 降り|続ける one.
        let te = before.is_some_and(|b| b.kind == GLUED && b.kana.as_ref().is_some_and(|k| k.ends_with(['テ', 'デ', 'バ'])));
        let hangs = before.is_some_and(|b| b.kana.as_ref().is_some_and(|k| k.ends_with('ッ')));
        // 誰か, somebody.
        let some = text == "か" && before.is_some_and(|b| ["どこ", "何処", "誰", "だれ", "何", "なに", "いつ"].contains(&&*signs[b.signs.clone()].iter().collect::<String>()));
        let glued = match t.kind {
            _ if hangs || some => true,
            GLUED => before.is_some_and(|b| b.kind != PARTICLE),
            COPULA if before.is_some_and(|b| signs[b.signs.clone()] == ['ん']) => true, // なんだ
            HELPER => !te && before.is_some_and(|b| b.kind != PARTICLE && b.kind != COPULA) || text.starts_with(['ん', 'て', 'と', 'ち', 'じ']) && text != "とく",
            _ => text.starts_with(['ん', 'っ', 'ー', 'ゃ', 'ゅ', 'ょ', 'ぁ', 'ぃ', 'ぅ', 'ぇ', 'ぉ']) && t.kind != PARTICLE || text.starts_with("ない") && before.is_some_and(|b| b.kana.as_ref().is_some_and(|k| k.ends_with('ン'))),
        };
        let glued = glued || before.is_some_and(|b| b.kind == FIRST);
        // にとって is one word of the dictionary but two on paper.
        if let Some(k) = t.kana.as_ref().filter(|k| t.kind == PARTICLE && k.chars().count() > 2 && k.starts_with(['ニ', 'ト']) || text == "何の") {
            let (a, b) = k.split_at(if text == "何の" { "ナン" } else { "ニ" }.len());
            let cut = t.signs.start + 1;
            groups.extend([(t.signs.start..cut, Some(a.into())), (cut..t.signs.end, Some(b.into()))]);
            continue;
        }
        match groups.last_mut().filter(|g| glued && g.1.is_some() && t.kana.is_some()) {
            Some(g) => {
                g.0.end = t.signs.end;
                g.1.as_mut().unwrap().push_str(t.kana.as_ref().unwrap());
            }
            None => groups.push((t.signs.clone(), t.kana.clone())),
        }
    }
    let word = |(at, kana): (Range<usize>, Option<String>)| match kana {
        Some(k) => Word { text: letters(&k), signs: at.len(), beats: k.chars().filter(|c| !"ャュョァィゥェォ".contains(*c)).count().max(1) as f64, read: true },
        // A sign that no dictionary knows is better than nothing.
        None => Word { text: signs[at.clone()].iter().collect(), signs: at.len(), beats: 2.0 * at.len() as f64, read: !signs[at].iter().any(|c| no_spaces(*c)) },
    };
    groups.into_iter().map(word).filter(|w| !w.text.is_empty() || w.signs > 0).collect()
}

/// Katakana in Hepburn's spelling.
fn letters(kana: &str) -> String {
    let c: Vec<char> = kana.chars().collect();
    let mut out = String::new();
    let mut double = false;
    let mut i = 0;
    while i < c.len() {
        let pair = c.get(i + 1).and_then(|n| two(c[i], *n));
        let s = match c[i] {
            'ッ' => {
                double = true;
                i += 1;
                continue;
            }
            'ー' => out.chars().last().filter(|l| "aeiou".contains(*l)).map(String::from).unwrap_or_default(),
            _ => pair.clone().unwrap_or_else(|| one(c[i]).into()),
        };
        if std::mem::take(&mut double)
            && let Some(f) = s.chars().next().filter(|f| !"aeioun".contains(*f))
        {
            out.push(if s.starts_with("ch") { 't' } else { f });
        }
        // "hon'ya" is not "honya".
        if i > 0 && c[i - 1] == 'ン' && s.starts_with(['a', 'e', 'i', 'o', 'u', 'y']) {
            out.push('\'');
        }
        out += &s;
        i += 1 + pair.is_some() as usize;
    }
    out
}

/// A sign and the small one after it.
fn two(a: char, b: char) -> Option<String> {
    let (i, vowel) = match b {
        'ャ' => (true, 'a'),
        'ュ' => (true, 'u'),
        'ョ' => (true, 'o'),
        'ァ' => (false, 'a'),
        'ィ' => (false, 'i'),
        'ゥ' => (false, 'u'),
        'ェ' => (false, 'e'),
        'ォ' => (false, 'o'),
        _ => return None,
    };
    let head = match a {
        'シ' => "sh",
        'チ' => "ch",
        'ジ' | 'ヂ' => "j",
        'フ' => if i { "fy" } else { "f" },
        'ヴ' => if i { "vy" } else { "v" },
        'ツ' if !i => "ts",
        'テ' | 'ト' if !i => "t",
        'デ' | 'ド' if !i => "d",
        'デ' if b == 'ュ' => "dy",
        'テ' if b == 'ュ' => "ty",
        'ウ' if !i => "w",
        'ク' if !i => "kw",
        'グ' if !i => "gw",
        'イ' if b == 'ェ' => "y",
        'キ' | 'ギ' | 'ニ' | 'ヒ' | 'ビ' | 'ピ' | 'ミ' | 'リ' if i || b == 'ェ' => return Some(format!("{}y{vowel}", one(a).trim_end_matches('i'))),
        _ => return None,
    };
    // なぁ is a long "naa": a vowel only takes the place of another one in these.
    Some(format!("{head}{vowel}"))
}

fn one(c: char) -> &'static str {
    const ROWS: &str = "ァa アa ィi イi ゥu ウu ェe エe ォo オo カka ガga キki ギgi クku グgu ケke ゲge コko ゴgo サsa ザza シshi ジji スsu ズzu セse ゼze ソso ゾzo タta ダda チchi ヂji ツtsu ヅzu テte デde トto ドdo ナna ニni ヌnu ネne ノno ハha バba パpa ヒhi ビbi ピpi フfu ブbu プpu ヘhe ベbe ペpe ホho ボbo ポpo マma ミmi ムmu メme モmo ャya ヤya ュyu ユyu ョyo ヨyo ラra リri ルru レre ロro ヮwa ワwa ヰi ヱe ヲwo ンn ヴvu ヵka ヶke";
    ROWS.split(' ').find_map(|r| r.strip_prefix(c)).unwrap_or("")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lyrics::Line;

    fn read(line: &str) -> String {
        Book::open().unwrap().read(line).into_iter().map(|w| w.text).collect::<Vec<_>>().join(" ")
    }

    /// Against what people wrote: PAIRS=file cargo test --release readings -- --ignored --nocapture
    #[test]
    #[ignore]
    fn readings() {
        let songs: serde_json::Value = serde_json::from_slice(&std::fs::read(std::env::var("PAIRS").unwrap()).unwrap()).unwrap();
        let began = std::time::Instant::now();
        let book = Book::open().unwrap();
        println!("opened in {:?}", began.elapsed());
        // o/wo, e/he and the spaces are matters of taste.
        let bare = |s: &str| {
            let s: String = s.to_lowercase().replace("wo", "o").replace('ō', "ou").replace('ū', "uu").chars().filter(|c| c.is_ascii_alphanumeric()).collect();
            s.replace("dzu", "zu").replace("du", "zu").replace("mb", "nb").replace("mp", "np")
        };
        // People part lines elsewhere, or add what the choir sings.
        let same = |a: &str, b: &str| a.len().min(b.len()) * 3 > a.len().max(b.len()) && (a.starts_with(b) || b.starts_with(a));
        let (mut all, mut good, mut took) = (0, 0, std::time::Duration::ZERO);
        let mut letters = (0.0, 0.0);
        for s in songs.as_array().unwrap() {
            let (mut n, mut ok) = (0, 0);
            for p in s["pairs"].as_array().unwrap() {
                let (ja, people) = (p[0].as_str().unwrap(), p[1].as_str().unwrap());
                let began = std::time::Instant::now();
                let ours = book.read(ja).into_iter().map(|w| w.text).collect::<Vec<_>>().join(" ");
                took += began.elapsed();
                n += 1;
                let (a, b): (Vec<char>, Vec<char>) = (bare(&ours).chars().collect(), bare(people).chars().collect());
                let long = a.len().max(b.len()) as f64;
                letters = (letters.0 + long, letters.1 + long * crate::lyrics::alike(&a, &b));
                if same(&bare(&ours), &bare(people)) { ok += 1 } else { println!("  {ja}\n    {ours}\n    {people}") }
            }
            println!("{ok}/{n} {}", s["song"]);
            (all, good) = (all + n, good + ok);
        }
        println!("{good}/{all} lines the same, {:.1}% of the letters, read in {took:?}", letters.1 / letters.0 * 100.0);
    }

    #[test]
    fn a_line_is_read_as_it_is_sung() {
        for (ja, latin) in [
            ("沈むように溶けてゆくように", "shizumu you ni tokete yuku you ni"),
            ("二人だけの空が広がる夜に", "futari dake no sora ga hirogaru yoru ni"),
            ("夢ならばどれほどよかったでしょう", "yume naraba dorehodo yokatta deshou"),
            ("「さよなら」だけだった", "“sayonara” dake datta"),
            ("2人で選んだのは君にとって", "futari de eranda no wa kimi ni totte"),
            ("もう一回、何のために", "mou ikkai, nan no tame ni"),
            ("貴女の涙なんだ", "anata no namida nanda"),
            ("キミと Baby　Loveを！", "kimi to Baby Love wo!"),
        ] {
            assert_eq!(read(ja), latin);
        }
    }

    #[test]
    fn kana_are_spelled_out() {
        for (kana, latin) in [("キット", "kitto"), ("マッチャ", "matcha"), ("シンヨウ", "shin'you"), ("ラーメン", "raamen"), ("ジョウキョウ", "joukyou"), ("パーティー", "paatii"), ("ナァ", "naa"), ("アッ", "a"), ("ヴェール", "veeru")] {
            assert_eq!(letters(kana), latin);
        }
    }

    #[test]
    fn words_keep_their_times() {
        let line = Line { at: 1.0, end: Some(9.0), text: "沈むように溶けてゆくように".into(), words: vec![(1.0, "沈むよう".into()), (3.0, "に溶けて".into()), (5.0, "ゆくよう".into()), (7.0, "に".into())] };
        let l = latin(&Lyrics { lines: vec![line], ..Default::default() }).unwrap();
        let at = |w: &str| l.lines[0].words.iter().find(|x| x.1 == w).unwrap().0;
        assert_eq!((at("shizumu"), at("ni"), at("yuku")), (1.0, 3.0, 5.0));
        assert!(at("you") > 1.5 && at("you") < 3.0 && at("tokete") > 3.0 && at("tokete") < 4.0);
        assert!(l.lines[0].words.is_sorted_by(|a, b| a.0 <= b.0) && l.read.contains("tokete"));
    }

    #[test]
    fn other_languages_are_left_alone() {
        for text in ["我願意為你 我願意為你", "Never gonna give you up", "사랑해 너를", "Gözlerinin rengi", "甜甜の我願意為你我願意為你我願意為你"] {
            assert!(latin(&Lyrics { lines: vec![Line { text: text.into(), ..Default::default() }], ..Default::default() }).is_none(), "{text}");
        }
    }

    #[test]
    fn odd_input_is_no_problem() {
        let book = Book::open().unwrap();
        for s in ["", "「", "っ", "ー", "ーーー", "々", "(あ", "100%の愛", "龘龘", "…", "ン", "あ゛あ゛", "ｶﾞﾝﾊﾞﾚ", "🎵きみ🎵", "()", "♪"] {
            let words = book.read(s);
            assert_eq!(words.iter().map(|w| w.signs).sum::<usize>(), s.chars().filter(|c| !c.is_whitespace()).count(), "{s} {words:?}");
        }
    }
}
