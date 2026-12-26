//! ezgi: YouTube Music in the terminal, with lyrics that move.
mod cookies;
mod ear;
mod icons;
mod lyrics;
mod net;
mod sound;
mod stage;
mod state;
mod ui;

use anyhow::{Context, Result, bail};
use image::RgbImage;
use lyrics::Lyrics;
use net::{Card, Page, Shelf};
use ratatui::crossterm::event::{self, DisableMouseCapture, EnableMouseCapture, Event, KeyCode, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::crossterm::execute;
use ratatui::crossterm::terminal::{BeginSynchronizedUpdate, EndSynchronizedUpdate};
use ratatui::layout::{Position, Rect};
use sound::{Input, Player, Song};
use state::{Play, State, Track};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

static TURKISH: OnceLock<bool> = OnceLock::new();

/// Text in the language of the computer or the one chosen: Turkish, or English for the rest.
pub fn tr(turkish: &'static str, english: &'static str) -> &'static str {
    if TURKISH.get().copied().unwrap_or(false) { turkish } else { english }
}

fn speaks_turkish(chosen: Option<&str>) -> bool {
    let system = || ["LC_ALL", "LC_MESSAGES", "LANG"].iter().filter_map(|v| std::env::var(v).ok()).find(|v| !v.is_empty());
    chosen.map(String::from).or_else(system).is_some_and(|l| l.starts_with("tr"))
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
    Page(View, Result<Page>),
    Lyrics(String, Lyrics, Vec<stage::Cue>),
    Cover((String, u32), Result<RgbImage>),
    LoggedIn(Result<()>),
    Account(Box<Result<net::Account>>),
    Liked(String, bool, Result<()>),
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
    /// A lyric line: jump to when it is sung.
    Time(f64),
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
    /// Number of the current playback, and number and id of the one to follow it.
    key: u64,
    upcoming: Option<(u64, String)>,
    last_key: u64,
    songs: HashMap<String, Song>,
    /// The song's band levels, filled from the front while it is still being fetched.
    heard: Heard,

    pub home: Vec<Shelf>,
    /// Pages opened on top of the view, each with where the cursor was before.
    pages: Vec<(Page, Place)>,
    pub home_at: (usize, usize),

    pub query: String,
    pub typing: bool,
    pub results: Vec<Track>,
    pub searching: bool,

    pub local: Vec<Track>,
    pub playlists: Vec<(String, String)>,
    pub folder: usize,
    pub sel: usize,

    pub lyrics: Lyrics,
    pub cues: Vec<stage::Cue>,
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
    /// Nothing but the lyrics.
    pub full: bool,
    pub logged_in: bool,
    synced: bool,
    /// The terminal draws 2 by 4 dots in a cell.
    octants: bool,
    quit: bool,
}

type Heard = Arc<Mutex<(f64, Vec<[f32; ear::BANDS]>)>>;

impl App {
    fn new(st: State, dir: PathBuf, home: &Path, tx: Sender<Msg>) -> Result<Self> {
        let mut local = vec![];
        net::local(&home.join("Music"), &mut local);
        let player = Player::new(tx.clone(), st.volume)?;
        let mut a = App {
            st, dir, player, tx, local,
            view: View::Home, q: vec![], pos: None, time: 0.0, dur: 0.0, paused: false, loading: false, counted: false, failures: 0, retried: None,
            key: 0, upcoming: None, last_key: 0, songs: HashMap::new(), heard: Heard::default(), home: vec![], pages: vec![], home_at: (0, 0),
            query: String::new(), typing: false, results: vec![], searching: false, playlists: vec![], folder: 0, sel: 0,
            lyrics: Lyrics::default(), cues: vec![], timing: false, stage: Default::default(), time_at: Instant::now(), hits: vec![], last_click: None, drag: None, scrub: None,
            top: 0, page: 1, home_top: 0, home_fit: (1, 1), covers: HashMap::new(), toast: None, full: false, logged_in: false, synced: false, octants: false, quit: false,
        };
        a.st.add(&a.local);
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
            let mut first = true;
            let r = net::home(|s| _ = tx.send(Msg::Home(Ok(s), std::mem::take(&mut first))));
            if let Err(e) = r {
                let _ = tx.send(Msg::Home(Err(e), first));
            }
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

    /// Words without times are read from the list; they come on stage once the ear has timed them.
    pub fn on_stage(&self) -> bool {
        self.view == View::Playing && !self.st.list_lyrics && self.lyrics.to_read().is_none()
    }

    /// Band levels at this second of the song, if that part was heard already.
    pub fn levels(&self, t: f64) -> Option<[f32; ear::BANDS]> {
        let h = self.heard.lock().unwrap();
        h.1.get((t / h.0.max(0.001)) as usize).copied()
    }

    /// How loud each of `n` equal parts of the song is, 0 to 1; 0 as well if it was not heard yet.
    pub fn wave(&self, n: usize) -> Vec<f32> {
        let h = self.heard.lock().unwrap();
        wave(&h.1, h.0, self.dur, n)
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
        if at >= self.q.len() {
            self.pos = None;
            self.player.stop();
            return;
        }
        self.upcoming = None;
        self.player.stop();
        self.last_key += 1;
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
        self.lyrics = Lyrics::default();
        self.cues.clear();
        self.heard = Heard::default();
        if let Some(s) = self.songs.get(&t.id).cloned() {
            self.listen(&s);
        }
        if t.secs > 0 && !t.local() {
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
        if next == self.upcoming.as_ref().map(|u| u.1.clone()) {
            return;
        }
        self.player.next(None);
        self.upcoming = next.map(|id| {
            self.last_key += 1;
            self.prepare(self.last_key, id.clone());
            (self.last_key, id)
        });
    }

    fn ready(&mut self, key: u64, r: Result<(Song, Input)>) {
        if key == self.key {
            match r {
                Ok((song, input)) => {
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
        } else if let Some((_, id)) = self.upcoming.clone().filter(|u| u.0 == key) {
            // If it failed it is tried again when its turn comes.
            if let Ok((song, input)) = r {
                if let Some(t) = self.q.iter().map(|i| &i.t).find(|t| t.id == id) {
                    self.lyrics_ahead(t.clone(), song.clone());
                }
                self.songs.insert(id, song);
                self.player.next(Some((key, input)));
            }
        }
        // A song is a few megabytes: keep only what is playing and what follows.
        let keep = [self.current().map(|t| t.id.clone()), self.upcoming.as_ref().map(|u| u.1.clone())];
        self.songs.retain(|id, _| keep.iter().flatten().any(|k| k == id));
    }

    /// Hear the song ahead of the speakers, for the picture.
    fn listen(&self, song: &Song) {
        let (song, heard) = (song.clone(), self.heard.clone());
        std::thread::spawn(move || {
            let _ = sound::listen(&song, false, |ear| {
                let mut h = heard.lock().unwrap();
                h.0 = ear.step();
                h.1.extend(ear.levels());
                Arc::strong_count(&heard) > 1 // nobody looks at it any more
            });
        });
    }

    fn fetch_lyrics(&self, t: Track) {
        let (tx, dir) = (self.tx.clone(), self.dir.join("sozler"));
        std::thread::spawn(move || {
            lyrics::fetch(&t, &dir, |l| {
                let cues = stage::cues(&l);
                let _ = tx.send(Msg::Lyrics(t.id.clone(), l, cues));
            });
        });
    }

    /// Have the words of the next song ready, timed by ear if need be, before it starts.
    fn lyrics_ahead(&self, t: Track, song: Song) {
        let dir = self.dir.join("sozler");
        std::thread::spawn(move || {
            let mut l = Lyrics::default();
            lyrics::fetch(&t, &dir, |found| l = found);
            if l.unheard()
                && let Ok(ear) = sound::listen(&song, true, |_| true)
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
        let (heard, tx) = (self.heard.clone(), self.tx.clone());
        self.bg(move || {
            // On a slow line the song takes a while: what was heard so far is shown meanwhile.
            let (mut fits, mut next, mut last) = (None, 20.0, Instant::now());
            let ear = sound::listen(&song, true, |ear| {
                if ear.secs() > next && last.elapsed() > Duration::from_millis(1500) {
                    if let Some(l) = l.so_far(ear, &mut fits) {
                        let cues = stage::cues(&l);
                        let _ = tx.send(Msg::Lyrics(t.id.clone(), l, cues));
                    }
                    (next, last) = (ear.secs() + 5.0, Instant::now());
                }
                Arc::strong_count(&heard) > 1
            });
            let l = match ear {
                Ok(ear) => {
                    let l = l.by_ear(&ear);
                    lyrics::keep(&t, &dir, &l);
                    l
                }
                Err(_) => Lyrics { guess: l.guess || l.untimed(), checked: true, loans: vec![], ..l },
            };
            let cues = stage::cues(&l);
            Msg::Lyrics(t.id, l, cues)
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
        if by < 0 && (self.time > 5.0 || pos == 0) {
            self.seek(0.0);
            return;
        }
        self.start(pos.saturating_add_signed(by));
    }

    fn failed(&mut self, why: String) {
        self.upcoming = None;
        // YouTube turns a request down now and then; a second one usually works.
        if let Some(id) = self.current().map(|t| t.id.clone()).filter(|id| self.retried.as_ref() != Some(id)) {
            self.songs.remove(&id);
            self.retried = Some(id);
            if let Some(p) = self.pos {
                self.start(p);
            }
            return;
        }
        self.say(format!("{}: {why}", tr("Çalınamadı", "Could not play")));
        self.failures += 1;
        self.loading = false;
        if self.failures < 3 {
            self.step(1);
        }
    }

    fn sound(&mut self, e: sound::Event) -> bool {
        match e {
            sound::Event::Time { key, t, playing } => {
                if self.upcoming.as_ref().is_some_and(|u| u.0 == key)
                    && let Some(p) = self.pos
                {
                    self.upcoming = None;
                    self.begin(p + 1, key);
                    self.length(self.q[p + 1].t.secs as f64);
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
                if t > 1.0 {
                    self.failures = 0;
                    self.retried = None;
                }
                if !self.counted && t > 30f64.min(self.dur / 2.0).max(1.0) {
                    self.counted = true;
                    if let Some(id) = self.current().map(|t| t.id.clone()) {
                        self.st.plays.push(Play { id, at: net::now(), yt: false });
                        self.save();
                    }
                }
                return was != (self.loading, self.time as i64);
            }
            sound::Event::Ended => self.step(1),
            sound::Event::Failed(why) => self.failed(why),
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
        v
    }

    pub fn tracks(&self) -> Vec<Track> {
        match (self.view, self.pages.last()) {
            (_, Some((Page::Songs(_, t), _))) => t.clone(),
            (_, Some(_)) => vec![],
            (View::Search, _) => self.results.clone(),
            (View::Queue, _) => self.q.iter().map(|i| i.t.clone()).collect(),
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
            _ => self.tracks().get(self.sel).cloned(),
        }
    }

    fn go(&mut self, v: View) {
        if let Some((_, p)) = self.pages.drain(..).next() {
            (self.home_at, self.home_top) = (p.home_at, p.home_top);
        }
        self.view = v;
        self.typing = v == View::Search && self.results.is_empty();
        self.sel = if v == View::Queue { self.pos.unwrap_or(0) } else { 0 };
        self.top = 0;
    }

    fn push(&mut self, p: Page) {
        self.pages.push((p, Place { home_at: self.home_at, home_top: self.home_top, sel: self.sel, top: self.top }));
        (self.home_at, self.home_top, self.sel, self.top) = ((0, 0), 0, 0, 0);
    }

    fn back(&mut self) {
        if let Some((_, p)) = self.pages.pop() {
            (self.home_at, self.home_top, self.sel, self.top) = (p.home_at, p.home_top, p.sel, p.top);
        }
    }

    fn visit(&mut self, id: String, title: String) {
        self.say(format!("{title} {}", tr("açılıyor…", "is opening…")));
        let v = self.view;
        self.bg(move || Msg::Page(v, net::page(&id, &title)));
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
                    self.play_list(self.tracks(), self.sel);
                }
            }
            Face::Folders => {
                let name = self.folders()[self.folder].clone();
                let tracks = match self.folder {
                    0 => self.st.get(&self.st.liked),
                    1 => self.st.history(),
                    2 => self.local.clone(),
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
                // From any other page it opens the stage; a switch nobody sees would only confuse.
                (self.st.plain_lyrics, self.st.list_lyrics) = match (self.st.plain_lyrics, self.st.list_lyrics) {
                    (plain, list) if self.view != View::Playing => (plain && !list, false),
                    (_, true) => (false, false),
                    (false, _) => (true, false),
                    (true, _) => (true, true),
                };
                self.go(View::Playing);
                self.save();
            }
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
        self.st.volume = v.clamp(0, 100);
        self.player.volume(self.st.volume);
    }

    fn seek(&mut self, t: f64) {
        if self.current().is_none() || self.loading {
            return;
        }
        let t = t.clamp(0.0, (self.dur - 1.0).max(0.0));
        self.player.seek(t);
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
                    Hit::Time(t) => self.seek(t),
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
            Msg::Term(Event::Paste(s)) if self.typing => self.query.push_str(s.trim()),
            Msg::Term(Event::Mouse(m)) => return self.mouse(m),
            Msg::Term(e) => return matches!(e, Event::Resize(..)),
            Msg::Sound(e) => return self.sound(e),
            Msg::Ready(key, r) => {
                self.ready(key, r);
                self.time_lyrics();
            }
            Msg::Search(q, r) if q == self.query.trim() => {
                self.searching = false;
                (self.sel, self.top) = (0, 0);
                match r {
                    Ok(r) if r.is_empty() => self.say(tr("Sonuç yok", "Nothing found")),
                    Ok(r) => self.results = r,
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
            Msg::Page(v, r) => match r {
                Ok(p) if self.view == v => {
                    self.toast = None;
                    self.push(p);
                }
                Ok(_) => {}
                Err(e) => self.say(format!("{}: {e}", tr("Açılamadı", "Could not open"))),
            },
            Msg::Lyrics(id, l, cues) => {
                if self.current().is_some_and(|t| t.id == id) {
                    (self.lyrics, self.cues) = (l, cues);
                    self.timing &= self.lyrics.unheard();
                    self.time_lyrics();
                }
            }
            Msg::Cover(k, r) => _ = self.covers.insert(k, r.ok().map(Arc::new)),
            Msg::LoggedIn(r) => {
                match r {
                    Ok(()) => {
                        self.logged_in = true;
                        self.bg(|| Msg::Account(Box::new(net::account())));
                    }
                    Err(e) => self.say(format!("{}: {e}", tr("Google oturumu açılamadı", "Could not sign in"))),
                }
                self.fetch_home();
            }
            Msg::Account(r) => match *r {
                Ok(a) => {
                    self.st.merge_likes(&a.likes);
                    self.st.merge_history(&a.history, net::now());
                    self.playlists = a.playlists;
                    self.synced = true;
                    self.say(format!("{}: {} ♥, {} {}", tr("Eşitlendi", "Synced"), a.likes.len(), self.playlists.len(), tr("liste", "playlists")));
                    self.save();
                }
                Err(e) => self.say(format!("{}: {e}", tr("Eşitlenemedi", "Could not sync"))),
            },
            Msg::Liked(id, on, r) => match r {
                // Before the first sync finishes its list may predate this like.
                Ok(()) if !self.synced => {}
                Ok(()) if on => _ = self.st.remote_likes.insert(id),
                Ok(()) => _ = self.st.remote_likes.remove(&id),
                Err(e) => self.say(format!("{}: {e}", tr("Beğeni YouTube'a yazılamadı", "Could not save the like on YouTube"))),
            },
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
    let Some(b) = specs.first() else { bail!("{}", tr("tarayıcı bulunamadı; örnek: ezgi giris firefox", "no browser found; example: ezgi login firefox")) };
    println!("{}: {b}", tr("Tarayıcı oturumu okunuyor", "Reading the browser's session"));
    let name = net::login(home, b).and_then(|()| net::account_name());
    let name = name.with_context(|| {
        let rest: Vec<String> = specs.iter().map(|s| format!("  ezgi {} '{s}'", tr("giris", "login"))).collect();
        format!("{}\n{}\n", tr("Giriş yapılamadı. Tarayıcıda music.youtube.com oturumun açık olmalı. Başka profil için:", "Could not sign in. You must be signed in to music.youtube.com in the browser. For another profile:"), rest.join("\n"))
    })?;
    st.browser = Some(b.clone());
    save(dir, &st)?;
    println!("{}: {name}", tr("Giriş tamam", "Signed in as"));
    Ok(())
}

fn run(mut term: ratatui::DefaultTerminal, app: &mut App, rx: &Receiver<Msg>) -> Result<()> {
    let mut dirty = true;
    let mut drawn = Instant::now();
    while !app.quit {
        if app.toast.as_ref().is_some_and(|t| t.1.elapsed().as_secs() >= 5) {
            app.toast = None;
            dirty = true;
        }
        let moving = app.on_stage() && !app.paused && !app.loading && app.current().is_some();
        if std::mem::take(&mut dirty) {
            // The terminal shows the whole picture at once, never half of one.
            execute!(std::io::stdout(), BeginSynchronizedUpdate)?;
            term.draw(|f| ui::draw(f, app))?;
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
    let home = PathBuf::from(std::env::var("HOME").context("HOME tanımlı değil")?);
    let data = std::env::var("XDG_DATA_HOME").map_or(home.join(".local/share"), PathBuf::from);
    let dir = data.join("ezgi");
    std::fs::create_dir_all(&dir)?;
    // Two copies would overwrite each other's settings and history.
    let lock = std::fs::File::create(dir.join("kilit"))?;
    if lock.try_lock().is_err() {
        bail!("{}", tr("ezgi zaten açık", "ezgi is already running"));
    }
    let mut st = load(&dir)?;
    let _ = TURKISH.set(speaks_turkish(st.lang.as_deref()));
    let mut args = std::env::args().skip(1);
    match args.next().as_deref() {
        None => {}
        Some("giris" | "login") => return login(st, &dir, &home, args.next()),
        Some("cikis" | "logout") => {
            st.browser = None;
            save(&dir, &st)?;
            println!("{}", tr("Google bağlantısı kaldırıldı. Beğenilerin ve geçmişin bu bilgisayarda duruyor.", "Signed out. Your likes and history stay on this computer."));
            return Ok(());
        }
        Some("dil" | "lang") => {
            st.lang = args.next();
            return save(&dir, &st);
        }
        Some("--version" | "-V") => {
            println!("ezgi {}", env!("CARGO_PKG_VERSION"));
            return Ok(());
        }
        Some(_) => {
            println!("{}", tr("ezgi                    müzik çaları aç\nezgi giris [tarayıcı]   tarayıcıdaki YouTube oturumunu kullan\nezgi cikis              Google bağlantısını kaldır\nezgi dil en|tr          arayüz dilini seç", "ezgi                    open the player\nezgi login [browser]    use the YouTube session of your browser\nezgi logout             forget it\nezgi lang en|tr         language of the interface"));
            return Ok(());
        }
    }
    let (tx, rx) = channel();
    let mut app = App::new(st, dir, &home, tx.clone())?;
    let term = ratatui::init();
    app.octants = octants().unwrap_or(false);
    execute!(std::io::stdout(), EnableMouseCapture)?;
    // ratatui restores the screen after a crash, but not the mouse.
    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |i| {
        let _ = execute!(std::io::stdout(), DisableMouseCapture);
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
    let _ = execute!(std::io::stdout(), DisableMouseCapture);
    ratatui::restore();
    r
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_wave_is_as_long_as_the_song_not_as_what_was_heard() {
        use crate::wave;
        // Ten seconds of twenty heard: quiet, then loud.
        let levels: Vec<_> = (0..100).map(|i| [if i < 50 { -40.0 } else { -20.0 }; crate::ear::BANDS]).collect();
        let w = wave(&levels, 0.1, 20.0, 4);
        assert!(w[0] < 0.05 && w[1] == 1.0 && w[2] == 0.0 && w[3] == 0.0, "{w:?}");
        assert_eq!(wave(&[], 0.0, 0.0, 3), [0.0; 3]);
        assert!(wave(&levels, 0.1, 5.0, 0).is_empty());
    }

    #[test]
    fn knows_terminals_with_octants() {
        assert!(super::draws_octants("\x1bP>|foot(1.28.0)\x1b\\\x1b[?62c"));
        assert!(!super::draws_octants("\x1bP>|foot(1.16.2)\x1b\\") && !super::draws_octants("\x1b[?62c"));
    }
}
