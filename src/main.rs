//! ezgi: YouTube Music in the terminal, with lyrics that move.
mod cookies;
mod ear;
mod feel;
mod icons;
mod lyrics;
mod net;
mod phrase;
mod romaji;
mod screen;
mod sound;
mod stage;
mod state;
mod ui;

use anyhow::{Context, Result, bail};
use image::RgbImage;
use feel::Feel;
use lyrics::Lyrics;
use net::{Card, Page, Shelf};
use ratatui::crossterm::event::{self, DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture, Event, KeyCode, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::crossterm::execute;
use ratatui::crossterm::style::Print;
use ratatui::crossterm::terminal::{BeginSynchronizedUpdate, EndSynchronizedUpdate};
use ratatui::layout::{Position, Rect};
use ratatui::style::Color;
use sound::{Input, Player, Song};
use state::{Play, State, Track};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

/// Gives the terminal its own background back.
const OLD_GROUND: Print<&str> = Print("\x1b]111\x1b\\");

static TURKISH: AtomicBool = AtomicBool::new(false);

/// Text in the language of the computer or the one chosen: Turkish, or English for the rest.
pub fn tr(turkish: &'static str, english: &'static str) -> &'static str {
    if TURKISH.load(Ordering::Relaxed) { turkish } else { english }
}

fn speaks_turkish(chosen: Option<&str>) -> bool {
    let system = || ["LC_ALL", "LC_MESSAGES", "LANG"].iter().filter_map(|v| std::env::var(v).ok()).find(|v| !v.is_empty());
    chosen.map(String::from).or_else(system).is_some_and(|l| l.starts_with("tr"))
}

/// Lyrics as they come on the stage.
pub struct Shown {
    cues: Vec<stage::Cue>,
    latin: Option<Lyrics>,
    romaji: bool,
}

impl Shown {
    /// Takes a moment: not for the main thread.
    fn new(l: &Lyrics, romaji: bool) -> Shown {
        let latin = if romaji { romaji::latin(l) } else { None };
        Shown { cues: stage::cues(latin.as_ref().unwrap_or(l)), latin, romaji }
    }
}

pub enum Msg {
    Term(Event),
    Sound(sound::Event),
    /// The song meant to be played as this number is ready to be decoded.
    Ready(u64, Result<(Song, Input)>),
    Search(String, Result<Vec<Track>>),
    /// What YouTube Music would play after this song.
    Radio(String, Result<Vec<Track>>),
    Home(Result<Vec<Shelf>>, bool),
    /// The page with this id.
    Page(String, Result<Page>),
    Lyrics(String, Lyrics, Shown),
    /// The same lyrics in other letters, if they are still the ones of this number.
    Letters(u64, Shown),
    Cover((String, u32), Result<RgbImage>),
    LoggedIn(Result<()>),
    /// The listener asked for a session: the browser that has one, and whose it is.
    Connected(Result<(String, String)>),
    Account(Box<Result<net::Account>>),
    Liked(String, bool, Result<()>),
    /// This song is in the account's history now; None: that was all for now.
    Told(Option<String>),
}

#[derive(Clone, Copy, PartialEq)]
pub enum View {
    Home,
    Search,
    Playing,
    Queue,
    Library,
}

pub const VIEWS: [View; 5] = [View::Home, View::Search, View::Playing, View::Queue, View::Library];

/// What a view is showing.
#[derive(Clone, Copy, PartialEq)]
pub enum Face {
    Shelves,
    Songs,
    Folders,
    Player,
}

pub struct Item {
    pub t: Track,
    /// Added by YouTube Music's radio, not by the listener.
    pub auto: bool,
}

/// What is under the mouse; the interface fills in where, on every draw.
#[derive(Clone, Copy, PartialEq)]
pub enum Hit {
    View(View),
    /// Same as pressing this key.
    Key(KeyCode),
    /// Song, folder or search result by index.
    Row(usize),
    /// The heart column of a song row.
    Heart(usize),
    /// Shelf and card on a page of shelves.
    Card(usize, usize),
    /// Shelf and direction to scroll it.
    Shelf(usize, isize),
    LikeCurrent,
    Seek,
    Volume,
    /// A side of the switch: the record, or the lyrics.
    Record(bool),
}

/// Where the cursor is on a page.
#[derive(Clone, Copy, Default)]
struct Place {
    home_at: (usize, usize),
    home_top: usize,
    sel: usize,
    top: usize,
}

pub struct App {
    pub st: State,
    dir: PathBuf,
    home_dir: PathBuf,
    player: Player,
    tx: Sender<Msg>,
    pub view: View,

    pub q: Vec<Item>,
    /// Index of the current song in `q`, if anything was started.
    pub pos: Option<usize>,
    pub time: f64,
    pub dur: f64,
    pub paused: bool,
    /// Waiting for an address or for data.
    pub loading: bool,
    /// Already in the history.
    counted: bool,
    failures: u32,
    /// Song that already got its second chance.
    retried: Option<String>,
    /// Where to go on after the line broke in the middle of a song.
    resume: f64,
    /// Nothing is loaded: this song and those after it could not be played.
    dead: bool,
    /// Number of the current playback, and of the one to follow it.
    key: u64,
    upcoming: Option<Upcoming>,
    last_key: u64,
    songs: HashMap<String, Song>,
    /// The song's band levels, filled from the front while it is still being fetched.
    heard: Heard,
    /// The shape of the song, and what it was made from.
    wave: ((u64, usize, usize, f64), Vec<f32>),

    pub home: Vec<Shelf>,
    /// Pages opened on top of the view, each with where the cursor was before.
    pages: Vec<(Page, Place)>,
    /// Id of the page that is on its way.
    opening: Option<String>,
    pub home_at: (usize, usize),

    pub query: String,
    pub typing: bool,
    pub results: Vec<Track>,
    pub searching: bool,
    /// What was searched for last; the listener may be typing something else by now.
    asked: String,

    pub local: Vec<Track>,
    pub playlists: Vec<(String, String)>,
    pub folder: usize,
    pub sel: usize,

    pub lyrics: Lyrics,
    pub cues: Vec<stage::Cue>,
    /// The lyrics in Latin letters, if they are Japanese and that is wanted.
    pub latin: Option<Lyrics>,
    pub japanese: bool,
    /// The same lyrics in the letters that are not wanted now, once they were made.
    other: Option<Shown>,
    /// Goes up with every new `lyrics`; the other one says for which of them letters are on the way.
    lyrics_no: u64,
    writing: u64,
    /// Being timed by ear right now.
    pub timing: bool,
    pub stage: stage::Stage,
    /// When `time` was true.
    time_at: Instant,

    pub hits: Vec<(Rect, Hit)>,
    last_click: Option<(Instant, Position)>,
    drag: Option<(Rect, Hit)>,
    /// Where the progress bar is being dragged to.
    pub scrub: Option<f64>,
    /// First visible row of a list, and how many fit.
    pub top: usize,
    pub page: usize,
    pub home_top: usize,
    /// Shelves and cards that fit.
    pub home_fit: (usize, usize),

    covers: HashMap<(String, u32), Option<Arc<RgbImage>>>,
    pub toast: Option<(String, Instant)>,
    /// When the volume was changed, if that is not in the file yet.
    unsaved: Option<Instant>,
    /// Nothing but the lyrics.
    pub full: bool,
    pub logged_in: bool,
    /// The browsers are being searched for a session.
    pub connecting: bool,
    /// When the account was asked last, whether it answered, and whether it is being asked now.
    pub synced: Option<(Instant, bool)>,
    pub syncing: bool,
    /// Songs are being put into the account's history.
    telling: bool,
    /// Likes the account took lately; its own list shows them a little later.
    fresh: Vec<(String, bool, Instant)>,
    /// The terminal draws 2 by 4 dots in a cell.
    octants: bool,
    quit: bool,
}

struct Upcoming {
    key: u64,
    id: String,
    /// Length, once the song is here; lists often leave it out.
    secs: f64,
    /// Work on its lyrics stops when this is gone.
    wanted: Arc<()>,
}

/// Seconds between two levels, the levels, and how the song feels as far as it was heard.
type Heard = Arc<Mutex<(f64, Vec<[f32; ear::BANDS]>, Option<Feel>)>>;

impl App {
    /// Without asking the network for anything yet.
    fn bare(st: State, dir: PathBuf, local: Vec<Track>, tx: Sender<Msg>) -> Result<Self> {
        let player = Player::new(tx.clone(), st.volume)?;
        Ok(App {
            st, dir, player, tx, local, home_dir: PathBuf::new(),
            view: View::Home, q: vec![], pos: None, time: 0.0, dur: 0.0, paused: false, loading: false, counted: false, failures: 0, retried: None,
            resume: 0.0, dead: false, key: 0, upcoming: None, last_key: 0, songs: HashMap::new(), heard: Heard::default(), wave: Default::default(), home: vec![], pages: vec![], opening: None, home_at: (0, 0),
            query: String::new(), typing: false, results: vec![], searching: false, asked: String::new(), playlists: vec![], folder: 0, sel: 0,
            lyrics: Lyrics::default(), cues: vec![], latin: None, japanese: false, other: None, lyrics_no: 0, writing: 0, timing: false, stage: Default::default(), time_at: Instant::now(), hits: vec![], last_click: None, drag: None, scrub: None,
            top: 0, page: 1, home_top: 0, home_fit: (1, 1), covers: HashMap::new(), toast: None, unsaved: None, full: false, logged_in: false, connecting: false, synced: None, syncing: false, telling: false, fresh: vec![], octants: false, quit: false,
        })
    }

    fn new(st: State, dir: PathBuf, home: &Path, tx: Sender<Msg>) -> Result<Self> {
        let mut local = vec![];
        net::local(&home.join("Music"), &mut local);
        let mut a = App::bare(st, dir, local, tx)?;
        a.st.add(&a.local);
        a.home_dir = home.to_path_buf();
        match a.st.browser.clone() {
            Some(b) => {
                let home = home.to_path_buf();
                a.bg(move || Msg::LoggedIn(net::login(&home, &b)));
            }
            None => a.fetch_home(),
        }
        std::thread::spawn(net::visitor);
        Ok(a)
    }

    fn bg(&self, f: impl FnOnce() -> Msg + Send + 'static) {
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(f());
        });
    }

    fn fetch_home(&self) {
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let (mut first, mut told) = (true, false);
            while let Err(e) = net::home(|s| _ = tx.send(Msg::Home(Ok(s), std::mem::take(&mut first)))) {
                if !std::mem::replace(&mut told, true) && tx.send(Msg::Home(Err(e), first)).is_err() || !first {
                    break;
                }
                // The computer may not be online yet.
                std::thread::sleep(Duration::from_secs(10));
            }
        });
    }

    /// Take over the session of a browser, whichever has one.
    fn connect(&mut self) {
        if self.connecting {
            return;
        }
        self.connecting = true;
        self.say(tr("Tarayıcılarında YouTube Music oturumu aranıyor…", "Looking for a YouTube Music session in your browsers…"));
        let (home, last) = (self.home_dir.clone(), self.st.browser.clone());
        self.bg(move || {
            let mut all = cookies::browsers(&home);
            all.sort_by_key(|b| Some(b) != last.as_ref());
            Msg::Connected(net::connect(&home, &all))
        });
    }

    /// Get what is new on the account; what is new here is sent once that is known.
    fn sync(&mut self) {
        let Some(browser) = self.st.browser.clone().filter(|_| self.logged_in && !self.syncing) else { return };
        self.syncing = true;
        let home = self.home_dir.clone();
        let known: Vec<String> = self.st.liked.iter().filter(|i| self.st.remote_likes.contains(*i)).cloned().collect();
        self.bg(move || Msg::Account(Box::new(net::account(&home, &browser, &known))));
    }

    /// Now and then, and sooner if it failed.
    fn sync_due(&self) -> bool {
        self.synced.is_some_and(|(at, ok)| at.elapsed().as_secs() > if ok { 600 } else { 60 })
    }

    /// Bring the likes that the account does not have yet, one after the other.
    fn send_likes(&self) {
        let owed = self.st.likes_owed();
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            for (id, on) in owed {
                let r = net::like(&id, on);
                let failed = r.is_err();
                if tx.send(Msg::Liked(id, on, r)).is_err() || failed {
                    return;
                }
            }
        });
    }

    /// Tell the account what was played here. What fails stays owed.
    fn tell(&mut self) {
        let owed: Vec<String> = self.st.plays.iter().filter(|p| p.owed).map(|p| p.id.clone()).collect();
        if !self.logged_in || self.telling || owed.is_empty() {
            return;
        }
        self.telling = true;
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            for id in owed {
                if net::played(&id).is_err() || tx.send(Msg::Told(Some(id))).is_err() {
                    break;
                }
            }
            let _ = tx.send(Msg::Told(None));
        });
    }

    fn save(&mut self) {
        self.st.prune();
        self.st.add(&self.local);
        if let Err(e) = save(&self.dir, &self.st) {
            self.say(format!("{}: {e}", tr("Kaydedilemedi", "Could not save")));
        }
    }

    pub fn say(&mut self, s: impl Into<String>) {
        self.toast = Some((s.into(), Instant::now()));
    }

    pub fn current(&self) -> Option<&Track> {
        self.q.get(self.pos?).map(|i| &i.t)
    }

    /// Position in the song at the speakers right now.
    pub fn clock(&self) -> f64 {
        let run = !self.paused && !self.loading;
        self.time + if run { self.time_at.elapsed().as_secs_f64().min(3.0) } else { 0.0 }
    }

    /// The clock as the lyrics see it, moved by hand if the listener did.
    pub fn lyric_clock(&self) -> f64 {
        let by = self.current().and_then(|t| self.st.offsets.get(&t.id)).copied().unwrap_or(0.0);
        self.clock() + by
    }

    pub fn coarse(&self) -> bool {
        self.st.coarse.unwrap_or(!self.octants)
    }

    /// Words without times are read from a list; they come on stage once the ear has timed them.
    pub fn on_stage(&self) -> bool {
        self.view == View::Playing && (self.st.record || self.lyrics.to_read().is_none())
    }

    /// Band levels at this second of the song, if that part was heard already.
    pub fn levels(&self, t: f64) -> Option<[f32; ear::BANDS]> {
        let h = self.heard.lock().unwrap();
        h.1.get((t / h.0.max(0.001)) as usize).copied()
    }

    /// How the song moves on the stage, and whether that was chosen by hand.
    pub fn feel(&self) -> (Feel, bool) {
        let heard = self.heard.lock().unwrap().2.unwrap_or_default();
        let own = self.current().and_then(|t| self.st.feels.get(&t.id)).copied();
        (Feel { kind: own.unwrap_or(heard.kind), ..heard }, own.is_some())
    }

    /// The next way to move for this song; after the last one its sound decides again.
    fn next_feel(&mut self) {
        let Some(id) = self.current().map(|t| t.id.clone()) else { return };
        let next = match self.st.feels.get(&id) {
            None => Some(feel::KINDS[0]),
            Some(k) => feel::KINDS.iter().skip_while(|x| *x != k).nth(1).copied(),
        };
        match next {
            Some(k) => _ = self.st.feels.insert(id, k),
            None => _ = self.st.feels.remove(&id),
        }
        let (now, own) = self.feel();
        let how = if own { tr("bu şarkı için seçtin", "your choice for this song") } else { tr("sesine göre", "by its sound") };
        self.say(format!("{}: {} · {how}", tr("Hava", "Feel"), ui::feel_name(now.kind)));
        self.save();
    }

    /// How loud each of `n` equal parts of the song is, 0 to 1; 0 as well if it was not heard yet.
    pub fn wave(&mut self, n: usize) -> &[f32] {
        let h = self.heard.lock().unwrap();
        // Drawn thirty times a second, but it only changes while the song is being heard.
        let of = (self.key, h.1.len(), n, self.dur);
        if self.wave.0 != of {
            self.wave = (of, wave(&h.1, h.0, self.dur, n));
        }
        &self.wave.1
    }

    /// The cover if it is here; asks for it otherwise.
    pub fn cover(&mut self, url: &str, px: u32) -> Option<Arc<RgbImage>> {
        let key = (url.to_string(), px);
        if url.is_empty() {
            return None;
        }
        if !self.covers.contains_key(&key) {
            if self.covers.len() > 400 {
                self.covers.clear();
            }
            self.covers.insert(key.clone(), None);
            let k = key.clone();
            self.bg(move || Msg::Cover(k.clone(), net::cover(&k.0, k.1)));
        }
        self.covers[&key].clone()
    }

    // ---------- Playback ----------

    fn play_list(&mut self, tracks: Vec<Track>, at: usize) {
        self.st.add(&tracks);
        self.q = tracks.into_iter().map(|t| Item { t, auto: false }).collect();
        self.start(at);
    }

    fn start(&mut self, at: usize) {
        self.upcoming = None;
        self.player.stop();
        self.last_key += 1;
        if at >= self.q.len() {
            // A new number, so that a song still on its way does not start after all.
            (self.pos, self.key, self.loading, self.paused) = (None, self.last_key, false, false);
            return;
        }
        self.begin(at, self.last_key);
        self.loading = true;
        self.prepare(self.key, self.q[at].t.id.clone());
        self.prefetch();
    }

    /// `at` is the current song from now on, played as number `key`.
    fn begin(&mut self, at: usize, key: u64) {
        self.pos = Some(at);
        self.key = key;
        let t = self.q[at].t.clone();
        (self.time, self.time_at, self.dur) = (0.0, Instant::now(), t.secs as f64);
        (self.paused, self.loading, self.counted, self.timing) = (false, false, false, false);
        (self.resume, self.dead) = (0.0, false);
        self.lyrics = Lyrics::default();
        self.cues.clear();
        (self.latin, self.other, self.japanese) = (None, None, false);
        self.lyrics_no += 1;
        self.heard = Heard::default();
        if let Some(s) = self.songs.get(&t.id).cloned() {
            self.listen(&s);
        }
        if t.secs > 0 {
            self.fetch_lyrics(t);
        }
        if self.q.len() - at < 4 {
            self.refill();
        }
    }

    /// Get a song ready to be decoded, off the main thread.
    fn prepare(&self, key: u64, id: String) {
        let song = self.songs.get(&id).cloned();
        self.bg(move || {
            let go = || {
                let song = song.map_or_else(|| Song::open(&id), Ok)?;
                let input = Input::new(&song)?;
                Ok((song, input))
            };
            Msg::Ready(key, go())
        });
    }

    /// Have the next song at hand, so that it follows without a gap.
    fn prefetch(&mut self) {
        let next = self.pos.and_then(|p| self.q.get(p + 1)).map(|i| i.t.id.clone());
        if next.as_ref() == self.upcoming.as_ref().map(|u| &u.id) {
            return;
        }
        self.player.next(None);
        self.upcoming = next.map(|id| {
            self.last_key += 1;
            self.prepare(self.last_key, id.clone());
            Upcoming { key: self.last_key, id, secs: 0.0, wanted: Arc::new(()) }
        });
    }

    fn ready(&mut self, key: u64, r: Result<(Song, Input)>) {
        if key == self.key {
            match r {
                Ok((song, mut input)) => {
                    if self.resume > 0.0 && input.seek(self.resume).is_ok() {
                        (self.time, self.time_at) = (self.resume, Instant::now());
                    }
                    self.length(input.secs);
                    if let Some(id) = self.current().map(|t| t.id.clone())
                        && self.songs.insert(id, song.clone()).is_none()
                    {
                        self.listen(&song);
                    }
                    self.player.play(key, input);
                    if self.paused {
                        self.player.pause(true);
                    }
                }
                Err(e) => self.failed(e.to_string()),
            }
        } else if let Some(u) = self.upcoming.as_mut().filter(|u| u.key == key) {
            // If it failed it is tried again when its turn comes.
            if let Ok((song, input)) = r {
                u.secs = input.secs;
                let (id, wanted) = (u.id.clone(), Arc::downgrade(&u.wanted));
                if let Some(mut t) = self.q.iter().map(|i| &i.t).find(|t| t.id == id && !t.local()).cloned() {
                    if t.secs == 0 {
                        t.secs = input.secs as u32;
                    }
                    self.lyrics_ahead(t, song.clone(), wanted);
                }
                self.songs.insert(id, song);
                self.player.next(Some((key, input)));
            }
        }
        // A song is a few megabytes: keep only what is playing and what follows.
        let keep = [self.current().map(|t| t.id.clone()), self.upcoming.as_ref().map(|u| u.id.clone())];
        self.songs.retain(|id, _| keep.iter().flatten().any(|k| k == id));
    }

    /// Hear the song ahead of the speakers, for the picture.
    fn listen(&self, song: &Song) {
        let (song, heard) = (song.clone(), Arc::downgrade(&self.heard));
        std::thread::spawn(move || {
            let _ = sound::listen(&song, false, |ear| {
                let Some(heard) = heard.upgrade() else { return false }; // nobody looks at it any more
                let mut h = heard.lock().unwrap();
                h.0 = ear.step();
                h.1.extend(ear.levels());
                if h.2.is_none() && ear.step() * h.1.len() as f64 > 90.0 {
                    h.2 = feel::feel(&h.1, h.0); // a first guess; quiet beginnings mislead
                }
                true
            });
            if let Some(heard) = heard.upgrade() {
                let mut h = heard.lock().unwrap();
                h.2 = feel::feel(&h.1, h.0);
            }
        });
    }

    fn fetch_lyrics(&self, t: Track) {
        if cfg!(test) {
            return; // tests stay off the network
        }
        let (tx, dir, romaji) = (self.tx.clone(), self.dir.join("sozler"), self.st.romaji);
        std::thread::spawn(move || {
            lyrics::fetch(&t, &dir, |l| {
                let shown = Shown::new(&l, romaji);
                let _ = tx.send(Msg::Lyrics(t.id.clone(), l, shown));
            });
        });
    }

    /// Puts these on the stage and keeps the ones that were there.
    fn swap(&mut self, new: Shown) {
        let romaji = !new.romaji;
        self.other = Some(Shown { cues: std::mem::replace(&mut self.cues, new.cues), latin: std::mem::replace(&mut self.latin, new.latin), romaji });
    }

    /// The lyrics in the letters that are wanted now.
    fn write_again(&mut self) {
        if std::mem::replace(&mut self.writing, self.lyrics_no) == self.lyrics_no {
            return;
        }
        let (l, romaji, no) = (self.lyrics.clone(), self.st.romaji, self.lyrics_no);
        self.bg(move || Msg::Letters(no, Shown::new(&l, romaji)));
    }

    /// Have the words of the next song ready, timed by ear if need be, before it starts.
    fn lyrics_ahead(&self, t: Track, song: Song, wanted: Weak<()>) {
        let dir = self.dir.join("sozler");
        std::thread::spawn(move || {
            let mut l = Lyrics::default();
            lyrics::fetch(&t, &dir, |found| l = found);
            if l.unheard()
                && let Ok(ear) = sound::listen(&song, true, |_| wanted.strong_count() > 0)
            {
                lyrics::keep(&t, &dir, &l.by_ear(&ear));
            }
        });
    }

    /// Find out when untimed words are sung by listening to the song.
    fn time_lyrics(&mut self) {
        let Some(t) = self.current().cloned() else { return };
        let Some(song) = self.songs.get(&t.id).cloned().filter(|_| self.lyrics.unheard() && !self.timing) else { return };
        self.timing = true;
        let (l, dir) = (self.lyrics.clone(), self.dir.join("sozler"));
        let (heard, tx, romaji) = (Arc::downgrade(&self.heard), self.tx.clone(), self.st.romaji);
        self.bg(move || {
            // On a slow line the song takes a while: what was heard so far is shown meanwhile.
            let (mut fits, mut next, mut last) = (None, 20.0, Instant::now());
            let ear = sound::listen(&song, true, |ear| {
                if ear.secs() > next && last.elapsed() > Duration::from_millis(1500) {
                    if let Some(l) = l.so_far(ear, &mut fits) {
                        let shown = Shown::new(&l, romaji);
                        let _ = tx.send(Msg::Lyrics(t.id.clone(), l, shown));
                    }
                    (next, last) = (ear.secs() + 5.0, Instant::now());
                }
                heard.strong_count() > 0
            });
            let l = match ear {
                Ok(ear) => {
                    let l = l.by_ear(&ear);
                    lyrics::keep(&t, &dir, &l);
                    l
                }
                Err(_) => Lyrics { guess: l.guess || l.untimed(), checked: true, loans: vec![], ..l },
            };
            let shown = Shown::new(&l, romaji);
            Msg::Lyrics(t.id, l, shown)
        });
    }

    /// The length is only known for sure once the song is here; lyrics are matched by it.
    fn length(&mut self, secs: f64) {
        if secs <= 0.0 {
            return;
        }
        self.dur = secs;
        if let Some(mut t) = self.current().cloned().filter(|t| t.secs == 0) {
            t.secs = secs as u32;
            self.st.add(std::slice::from_ref(&t));
            if let Some(p) = self.pos {
                self.q[p].t = t.clone();
            }
            self.fetch_lyrics(t);
        }
    }

    /// Let YouTube Music's radio go on where the queue ends.
    fn refill(&mut self) {
        if let Some(id) = self.q.iter().rev().find(|i| !i.t.local()).map(|i| i.t.id.clone()) {
            self.bg(move || Msg::Radio(id.clone(), net::radio(&id)));
        }
    }

    fn step(&mut self, by: isize) {
        let Some(pos) = self.pos else { return };
        if by < 0 && !self.dead && (self.time > 5.0 || pos == 0) {
            self.seek(0.0);
            return;
        }
        self.start(pos.saturating_add_signed(by));
    }

    fn failed(&mut self, why: String) {
        self.upcoming = None;
        let from = self.time;
        // YouTube turns a request down now and then; a second one usually works.
        if let Some(id) = self.current().map(|t| t.id.clone()).filter(|id| self.retried.as_ref() != Some(id)) {
            self.songs.remove(&id);
            self.retried = Some(id);
            if let Some(p) = self.pos {
                self.start(p);
                self.resume = from;
            }
            return;
        }
        self.say(format!("{}: {why}", tr("Çalınamadı", "Could not play")));
        self.failures += 1;
        self.loading = false;
        if self.failures < 3 {
            self.start(self.pos.map_or(0, |p| p + 1));
        } else {
            (self.paused, self.dead) = (true, true);
        }
    }

    fn sound(&mut self, e: sound::Event) -> bool {
        match e {
            sound::Event::Time { key, t, playing } => {
                if let Some(p) = self.pos
                    && let Some(u) = self.upcoming.take_if(|u| u.key == key)
                {
                    self.begin(p + 1, key);
                    self.length(u.secs);
                    self.prefetch();
                }
                if key != self.key {
                    return false;
                }
                // Reports jitter by a few milliseconds; the picture must not.
                let off = t - self.clock();
                let was = (self.loading, self.time as i64);
                self.time = if off.abs() < 0.06 { self.clock() + off * 0.1 } else { t };
                self.time_at = Instant::now();
                self.loading = !playing && !self.paused;
                if t > self.resume + 5.0 {
                    self.failures = 0;
                    self.retried = None;
                }
                if !self.counted && t > 30f64.min(self.dur / 2.0).max(1.0) {
                    self.counted = true;
                    if let Some(t) = self.current().cloned() {
                        // Saving drops songs that were not played yet: this one may be gone from there.
                        self.st.add(std::slice::from_ref(&t));
                        let owed = self.st.browser.is_some() && !t.local();
                        self.st.plays.push(Play { id: t.id, at: net::now(), yt: false, owed });
                        self.save();
                        self.tell();
                    }
                }
                return was != (self.loading, self.time as i64);
            }
            // About a song that was left in the meantime.
            sound::Event::Ended(key) | sound::Event::Failed(key, _) if key != self.key && self.upcoming.as_ref().is_none_or(|u| u.key != key) => return false,
            sound::Event::Ended(_) => self.step(1),
            sound::Event::Failed(_, why) => self.failed(why),
        }
        true
    }

    // ---------- Selection ----------

    pub fn face(&self) -> Face {
        match (self.view, self.pages.last()) {
            (View::Playing, _) => Face::Player,
            (_, Some((Page::Shelves(..), _))) => Face::Shelves,
            (_, Some(_)) | (View::Search | View::Queue, None) => Face::Songs,
            (View::Home, None) => Face::Shelves,
            (View::Library, None) => Face::Folders,
        }
    }

    /// Title of the page opened on top of the view.
    pub fn open(&self) -> Option<&str> {
        self.pages.last().map(|p| match &p.0 {
            Page::Songs(t, _) | Page::Shelves(t, _) => t.as_str(),
        })
    }

    pub fn shelves(&mut self) -> &mut Vec<Shelf> {
        match self.pages.last_mut() {
            Some((Page::Shelves(_, s), _)) => s,
            _ => &mut self.home,
        }
    }

    pub fn folders(&self) -> Vec<String> {
        let mut v = vec![format!("♥ {} ({})", tr("Beğenilenler", "Liked"), self.st.liked.len()), tr("Geçmiş", "History").into(), format!("{} ({})", tr("Bu Bilgisayar", "This computer"), self.local.len())];
        v.extend(self.playlists.iter().map(|p| p.0.clone()));
        if !self.logged_in {
            v.push(tr("YouTube'a Bağlan", "Connect to YouTube Music").into());
        }
        v
    }

    pub fn tracks(&self) -> Vec<&Track> {
        match (self.view, self.pages.last()) {
            (_, Some((Page::Songs(_, t), _))) => t.iter().collect(),
            (_, Some(_)) => vec![],
            (View::Search, _) => self.results.iter().collect(),
            (View::Queue, _) => self.q.iter().map(|i| &i.t).collect(),
            _ => vec![],
        }
    }

    fn card(&mut self) -> Option<Card> {
        let (row, col) = self.home_at;
        self.shelves().get(row)?.cards.get(col).cloned()
    }

    fn selected(&mut self) -> Option<Track> {
        match self.face() {
            Face::Player => self.current().cloned(),
            Face::Shelves => match self.card()? {
                Card::Song(t) => Some(t),
                Card::Page { .. } => None,
            },
            _ => self.tracks().get(self.sel).copied().cloned(),
        }
    }

    fn go(&mut self, v: View) {
        if let Some((_, p)) = self.pages.drain(..).next() {
            (self.home_at, self.home_top) = (p.home_at, p.home_top);
        }
        (self.view, self.opening) = (v, None);
        self.typing = v == View::Search && self.results.is_empty();
        self.sel = if v == View::Queue { self.pos.unwrap_or(0) } else { 0 };
        if v == View::Library && self.synced.is_some_and(|s| s.0.elapsed().as_secs() > 60) {
            self.sync();
        }
        self.top = 0;
    }

    fn push(&mut self, p: Page) {
        self.pages.push((p, Place { home_at: self.home_at, home_top: self.home_top, sel: self.sel, top: self.top }));
        (self.home_at, self.home_top, self.sel, self.top) = ((0, 0), 0, 0, 0);
    }

    fn back(&mut self) {
        self.opening = None;
        if let Some((_, p)) = self.pages.pop() {
            (self.home_at, self.home_top, self.sel, self.top) = (p.home_at, p.home_top, p.sel, p.top);
        }
    }

    fn visit(&mut self, id: String, title: String) {
        self.say(format!("{title} {}", tr("açılıyor…", "is opening…")));
        self.opening = Some(id.clone());
        self.bg(move || Msg::Page(id.clone(), net::page(&id, &title)));
    }

    fn enter(&mut self) {
        match self.face() {
            Face::Shelves => match self.card() {
                Some(Card::Page { title, id, .. }) => self.visit(id, title),
                // On the front page one song is a starting point, as on YouTube Music itself;
                // an artist's songs are a list.
                Some(Card::Song(t)) if self.pages.is_empty() => self.play_list(vec![t], 0),
                Some(Card::Song(_)) => {
                    let (row, col) = self.home_at;
                    let songs = |c: &[Card]| c.iter().filter_map(|c| if let Card::Song(t) = c { Some(t.clone()) } else { None }).collect::<Vec<_>>();
                    let cards = &self.shelves()[row].cards;
                    let (all, at) = (songs(cards), songs(&cards[..col]).len());
                    self.play_list(all, at);
                }
                None => {}
            },
            Face::Songs if self.view == View::Queue => {
                if self.sel < self.q.len() {
                    self.start(self.sel);
                }
            }
            Face::Songs if self.view == View::Search && self.pages.is_empty() => {
                if let Some(t) = self.selected() {
                    self.play_list(vec![t], 0);
                }
            }
            Face::Songs => {
                if self.sel < self.tracks().len() {
                    self.play_list(self.tracks().into_iter().cloned().collect(), self.sel);
                }
            }
            Face::Folders => {
                let name = self.folders()[self.folder].clone();
                let tracks = match self.folder {
                    0 => self.st.get(&self.st.liked),
                    1 => self.st.history(),
                    2 => self.local.clone(),
                    n if n - 3 >= self.playlists.len() => return self.connect(),
                    n => {
                        let (title, id) = self.playlists[n - 3].clone();
                        return self.visit(id, title);
                    }
                };
                self.push(Page::Songs(name, tracks));
            }
            Face::Player => {}
        }
    }

    fn like(&mut self, t: Option<Track>) {
        let Some(t) = t else { return };
        self.st.add(std::slice::from_ref(&t));
        let on = !self.st.liked.contains(&t.id);
        if on {
            self.st.liked.insert(0, t.id.clone());
        } else {
            self.st.liked.retain(|i| *i != t.id);
        }
        self.say(format!("{} {}", if on { tr("♥ Beğenildi:", "♥ Liked:") } else { tr("Beğeni kaldırıldı:", "Like removed:") }, t.title));
        self.save();
        if self.logged_in && !t.local() {
            self.bg(move || Msg::Liked(t.id.clone(), on, net::like(&t.id, on)));
        }
    }

    fn enqueue(&mut self) {
        let Some(t) = self.selected() else { return };
        self.st.add(std::slice::from_ref(&t));
        self.say(format!("{} {}", tr("Sıraya eklendi:", "Added to the queue:"), t.title));
        let from = self.pos.map_or(self.q.len(), |p| p + 1);
        let at = self.q[from..].iter().position(|i| i.auto).map_or(self.q.len(), |i| from + i);
        self.q.insert(at, Item { t, auto: false });
        if self.pos.is_none() {
            self.start(at);
        } else {
            self.prefetch();
        }
    }

    /// Move this song's lyrics by hand; remembered.
    fn shift(&mut self, by: f64) {
        let Some(id) = self.current().map(|t| t.id.clone()) else { return };
        let v = self.st.offsets.entry(id.clone()).or_default();
        *v = ((*v + by) * 10.0).round() / 10.0;
        let now = *v;
        if now == 0.0 {
            self.st.offsets.remove(&id);
        }
        self.say(format!("{}: {now:+.1} {}", tr("Sözler", "Lyrics"), tr("sn", "s")));
        self.save();
    }

    // ---------- Input ----------

    fn key(&mut self, code: KeyCode, ctrl: bool) {
        if ctrl && code == KeyCode::Char('c') {
            self.quit = true;
            return;
        }
        if self.typing {
            match code {
                KeyCode::Esc | KeyCode::Down | KeyCode::Tab => self.typing = false,
                KeyCode::Backspace => _ = self.query.pop(),
                KeyCode::Char('u') if ctrl => self.query.clear(),
                KeyCode::Char(c) if !ctrl => self.query.push(c),
                KeyCode::Enter if !self.query.trim().is_empty() => {
                    self.typing = false;
                    self.searching = true;
                    let q = self.query.trim().to_string();
                    self.asked.clone_from(&q);
                    self.bg(move || Msg::Search(q.clone(), net::search(&q)));
                }
                _ => {}
            }
            return;
        }
        let face = self.face();
        let len = if face == Face::Folders { self.folders().len() } else { self.tracks().len() };
        match code {
            KeyCode::Char('q') => self.quit = true,
            KeyCode::Char(c @ '1'..='5') => self.go(VIEWS[c as usize - '1' as usize]),
            KeyCode::Tab | KeyCode::BackTab => {
                let i = VIEWS.iter().position(|v| *v == self.view).unwrap_or(0);
                self.go(VIEWS[(i + if code == KeyCode::Tab { 1 } else { 4 }) % 5]);
            }
            KeyCode::Char('/') => {
                self.go(View::Search);
                self.typing = true;
                self.query.clear();
            }
            KeyCode::Esc if self.full => (self.full, self.toast) = (false, None),
            KeyCode::Esc | KeyCode::Backspace => self.back(),
            KeyCode::Char('f') => {
                self.full = !self.full;
                self.toast = None;
                if self.full {
                    self.go(View::Playing);
                    self.say(tr("Geri dönmek için f", "f to go back"));
                }
            }
            KeyCode::Char('m') => {
                self.st.hide_menu = !self.st.hide_menu;
                self.save();
            }
            KeyCode::Char('h') => {
                self.st.hide_keys = !self.st.hide_keys;
                self.save();
            }
            KeyCode::Char(' ') if self.dead => self.start(self.pos.unwrap_or(0)),
            KeyCode::Char(' ') if self.current().is_some() => {
                self.time = self.clock();
                self.time_at = Instant::now();
                self.paused = !self.paused;
                self.player.pause(self.paused);
            }
            KeyCode::Char('n') => self.step(1),
            KeyCode::Char('p') => self.step(-1),
            KeyCode::Char('.') => self.seek(self.clock() + 10.0),
            KeyCode::Char(',') => self.seek(self.clock() - 10.0),
            KeyCode::Char(c @ ('+' | '=' | '-')) => {
                self.volume(self.st.volume + if c == '-' { -5 } else { 5 });
            }
            KeyCode::Char('b') => {
                let t = self.selected();
                self.like(t);
            }
            KeyCode::Char('[') => self.shift(-0.1),
            KeyCode::Char(']') => self.shift(0.1),
            KeyCode::Char('g') => {
                self.st.coarse = Some(!self.coarse());
                self.save();
            }
            KeyCode::Char('s') => {
                // From any other page it opens the lyrics.
                self.show_record(self.view == View::Playing && !self.st.record);
            }
            KeyCode::Char('r') if self.japanese => {
                self.st.romaji = !self.st.romaji;
                self.save();
                match self.other.take() {
                    Some(o) => self.swap(o),
                    None => self.write_again(),
                }
            }
            KeyCode::Char('e') => self.next_feel(),
            KeyCode::Char('a') => self.enqueue(),
            KeyCode::Enter => self.enter(),
            KeyCode::Down | KeyCode::Char('j') | KeyCode::Up | KeyCode::Char('k') | KeyCode::PageDown | KeyCode::PageUp => {
                let by = match code {
                    KeyCode::Down | KeyCode::Char('j') => 1,
                    KeyCode::PageDown => 10,
                    KeyCode::PageUp => -10,
                    _ => -1,
                };
                let to = |i: usize, len: usize| i.saturating_add_signed(by).min(len.saturating_sub(1));
                if face == Face::Shelves {
                    self.home_at.0 = to(self.home_at.0, self.shelves().len());
                    self.keep_card();
                } else if face == Face::Folders {
                    self.folder = to(self.folder, len);
                } else {
                    self.sel = to(self.sel, len);
                }
            }
            KeyCode::Left if face == Face::Shelves => self.home_at.1 = self.home_at.1.saturating_sub(1),
            KeyCode::Right if face == Face::Shelves => {
                self.home_at.1 += 1;
                self.keep_card();
            }
            _ => {}
        }
    }

    fn volume(&mut self, v: i64) {
        self.unsaved = Some(Instant::now());
        self.st.volume = v.clamp(0, 100);
        self.player.volume(self.st.volume);
    }

    fn seek(&mut self, t: f64) {
        if self.current().is_none() || self.loading || self.dead {
            return;
        }
        let t = t.clamp(0.0, if self.dur > 0.0 { (self.dur - 1.0).max(0.0) } else { f64::MAX });
        self.player.seek(self.key, t);
        (self.time, self.time_at) = (t, Instant::now());
    }

    fn mouse(&mut self, m: MouseEvent) -> bool {
        let at = Position::new(m.column, m.row);
        let found = self.hits.iter().rev().find(|h| h.0.contains(at)).copied();
        let share = |r: Rect| (m.column.saturating_sub(r.x) as f64 / r.width.saturating_sub(1).max(1) as f64).clamp(0.0, 1.0);
        match m.kind {
            MouseEventKind::Down(b) => {
                let twice = self.last_click.take().is_some_and(|(t, p)| t.elapsed().as_millis() < 400 && p == at);
                let Some((r, hit)) = found else { return false };
                self.typing = false;
                // Selecting may scroll what is under the pointer, so a double click
                // acts on what the first click picked.
                if twice && b == MouseButton::Left && matches!(hit, Hit::Row(_) | Hit::Card(..)) {
                    self.enter();
                    return true;
                }
                match hit {
                    Hit::Row(i) if self.face() == Face::Folders => self.folder = i,
                    Hit::Row(i) | Hit::Heart(i) => self.sel = i,
                    Hit::Card(row, col) => self.home_at = (row, col),
                    _ if b != MouseButton::Left => return true,
                    Hit::View(v) => self.go(v),
                    Hit::Key(k) => self.key(k, false),
                    Hit::Shelf(row, by) => self.scroll_shelf(row, by * self.home_fit.1.max(1) as isize),
                    Hit::LikeCurrent => self.like(self.current().cloned()),
                    Hit::Record(on) => self.show_record(on),
                    Hit::Seek => {
                        self.drag = Some((r, hit));
                        self.scrub = Some(share(r) * self.dur);
                    }
                    Hit::Volume => {
                        self.drag = Some((r, hit));
                        self.volume((share(r) * 20.0).round() as i64 * 5);
                    }
                }
                match (hit, b) {
                    (Hit::Heart(_), MouseButton::Left) | (Hit::Row(_) | Hit::Heart(_) | Hit::Card(..), MouseButton::Middle) => {
                        let t = self.selected();
                        self.like(t);
                    }
                    (Hit::Row(_) | Hit::Heart(_) | Hit::Card(..), MouseButton::Right) => self.enqueue(),
                    (Hit::Row(_) | Hit::Card(..), MouseButton::Left) => self.last_click = Some((Instant::now(), at)),
                    _ => {}
                }
            }
            MouseEventKind::Drag(MouseButton::Left) => match self.drag {
                Some((r, Hit::Seek)) => self.scrub = Some(share(r) * self.dur),
                Some((r, _)) => self.volume((share(r) * 20.0).round() as i64 * 5),
                None => return false,
            },
            MouseEventKind::Up(_) => {
                self.drag = None;
                match self.scrub.take() {
                    Some(t) if self.current().is_some() => self.seek(t),
                    _ => return false,
                }
            }
            MouseEventKind::ScrollUp | MouseEventKind::ScrollDown | MouseEventKind::ScrollLeft | MouseEventKind::ScrollRight => {
                let by: isize = if matches!(m.kind, MouseEventKind::ScrollUp | MouseEventKind::ScrollLeft) { -1 } else { 1 };
                let sideways = matches!(m.kind, MouseEventKind::ScrollLeft | MouseEventKind::ScrollRight) || m.modifiers.contains(KeyModifiers::SHIFT);
                match found.map(|f| f.1) {
                    Some(Hit::Volume) => self.volume(self.st.volume - by as i64 * 5),
                    Some(Hit::Seek) if self.current().is_some() => self.seek((self.time - by as f64 * 5.0).clamp(0.0, self.dur)),
                    Some(Hit::Card(row, _) | Hit::Shelf(row, _)) if sideways => self.scroll_shelf(row, by),
                    _ if sideways => return false,
                    _ => self.wheel(by),
                }
            }
            _ => return false,
        }
        true
    }

    fn show_record(&mut self, on: bool) {
        self.st.record = on;
        self.go(View::Playing);
        self.save();
    }

    /// Scroll the page; the selection comes along only when it would leave the screen.
    fn wheel(&mut self, by: isize) {
        let within = |top: usize, len: usize, fit: usize, at: usize| at.clamp(top, (top + fit.max(1) - 1).max(top)).min(len.saturating_sub(1));
        match self.face() {
            Face::Shelves => {
                let (len, fit) = (self.shelves().len(), self.home_fit.0);
                self.home_top = self.home_top.saturating_add_signed(by).min(len.saturating_sub(fit));
                self.home_at.0 = within(self.home_top, len, fit, self.home_at.0);
                self.keep_card();
            }
            Face::Player => {}
            face => {
                let folders = face == Face::Folders;
                let len = if folders { self.folders().len() } else { self.tracks().len() };
                self.top = self.top.saturating_add_signed(by * 3).min(len.saturating_sub(self.page));
                let at = within(self.top, len, self.page, if folders { self.folder } else { self.sel });
                *(if folders { &mut self.folder } else { &mut self.sel }) = at;
            }
        }
    }

    fn scroll_shelf(&mut self, row: usize, by: isize) {
        let fit = self.home_fit.1;
        let Some(s) = self.shelves().get_mut(row) else { return };
        s.from = s.from.saturating_add_signed(by).min(s.cards.len().saturating_sub(fit));
        let from = s.from;
        let col = if self.home_at.0 == row { self.home_at.1 } else { 0 };
        self.home_at = (row, col.clamp(from, from + fit.max(1) - 1));
        self.keep_card();
    }

    /// The selected card must exist in its shelf.
    fn keep_card(&mut self) {
        let row = self.home_at.0;
        let last = self.shelves().get(row).map_or(0, |s| s.cards.len().saturating_sub(1));
        self.home_at.1 = self.home_at.1.min(last);
    }

    /// Returns whether the screen has to be redrawn.
    fn handle(&mut self, m: Msg) -> bool {
        match m {
            Msg::Term(Event::Key(k)) if k.kind != KeyEventKind::Release => self.key(k.code, k.modifiers.contains(KeyModifiers::CONTROL)),
            Msg::Term(Event::Paste(s)) if self.typing => self.query.extend(s.trim().chars().map(|c| if c.is_control() { ' ' } else { c })),
            Msg::Term(Event::Mouse(m)) => return self.mouse(m),
            Msg::Term(e) => return matches!(e, Event::Resize(..)),
            Msg::Sound(e) => return self.sound(e),
            Msg::Ready(key, r) => {
                self.ready(key, r);
                self.time_lyrics();
            }
            Msg::Search(q, r) if q == self.asked => {
                self.searching = false;
                (self.sel, self.top) = (0, 0);
                match r {
                    Ok(r) => {
                        if r.is_empty() {
                            self.say(tr("Sonuç yok", "Nothing found"));
                        }
                        self.results = r;
                    }
                    Err(e) => self.say(format!("{}: {e}", tr("Arama başarısız", "Search failed"))),
                }
            }
            Msg::Search(..) => {}
            Msg::Radio(id, r) => {
                // Only if the queue still ends the way it did when the radio was asked for.
                if let Ok(r) = r
                    && self.q.iter().rev().find(|i| !i.t.local()).is_some_and(|i| i.t.id == id)
                {
                    self.st.add(&r);
                    let have: HashSet<String> = self.q.iter().map(|i| i.t.id.clone()).collect();
                    self.q.extend(r.into_iter().filter(|t| !have.contains(&t.id)).map(|t| Item { t, auto: true }));
                    self.prefetch();
                }
            }
            Msg::Home(Ok(s), first) => {
                if first {
                    self.home.clear();
                }
                self.home.extend(s);
                self.keep_card();
            }
            Msg::Home(Err(e), _) => self.say(format!("{}: {e}", tr("YouTube Music'e ulaşılamadı", "Could not reach YouTube Music"))),
            // Asked for twice, or no longer wanted.
            Msg::Page(id, _) if self.opening.as_ref() != Some(&id) => return false,
            Msg::Page(_, r) => match r {
                Ok(p) => {
                    (self.toast, self.opening) = (None, None);
                    self.push(p);
                }
                Err(e) => self.say(format!("{}: {e}", tr("Açılamadı", "Could not open"))),
            },
            Msg::Lyrics(id, l, shown) => {
                if self.current().is_some_and(|t| t.id == id) {
                    (self.japanese, self.lyrics) = (romaji::is_japanese(&l), l);
                    self.lyrics_no += 1;
                    // The key may have been pressed while these were on their way.
                    let late = self.japanese && shown.romaji != self.st.romaji;
                    (self.cues, self.latin, self.other) = (shown.cues, shown.latin, None);
                    if late {
                        self.write_again();
                    }
                    self.timing &= self.lyrics.unheard();
                    self.time_lyrics();
                }
            }
            Msg::Letters(no, shown) => {
                if self.lyrics_no == no && shown.romaji == self.st.romaji {
                    self.swap(shown);
                } else if self.lyrics_no == no {
                    self.other = Some(shown);
                }
            }
            Msg::Cover(k, r) => _ = self.covers.insert(k, r.ok().map(Arc::new)),
            Msg::LoggedIn(r) => {
                match r {
                    Ok(()) => self.logged_in = true,
                    Err(e) => self.say(format!("{}: {e}", tr("Google oturumu açılamadı", "Could not sign in"))),
                }
                self.fetch_home();
                self.sync();
            }
            Msg::Connected(r) => {
                self.connecting = false;
                match r {
                    Ok((browser, name)) => {
                        if self.st.account.as_ref().is_some_and(|a| *a != name) {
                            self.st.part();
                        }
                        (self.st.browser, self.st.account) = (Some(browser), Some(name));
                        (self.logged_in, self.folder) = (true, 0);
                        self.save();
                        self.fetch_home();
                        self.sync();
                    }
                    Err(e) => {
                        self.say(format!("{}: {e}", tr("Bağlanılamadı", "Could not connect")));
                        // The place to sign in; after that the same button works.
                        let _ = std::process::Command::new("xdg-open").arg("https://music.youtube.com").stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn();
                    }
                }
            }
            Msg::Account(r) => {
                self.syncing = false;
                let before = self.synced.replace((Instant::now(), r.is_ok()));
                match *r {
                    // Somebody else signed in to that browser: these likes are not theirs.
                    Ok(a) if self.st.account.as_ref().is_some_and(|n| *n != a.name) => {
                        (self.logged_in, self.synced, self.folder) = (false, None, 0);
                        self.playlists.clear();
                        self.say(format!("{} {}. {}", tr("Tarayıcıdaki hesap değişmiş:", "The browser has another account now:"), a.name, tr("Kitaplık'tan yeniden bağlan", "Connect again in the library")));
                    }
                    Ok(a) => {
                        self.fresh.retain(|f| f.2.elapsed().as_secs() < 300);
                        let sure: Vec<_> = a.unlisted.into_iter().filter(|u| self.fresh.iter().all(|f| f.0 != *u)).map(|u| (u, true)).chain(self.fresh.iter().map(|f| (f.0.clone(), f.1))).collect();
                        self.st.merge_likes(&a.likes, &sure);
                        self.st.merge_history(&a.history, net::now());
                        self.playlists = a.playlists;
                        self.st.account = Some(a.name);
                        self.folder = self.folder.min(self.folders().len() - 1);
                        if before.is_none_or(|b| !b.1) {
                            self.say(format!("{}: {} ♥, {} {}", tr("Eşitlendi", "Synced"), self.st.liked.len(), self.playlists.len(), tr("liste", "playlists")));
                        }
                        self.save();
                        self.send_likes();
                        self.tell();
                    }
                    // It is tried again every minute; once is enough to say so.
                    Err(e) if before.is_none_or(|b| b.1) => self.say(format!("{}: {e}", tr("Eşitlenemedi", "Could not sync"))),
                    Err(_) => {}
                }
            }
            Msg::Liked(id, on, r) => match r {
                Ok(()) => {
                    if on { self.st.remote_likes.insert(id.clone()) } else { self.st.remote_likes.remove(&id) };
                    self.fresh.retain(|f| f.0 != id);
                    self.fresh.push((id, on, Instant::now()));
                    self.unsaved.get_or_insert_with(Instant::now);
                }
                Err(_) => self.say(tr("YouTube'a ulaşılamadı; beğeni burada duruyor, sonra gönderilecek", "Could not reach YouTube; the like is kept here and sent later")),
            },
            Msg::Told(Some(id)) => {
                if let Some(p) = self.st.plays.iter_mut().find(|p| p.owed && p.id == id) {
                    p.owed = false;
                }
                self.unsaved.get_or_insert_with(Instant::now);
            }
            Msg::Told(None) => self.telling = false,
        }
        true
    }
}

/// Loudness of `n` equal parts of a song of `dur` seconds, from its quietest to its loudest part.
/// `levels`: decibels of every band, one set per `step` seconds.
fn wave(levels: &[[f32; ear::BANDS]], step: f64, dur: f64, n: usize) -> Vec<f32> {
    let at = |i: usize| ((i as f64 / n as f64 * dur / step.max(0.001)) as usize).min(levels.len());
    let loud = |l: &[f32; ear::BANDS]| l.iter().map(|db| 10f32.powf(db / 20.0)).sum::<f32>();
    let parts: Vec<f32> = (0..n).map(|i| &levels[at(i)..at(i + 1).max(at(i))]).map(|p| p.iter().map(loud).sum::<f32>() / p.len().max(1) as f32).collect();
    let most = parts.iter().copied().fold(1e-6, f32::max);
    // Most songs are loud all the time: only the difference tells verse from chorus.
    let mut heard: Vec<f32> = parts.iter().copied().filter(|p| *p > 0.0).collect();
    heard.sort_by(f32::total_cmp);
    let least = heard.get(heard.len() / 12).map_or(0.0, |l| l * 0.9);
    parts.into_iter().map(|p| ((p - least) / (most - least)).clamp(0.0, 1.0)).collect()
}

// ---------- Start ----------

fn load(dir: &Path) -> Result<State> {
    let path = dir.join("durum.json");
    match std::fs::read(&path) {
        // Better to stop than to start empty and overwrite likes and history.
        Ok(b) => serde_json::from_slice(&b).with_context(|| format!("{} {}", path.display(), tr("okunamadı; düzelt ya da başka yere taşı", "cannot be read; repair it or move it away"))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(State::default()),
        Err(e) => Err(e).with_context(|| path.display().to_string()),
    }
}

fn save(dir: &Path, st: &State) -> Result<()> {
    let tmp = dir.join("durum.json.tmp");
    std::fs::write(&tmp, serde_json::to_vec(st)?)?;
    std::fs::rename(tmp, dir.join("durum.json"))?;
    Ok(())
}

fn login(mut st: State, dir: &Path, home: &Path, arg: Option<String>) -> Result<()> {
    let specs = arg.map_or_else(|| cookies::browsers(home), |a| vec![a]);
    println!("{}", tr("Tarayıcı oturumu okunuyor…", "Reading the browser's session…"));
    let (browser, name) = net::connect(home, &specs).with_context(|| tr("Giriş yapılamadı. Tarayıcıda music.youtube.com oturumun açık olmalı. Belli bir tarayıcı için: ezgi giris firefox", "Could not sign in. You must be signed in to music.youtube.com in the browser. For a certain browser: ezgi login firefox"))?;
    if st.account.as_ref().is_some_and(|a| *a != name) {
        st.part();
    }
    (st.browser, st.account) = (Some(browser), Some(name.clone()));
    save(dir, &st)?;
    println!("{}: {name}", tr("Giriş tamam", "Signed in as"));
    Ok(())
}

/// Standard output passes on every kilobyte; this one waits for the whole picture.
type Screen = ratatui::Terminal<screen::Thrifty<std::io::BufWriter<std::io::Stdout>>>;

fn run(mut term: Screen, app: &mut App, rx: &Receiver<Msg>) -> Result<()> {
    let mut dirty = true;
    let mut drawn = Instant::now();
    let mut ground = None;
    while !app.quit {
        if app.toast.as_ref().is_some_and(|t| t.1.elapsed().as_secs() >= 5) {
            app.toast = None;
            dirty = true;
        }
        if app.unsaved.is_some_and(|t| t.elapsed().as_secs() >= 2) {
            app.unsaved = None;
            app.save();
        }
        if app.sync_due() {
            app.sync();
        }
        let moving = app.on_stage() && !app.paused && !app.loading && app.current().is_some();
        if std::mem::take(&mut dirty) {
            // The terminal shows the whole picture at once, never half of one.
            execute!(std::io::stdout(), BeginSynchronizedUpdate)?;
            term.draw(|f| ui::draw(f, app))?;
            // The rim of the window, where no letter fits, belongs to the terminal: same colour.
            let now = app.stage.inks().ground;
            if ground.replace(now) != Some(now)
                && let Color::Rgb(r, g, b) = now
            {
                execute!(std::io::stdout(), Print(format!("\x1b]11;rgb:{r:02x}/{g:02x}/{b:02x}\x1b\\")))?;
            }
            execute!(std::io::stdout(), EndSynchronizedUpdate)?;
            drawn = Instant::now();
        }
        // The stage says when it changes next; everything else waits for something to happen.
        let frame = app.stage.pause;
        let wait = if moving { frame.saturating_sub(drawn.elapsed()) } else { Duration::from_secs(1) };
        if let Ok(m) = rx.recv_timeout(wait) {
            dirty = app.handle(m);
            while let Ok(m) = rx.try_recv() {
                dirty |= app.handle(m);
            }
        }
        dirty |= moving && drawn.elapsed() >= frame;
    }
    app.save();
    Ok(())
}

/// Ask the terminal who it is: octants are new, and one that lacks them shows boxes.
fn octants() -> Option<bool> {
    use rustix::event::{PollFd, PollFlags, poll};
    use std::io::{Read, Write};
    // Every terminal answers the second question, so there is no waiting for the first.
    let mut out = std::io::stdout();
    out.write_all(b"\x1b[>q\x1b[c").and_then(|()| out.flush()).ok()?;
    let mut input = std::fs::File::open("/dev/tty").ok()?;
    let mut got = vec![];
    let until = Instant::now() + Duration::from_millis(400);
    while !got.windows(3).any(|w| w == b"\x1b[?") || got.last() != Some(&b'c') {
        let left = until.checked_duration_since(Instant::now())?;
        let nap = rustix::time::Timespec { tv_sec: 0, tv_nsec: left.subsec_nanos() as _ };
        if poll(&mut [PollFd::new(&input, PollFlags::IN)], Some(&nap)).ok()? == 0 {
            return None;
        }
        let mut b = [0; 256];
        let n = input.read(&mut b).ok()?;
        got.extend(&b[..n]);
    }
    Some(draws_octants(&String::from_utf8_lossy(&got)))
}

fn draws_octants(answer: &str) -> bool {
    [("foot(", 1, 22), ("kitty(", 0, 40), ("ghostty ", 1, 2)].iter().any(|(name, major, minor)| {
        let Some((_, v)) = answer.split_once(name) else { return false };
        let mut v = v.split(|c: char| !c.is_ascii_digit()).map(|n| n.parse::<u32>().unwrap_or(0));
        (v.next().unwrap_or(0), v.next().unwrap_or(0)) >= (*major, *minor)
    })
}

fn main() -> Result<()> {
    TURKISH.store(speaks_turkish(None), Ordering::Relaxed);
    let mut args = std::env::args().skip(1).peekable();
    // Works while another copy is playing.
    if args.peek().is_some_and(|a| a == "--version" || a == "-V") {
        println!("ezgi {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    let home = PathBuf::from(std::env::var("HOME").context(tr("HOME tanımlı değil", "HOME is not set"))?);
    let data = std::env::var("XDG_DATA_HOME").map_or(home.join(".local/share"), PathBuf::from);
    let dir = data.join("ezgi");
    std::fs::create_dir_all(&dir)?;
    // Two copies would overwrite each other's settings and history.
    let lock = std::fs::File::create(dir.join("kilit"))?;
    if lock.try_lock().is_err() {
        bail!("{}", tr("ezgi zaten açık", "ezgi is already running"));
    }
    let mut st = load(&dir)?;
    TURKISH.store(speaks_turkish(st.lang.as_deref()), Ordering::Relaxed);
    match args.next().as_deref() {
        None => {}
        Some("giris" | "login") => return login(st, &dir, &home, args.next()),
        Some("cikis" | "logout") => {
            st.part();
            save(&dir, &st)?;
            println!("{}", tr("Google bağlantısı kaldırıldı. Beğenilerin ve geçmişin bu bilgisayarda duruyor.", "Signed out. Your likes and history stay on this computer."));
            return Ok(());
        }
        Some("dil" | "lang") => {
            st.lang = args.next();
            return save(&dir, &st);
        }
        Some(_) => {
            println!("{}", tr("ezgi                    müzik çaları aç\nezgi giris [tarayıcı]   tarayıcıdaki YouTube oturumunu kullan\nezgi cikis              Google bağlantısını kaldır\nezgi dil en|tr          arayüz dilini seç", "ezgi                    open the player\nezgi login [browser]    use the YouTube session of your browser\nezgi logout             forget it\nezgi lang en|tr         language of the interface"));
            return Ok(());
        }
    }
    let (tx, rx) = channel();
    let mut app = App::new(st, dir, &home, tx.clone())?;
    ratatui::init();
    let term = Screen::new(screen::Thrifty::new(std::io::BufWriter::with_capacity(1 << 18, std::io::stdout())))?;
    app.octants = octants().unwrap_or(false);
    execute!(std::io::stdout(), EnableMouseCapture, EnableBracketedPaste)?;
    // ratatui restores the screen after a crash, but not the mouse.
    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |i| {
        let _ = execute!(std::io::stdout(), OLD_GROUND, DisableMouseCapture, DisableBracketedPaste);
        hook(i);
    }));
    std::thread::spawn(move || {
        while let Ok(e) = event::read() {
            if tx.send(Msg::Term(e)).is_err() {
                return;
            }
        }
    });
    let r = run(term, &mut app, &rx);
    let _ = execute!(std::io::stdout(), OLD_GROUND, DisableMouseCapture, DisableBracketedPaste);
    ratatui::restore();
    r
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_wave_is_as_long_as_the_song_not_as_what_was_heard() {

        // Ten seconds of twenty heard: quiet, then loud.
        let levels: Vec<_> = (0..100).map(|i| [if i < 50 { -40.0 } else { -20.0 }; crate::ear::BANDS]).collect();
        let w = wave(&levels, 0.1, 20.0, 4);
        assert!(w[0] < 0.05 && w[1] == 1.0 && w[2] == 0.0 && w[3] == 0.0, "{w:?}");
        assert_eq!(wave(&[], 0.0, 0.0, 3), [0.0; 3]);
        assert!(wave(&levels, 0.1, 5.0, 0).is_empty());
    }

    use super::*;

    fn song(id: &str) -> Track {
        Track { id: id.into(), title: format!("Şarkı {id}"), artist: "Biri".into(), ..Default::default() }
    }

    /// Three songs without a length, the first one playing. Nothing reaches the network: the ids
    /// are files that do not exist.
    fn app(dir: &str) -> (App, Receiver<Msg>) {
        let dir = std::env::temp_dir().join(format!("ezgi-{}-{dir}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (tx, rx) = channel();
        let mut a = App::bare(State::default(), dir, vec![], tx).unwrap();
        a.play_list(["/yok/1", "/yok/2", "/yok/3"].map(song).into(), 0);
        (a, rx)
    }

    fn time(key: u64, t: f64) -> Msg {
        Msg::Sound(sound::Event::Time { key, t, playing: true })
    }

    #[test]
    fn every_song_heard_is_in_the_history() {
        let (mut a, _rx) = app("gecmis");
        a.save(); // forgets songs that were not played yet
        a.dur = 200.0;
        a.handle(time(a.key, 40.0));
        assert_eq!(a.st.history().iter().map(|t| t.id.as_str()).collect::<Vec<_>>(), ["/yok/1"]);
        std::fs::remove_dir_all(&a.dir).unwrap();
    }

    #[test]
    fn the_next_song_knows_its_length() {
        let (mut a, _rx) = app("sure");
        let u = a.upcoming.as_mut().unwrap();
        u.secs = 180.0;
        let key = u.key;
        a.handle(time(key, 0.1));
        assert_eq!((a.pos, a.dur, a.current().unwrap().secs), (Some(1), 180.0, 180));
        std::fs::remove_dir_all(&a.dir).unwrap();
    }

    #[test]
    fn news_about_a_song_that_was_left_changes_nothing() {
        let (mut a, _rx) = app("eski");
        let old = a.key;
        a.step(1);
        assert!(!a.handle(Msg::Sound(sound::Event::Ended(old))) && !a.handle(Msg::Sound(sound::Event::Failed(old, String::new()))));
        assert_eq!(a.pos, Some(1));
        // After the last one nothing is waited for any more.
        a.step(1);
        let last = a.key;
        a.step(1);
        assert!(a.pos.is_none() && !a.loading && a.key != last);
        std::fs::remove_dir_all(&a.dir).unwrap();
    }

    #[test]
    fn stops_when_nothing_can_be_played() {
        let (mut a, _rx) = app("bozuk");
        for _ in 0..6 {
            let key = a.key;
            a.handle(Msg::Ready(key, Err(anyhow::anyhow!("yok"))));
        }
        assert!(a.dead && a.paused && !a.loading && a.pos == Some(2));
        a.key(KeyCode::Char(' '), false);
        assert!(a.loading && !a.paused);
        std::fs::remove_dir_all(&a.dir).unwrap();
    }

    #[test]
    fn japanese_lyrics_can_be_had_in_latin_letters() {
        use ratatui::{Terminal, backend::TestBackend};
        let (mut a, rx) = app("romaji");
        let id = a.current().unwrap().id.clone();
        let sung = |text: &str, at: f64| Lyrics { lines: vec![lyrics::Line { at, end: Some(at + 4.0), text: text.into(), words: if at < 0.0 { vec![] } else { vec![(at, text.into())] } }], checked: true, ..Default::default() };
        let give = |a: &mut App, l: Lyrics| {
            let shown = Shown::new(&l, a.st.romaji);
            a.handle(Msg::Lyrics(id.clone(), l, shown));
        };
        let seen = |a: &mut App| {
            let mut term = Terminal::new(TestBackend::new(200, 30)).unwrap();
            term.draw(|f| ui::draw(f, a)).unwrap();
            term.backend().buffer().content.iter().map(|c| c.symbol()).collect::<String>()
        };
        let wait = |a: &mut App| loop {
            let m = rx.recv_timeout(Duration::from_secs(20)).unwrap();
            if matches!(m, Msg::Letters(..)) {
                a.handle(m);
                break;
            }
        };
        // No such thing for other songs: the key does nothing and is not offered.
        give(&mut a, sung("senin gözlerin", 1.0));
        a.key(KeyCode::Char('r'), false);
        assert!(!a.st.romaji && a.latin.is_none() && !seen(&mut a).contains("romaji"));

        give(&mut a, sung("二人だけの空が", 1.0));
        assert!(a.latin.is_none() && seen(&mut a).contains("romaji"));
        a.key(KeyCode::Char('r'), false);
        wait(&mut a);
        assert_eq!(a.latin.as_ref().unwrap().lines[0].text, "futari dake no sora ga");
        assert_eq!(a.lyrics.lines[0].text, "二人だけの空が", "what is kept stays Japanese");
        // Both are there now: no more waiting, however often it is pressed.
        for _ in 0..5 {
            a.key(KeyCode::Char('r'), false);
            assert_eq!(a.latin.is_some(), a.st.romaji);
        }
        a.key(KeyCode::Char('r'), false);
        // Pressed again before the letters are ready.
        a.st.romaji = false;
        give(&mut a, sung("二人だけの空が", 1.0));
        a.key(KeyCode::Char('r'), false);
        a.key(KeyCode::Char('r'), false);
        wait(&mut a);
        assert!(a.latin.is_none() && a.other.is_some());
        a.key(KeyCode::Char('r'), false);
        assert!(a.latin.is_some());
        // The next song comes that way at once, and words without times can be read too.
        a.view = View::Playing;
        give(&mut a, sung("夜に駆けるように", -1.0));
        assert!(a.latin.is_some() && seen(&mut a).contains("yoru ni kakeru"));
        // Letters that were asked for before the lyrics changed come too late.
        a.key(KeyCode::Char('r'), false);
        give(&mut a, sung("senin gözlerin", 1.0));
        wait(&mut a);
        assert!(!a.japanese && a.latin.is_none() && !a.cues.is_empty());
        std::fs::remove_dir_all(&a.dir).unwrap();
    }

    #[test]
    fn a_broken_line_does_not_start_the_song_over() {
        let (mut a, _rx) = app("hat");
        a.handle(time(a.key, 90.0));
        a.handle(Msg::Sound(sound::Event::Failed(a.key, "ağ".into())));
        assert_eq!((a.pos, a.resume.round()), (Some(0), 90.0));
        std::fs::remove_dir_all(&a.dir).unwrap();
    }

    #[test]
    fn a_search_ends_even_if_something_else_is_typed() {
        let (mut a, _rx) = app("ara");
        (a.asked, a.query, a.searching, a.results) = ("bir".into(), "bir iki".into(), true, vec![song("/x")]);
        a.handle(Msg::Search("bir".into(), Ok(vec![])));
        assert!(!a.searching && a.results.is_empty());
        std::fs::remove_dir_all(&a.dir).unwrap();
    }

    #[test]
    fn the_switch_has_the_lyrics_left_and_the_record_right() {
        use ratatui::{Terminal, backend::TestBackend};
        let (mut a, _rx) = app("salter");
        let untimed = lyrics::Line { at: -1.0, text: "söz".into(), ..Default::default() };
        a.lyrics = Lyrics { lines: vec![untimed], ..Default::default() };
        let mut term = Terminal::new(TestBackend::new(120, 30)).unwrap();
        term.draw(|f| ui::draw(f, &mut a)).unwrap();
        let side = |a: &App, on: bool| a.hits.iter().find(|h| h.1 == Hit::Record(on)).unwrap().0;
        assert_eq!(side(&a, false).right(), side(&a, true).x);
        // From another page, a side opens what is written on it; the record needs no times.
        let at = side(&a, true);
        a.mouse(MouseEvent { kind: MouseEventKind::Down(MouseButton::Left), column: at.x + 1, row: at.y + 1, modifiers: KeyModifiers::NONE });
        assert!(a.view == View::Playing && a.st.record && a.on_stage());
        a.key(KeyCode::Char('s'), false);
        assert!(!a.st.record && !a.on_stage());
        a.key(KeyCode::Char('s'), false);
        a.go(View::Home);
        a.key(KeyCode::Char('s'), false);
        assert!(a.view == View::Playing && !a.st.record);
        std::fs::remove_dir_all(&a.dir).unwrap();
    }

    #[test]
    fn the_pages_leave_room_for_the_song() {
        use ratatui::{Terminal, backend::TestBackend};
        let (mut a, _rx) = app("sekme");
        for w in 80..=220 {
            let mut term = Terminal::new(TestBackend::new(w, 30)).unwrap();
            for view in VIEWS {
                a.view = view;
                term.draw(|f| ui::draw(f, &mut a)).unwrap();
                let song = a.hits.iter().find(|h| h.1 == Hit::Seek).unwrap().0;
                assert!(song.width >= 20, "{w}: {song}");
                let tabs = a.hits.iter().filter(|h| matches!(h.1, Hit::View(_))).count();
                assert_eq!(tabs, if w >= 82 { 5 } else { 0 }, "{w}");
            }
        }
        std::fs::remove_dir_all(&a.dir).unwrap();
    }

    #[test]
    fn a_page_opens_once() {
        let (mut a, _rx) = app("sayfa");
        a.opening = Some("VLx".into());
        for _ in 0..2 {
            a.handle(Msg::Page("VLx".into(), Ok(Page::Songs("x".into(), vec![]))));
        }
        assert_eq!(a.pages.len(), 1);
        std::fs::remove_dir_all(&a.dir).unwrap();
    }

    #[test]
    fn every_view_draws_in_any_window() {
        use ratatui::{Terminal, backend::TestBackend};
        let (mut a, _rx) = app("boy");
        a.home = vec![Shelf { title: "Raf".into(), cards: (0..9).map(|i| Card::Song(song(&format!("/yok/{i}")))).collect(), from: 0 }];
        a.results = a.q.iter().map(|i| i.t.clone()).collect();
        for (w, h) in (1..12).flat_map(|w| (1..12).map(move |h| (w, h))).chain([(1, 60), (30, 1), (30, 2), (30, 3), (69, 16), (70, 21), (200, 3), (200, 4), (180, 45)]) {
            let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
            for view in VIEWS {
                for (full, record) in [(false, false), (true, false), (false, true)] {
                    (a.view, a.full, a.st.record) = (view, full, record);
                    term.draw(|f| ui::draw(f, &mut a)).unwrap();
                }
            }
        }
        std::fs::remove_dir_all(&a.dir).unwrap();
    }

    /// Time for a whole window: cargo test --profile quick window -- --ignored --nocapture
    #[test]
    #[ignore]
    fn window_speed() {
        use ratatui::backend::Backend;
        use ratatui::{Terminal, backend::TestBackend, buffer::Buffer};
        let (mut a, _rx) = app("hiz");
        a.view = View::Playing;
        (a.loading, a.dur) = (false, 200.0);
        a.q[0].t.art = "x".into();
        let cover = Arc::new(RgbImage::from_fn(128, 128, |x, y| image::Rgb([x as u8, y as u8, 90])));
        a.covers.insert(("x".into(), 128), Some(cover));
        *a.heard.lock().unwrap() = (0.023, (0..8600).map(|i| [-20.0 - (i % 9) as f32; ear::BANDS]).collect(), Some(Feel { kind: feel::Kind::Dance, bpm: Some(113.0) }));
        let words = "never gonna give you up|seni çok seviyorum|güneş parlıyor|yağmur yağıyor|gece yıldızlar|ben sana ne yaptım söyle|hey sen|kar yağıyor|ateşler yandı|deniz dalgalı";
        let lines = words.split('|').enumerate().map(|(n, l)| {
            let at = 1.0 + n as f64 * 3.0;
            lyrics::Line { at, end: Some(at + 2.5), text: l.into(), words: l.split(' ').enumerate().map(|(i, w)| (at + i as f64 * 0.4, w.into())).collect() }
        });
        a.lyrics = Lyrics { lines: lines.collect(), lang: "tr".into(), ..Default::default() };
        a.cues = stage::cues(&a.lyrics);
        let mut term = Terminal::new(TestBackend::new(180, 45)).unwrap();
        for (name, full, record) in [("whole", false, false), ("lyrics only", true, false), ("record", false, true)] {
            (a.full, a.st.record) = (full, record);
            let (mut old, mut draw, mut diff, mut write, mut out) = (Buffer::empty(Rect::new(0, 0, 180, 45)), 0.0, 0.0, 0.0, vec![]);
            let n = 1000;
            for i in 0..n {
                (a.time, a.time_at) = (i as f64 / 30.0, Instant::now());
                let from = Instant::now();
                let mut new = Buffer::empty(old.area);
                term.draw(|f| {
                    ui::draw(f, &mut a);
                    draw += from.elapsed().as_secs_f64();
                    new.clone_from(f.buffer_mut());
                }).unwrap();
                let from = Instant::now();
                let d = old.diff(&new);
                diff += from.elapsed().as_secs_f64();
                let from = Instant::now();
                screen::Thrifty::new(&mut out).draw(d.into_iter()).unwrap();
                write += from.elapsed().as_secs_f64();
                old = new;
            }
            let ms = |t: f64| t * 1000.0 / n as f64;
            println!("{name:12} draw {:.2} ms, diff {:.2} ms, write {:.2} ms, {} KB", ms(draw), ms(diff), ms(write), out.len() / n / 1024);
        }
    }

    #[test]
    fn a_song_moves_as_it_sounds_until_told_otherwise() {
        use feel::Kind;
        let (mut a, _rx) = app("hava");
        assert_eq!(a.feel(), (Feel::default(), false));
        a.heard.lock().unwrap().2 = Some(Feel { kind: Kind::Dance, bpm: Some(120.0) });
        assert_eq!(a.feel(), (Feel { kind: Kind::Dance, bpm: Some(120.0) }, false));
        for k in feel::KINDS {
            a.key(KeyCode::Char('e'), false);
            assert_eq!(a.feel(), (Feel { kind: k, bpm: Some(120.0) }, true));
        }
        a.key(KeyCode::Char('e'), false);
        assert!(a.feel().0.kind == Kind::Dance && !a.feel().1 && a.st.feels.is_empty());
        std::fs::remove_dir_all(&a.dir).unwrap();
    }

    #[test]
    fn knows_terminals_with_octants() {
        assert!(super::draws_octants("\x1bP>|foot(1.28.0)\x1b\\\x1b[?62c"));
        assert!(!super::draws_octants("\x1bP>|foot(1.16.2)\x1b\\") && !super::draws_octants("\x1b[?62c"));
    }
}
