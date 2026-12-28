//! Sound without any outside program: a song is fetched in parts, decoded here and handed to
//! the sound server (PulseAudio, or PipeWire speaking its language). The server also tells
//! what is leaving the speakers this moment, which is what the lyrics follow.
use crate::ear::Ear;
use crate::{Msg, net, tr};
use anyhow::{Context, Result, bail};
use pulseaudio::protocol::{self as pa, Command, ProtocolError};
use rustix::event::{PollFd, PollFlags, poll};
use std::collections::VecDeque;
use std::ffi::CString;
use std::io::{BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Condvar, LazyLock, Mutex, Weak};
use std::time::{Duration, SystemTime};
use symphonia::core::codecs::audio::{AudioCodecParameters, AudioDecoder, well_known::CODEC_ID_AAC};
use symphonia::core::codecs::registry::CodecRegistry;
use symphonia::core::formats::{FormatOptions, FormatReader, SeekMode, SeekTo, TrackType, probe::Hint};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::packet::Packet;
use symphonia::core::units::{Duration as Ticks, Time, Timestamp};

// ---------- Songs ----------

#[derive(Clone)]
pub enum Song {
    Remote(Arc<Remote>),
    File(PathBuf),
}

/// A song of YouTube Music: a list of parts of a few seconds, fetched in the order needed.
pub struct Remote {
    /// Where each part starts, in seconds, and its address.
    parts: Vec<(f64, String)>,
    pub secs: f64,
    got: Mutex<Got>,
    news: Condvar,
}

struct Got {
    data: Vec<Option<Arc<Vec<u8>>>>,
    busy: Vec<bool>,
    /// The part being played: what comes after it is fetched first.
    want: usize,
    error: Option<String>,
}

impl Song {
    pub fn open(id: &str) -> Result<Song> {
        if id.starts_with('/') {
            return Ok(Song::File(id.into()));
        }
        let (list, secs) = net::stream(id)?;
        let n = list.len();
        let song = Arc::new(Remote { parts: list, secs, got: Mutex::new(Got { data: vec![None; n], busy: vec![false; n], want: 0, error: None }), news: Condvar::new() });
        // The first part gets the whole line for a moment, then three are fetched at a time.
        let weak = Arc::downgrade(&song);
        std::thread::spawn(move || {
            let one = weak.clone();
            let first = std::thread::spawn(move || fetch(one, 1));
            for _ in 0..8 {
                if !first.is_finished() {
                    std::thread::sleep(Duration::from_millis(100));
                }
            }
            for _ in 0..3 {
                let weak = weak.clone();
                std::thread::spawn(move || fetch(weak, usize::MAX));
            }
        });
        Ok(Song::Remote(song))
    }
}

/// Fetches missing parts, `most` at the most, until none is left or nobody holds the song any
/// more, or something went wrong.
fn fetch(song: Weak<Remote>, most: usize) {
    for _ in 0..most {
        let Some(s) = song.upgrade() else { return };
        let (i, url) = {
            let mut g = s.got.lock().unwrap();
            if g.error.is_some() {
                return;
            }
            let n = g.data.len();
            let Some(i) = (g.want..n).chain(0..g.want).find(|i| g.data[*i].is_none() && !g.busy[*i]) else { return };
            g.busy[i] = true;
            (i, s.parts[i].1.clone())
        };
        drop(s);
        // Now and then a request gets stuck; asking again is quicker than waiting for it.
        let mut r = net::bytes_within(&url, 5);
        for (n, secs) in [(0, 6), (1, 8), (2, 12), (3, 30)] {
            if r.is_ok() {
                break;
            }
            std::thread::sleep(Duration::from_millis(300 * n));
            r = net::bytes_within(&url, secs);
        }
        let Some(s) = song.upgrade() else { return };
        let mut g = s.got.lock().unwrap();
        match r {
            Ok(b) => g.data[i] = Some(Arc::new(b)),
            Err(e) => g.error = Some(e.to_string()),
        }
        drop(g);
        s.news.notify_all();
    }
}

// ---------- Decoding ----------

static CODECS: LazyLock<CodecRegistry> = LazyLock::new(|| {
    let mut r = CodecRegistry::new();
    symphonia::default::register_enabled_codecs(&mut r);
    r.register_audio_decoder::<symphonia_opus::OpusDecoder>();
    r
});

pub enum Step {
    Data,
    /// The next part is still on its way.
    Wait,
    End,
}

enum Source {
    Remote { song: Arc<Remote>, part: usize, at: usize },
    File { format: Box<dyn FormatReader>, track: u32, tick: f64 },
}

/// A song being decoded, a small piece at a time.
pub struct Input {
    src: Source,
    decoder: Box<dyn AudioDecoder>,
    pub rate: u32,
    pub secs: f64,
    /// Decoded stereo samples and the time of the first one.
    pub pcm: Vec<f32>,
    pub at: f64,
    /// The one that is played: what it needs is fetched first.
    leads: bool,
    /// Frames of the current part to leave out, to begin at the second that was asked for.
    skip: usize,
}

/// Hears a whole song as fast as it arrives. `out` sees the ear after every bit and says whether to
/// go on.
pub fn listen(song: &Song, detail: bool, mut out: impl FnMut(&mut Ear) -> bool) -> Result<Ear> {
    let mut input = Input::new(song)?;
    input.leads = false;
    let mut ear = Ear::new(input.rate, detail);
    loop {
        match input.step()? {
            Step::End => break,
            Step::Wait => {
                if let Source::Remote { song, part, .. } = &input.src {
                    song.wait(*part)?;
                }
                continue;
            }
            Step::Data if input.pcm.len() < 1 << 16 => continue,
            Step::Data => {}
        }
        ear.hear(&input.pcm);
        input.at += (input.pcm.len() / 2) as f64 / input.rate as f64;
        input.pcm.clear();
        if !out(&mut ear) {
            bail!("stopped");
        }
    }
    ear.hear(&input.pcm);
    out(&mut ear);
    Ok(ear)
}

/// One frame of raw AAC, without its 7 or 9 byte header, and where the next one starts.
/// Rate is only read from the first frame.
fn frame(b: &[u8], mut at: usize) -> Option<(&[u8], usize, u32)> {
    const RATES: [u32; 13] = [96000, 88200, 64000, 48000, 44100, 32000, 24000, 22050, 16000, 12000, 11025, 8000, 7350];
    while at + 7 <= b.len() {
        let h = &b[at..];
        if h.starts_with(b"ID3") && h.len() >= 10 {
            at += 10 + h[6..10].iter().fold(0, |n, v| n << 7 | (*v & 0x7F) as usize);
        } else if h[0] == 0xFF && h[1] & 0xF6 == 0xF0 {
            let len = (h[3] as usize & 3) << 11 | (h[4] as usize) << 3 | h[5] as usize >> 5;
            let head = if h[1] & 1 == 1 { 7 } else { 9 };
            if len > head && len <= h.len() {
                return Some((&h[head..len], at + len, *RATES.get((h[2] >> 2 & 15) as usize)?));
            }
            at += 1;
        } else {
            at += 1;
        }
    }
    None
}

impl Input {
    /// Blocks until the first part of a remote song is here.
    pub fn new(song: &Song) -> Result<Input> {
        match song {
            Song::Remote(s) => {
                let first = s.wait(0)?;
                let (_, _, rate) = frame(&first, 0).context(tr("ses biçimi tanınmadı", "unknown audio format"))?;
                let mut p = AudioCodecParameters::new();
                p.for_codec(CODEC_ID_AAC).with_sample_rate(rate).with_channels(symphonia::core::audio::layouts::CHANNEL_LAYOUT_STEREO);
                let decoder = CODECS.make_audio_decoder(&p, &Default::default())?;
                Ok(Input { src: Source::Remote { song: s.clone(), part: 0, at: 0 }, decoder, rate, secs: s.secs, pcm: vec![], at: 0.0, skip: 0, leads: true })
            }
            Song::File(path) => {
                let file = std::fs::File::open(path)?;
                let mut hint = Hint::new();
                if let Some(e) = path.extension().and_then(|e| e.to_str()) {
                    hint.with_extension(e);
                }
                let format = symphonia::default::get_probe().probe(&hint, MediaSourceStream::new(Box::new(file), Default::default()), FormatOptions::default(), Default::default())?;
                let t = format.default_track(TrackType::Audio).context(tr("dosyada ses yok", "no audio in the file"))?;
                let p = t.codec_params.as_ref().and_then(|p| p.audio()).context(tr("ses biçimi bilinmiyor", "unknown audio format"))?;
                let rate = p.sample_rate.context(tr("örnekleme hızı bilinmiyor", "unknown sample rate"))?;
                let tick = t.time_base.map_or(1.0 / rate as f64, |b| b.numer.get() as f64 / b.denom.get() as f64);
                let secs = t.num_frames.map_or(0.0, |n| n as f64 / rate as f64);
                let decoder = CODECS.make_audio_decoder(p, &Default::default())?;
                let track = t.id;
                Ok(Input { src: Source::File { format, track, tick }, decoder, rate, secs, pcm: vec![], at: 0.0, skip: 0, leads: true })
            }
        }
    }

    /// Decode one more packet into `pcm`.
    pub fn step(&mut self) -> Result<Step> {
        if self.pcm.is_empty()
            && self.skip == 0
            && let Source::Remote { song, part, at: 0 } = &self.src
            && let Some(p) = song.parts.get(*part)
        {
            // Parts carry their own time, so an error in one does not shift the rest.
            if (self.at - p.0).abs() > 0.1 {
                self.at = p.0;
            }
        }
        let packet = match &mut self.src {
            Source::Remote { song, part, at } => loop {
                if *part >= song.parts.len() {
                    return Ok(Step::End);
                }
                let data = {
                    let mut g = song.got.lock().unwrap();
                    if self.leads {
                        g.want = *part;
                    }
                    match (&g.data[*part], &g.error) {
                        (Some(d), _) => d.clone(),
                        (None, Some(e)) => bail!("{e}"),
                        (None, None) => return Ok(Step::Wait),
                    }
                };
                match frame(&data, *at) {
                    Some((f, next, _)) => {
                        *at = next;
                        if self.skip > 0 {
                            self.skip -= 1;
                            continue;
                        }
                        break Packet::new(0, Timestamp::new(0), Ticks::from(1024u32), f.to_vec());
                    }
                    None => (*part, *at, self.skip) = (*part + 1, 0, 0),
                }
            },
            Source::File { format, track, .. } => loop {
                match format.next_packet()? {
                    Some(p) if p.track_id == *track => break p,
                    Some(_) => {}
                    None => return Ok(Step::End),
                }
            },
        };
        // A damaged packet is a click, not the end of the song.
        let Ok(buf) = self.decoder.decode(&packet) else { return Ok(Step::Data) };
        let n = buf.num_planes();
        let mut all: Vec<f32> = vec![];
        buf.copy_to_vec_interleaved(&mut all);
        match n {
            2 => self.pcm.extend(all),
            0 => {}
            _ => self.pcm.extend(all.chunks_exact(n).flat_map(|c| [c[0], c[1.min(n - 1)]])),
        }
        Ok(Step::Data)
    }

    pub fn seek(&mut self, t: f64) -> Result<()> {
        let t = t.max(0.0);
        self.pcm.clear();
        self.decoder.reset();
        match &mut self.src {
            Source::Remote { song, part, at } => {
                *part = song.parts.partition_point(|p| p.0 <= t).saturating_sub(1);
                let (start, frame) = (song.parts[*part].0, 1024.0 / self.rate as f64);
                // The part may not be here yet, so whole frames are left out when it is.
                self.skip = ((t - start) / frame).max(0.0) as usize;
                (*at, self.at) = (0, start + self.skip as f64 * frame);
            }
            Source::File { format, track, tick } => {
                let r = format.seek(SeekMode::Accurate, SeekTo::Time { time: Time::try_from_secs_f64(t).unwrap_or_default(), track_id: Some(*track) })?;
                self.at = r.actual_ts.get() as f64 * *tick;
            }
        }
        Ok(())
    }

    /// Take up to `n` samples (left and right counted apart) out of `pcm`.
    fn take(&mut self, n: usize) -> Vec<f32> {
        let rest = self.pcm.split_off(n.min(self.pcm.len()));
        self.at += (n.min(self.pcm.len()) / 2) as f64 / self.rate as f64;
        std::mem::replace(&mut self.pcm, rest)
    }
}

impl Remote {
    /// Part `i`, waiting for it if needed.
    pub fn wait(&self, i: usize) -> Result<Arc<Vec<u8>>> {
        let mut g = self.got.lock().unwrap();
        loop {
            match (g.data.get(i), &g.error) {
                (None, _) => bail!("{}", tr("şarkı boş", "the song is empty")),
                (Some(Some(d)), _) => return Ok(d.clone()),
                (_, Some(e)) => bail!("{e}"),
                _ => g = self.news.wait_timeout(g, Duration::from_secs(40)).unwrap().0,
            }
        }
    }
}

// ---------- Playing ----------

pub enum Event {
    /// Song `key` is at `t` seconds at the speakers.
    Time { key: u64, t: f64, playing: bool },
    /// Which song it was about.
    Ended(u64),
    Failed(u64, String),
}

enum Order {
    Play(u64, Box<Input>),
    Next(Option<(u64, Box<Input>)>),
    Pause(bool),
    /// In this song.
    Seek(u64, f64),
    Volume(i64),
    Stop,
}

pub struct Player {
    tx: Sender<Order>,
    wake: UnixStream,
}

impl Player {
    pub fn new(out: Sender<Msg>, volume: i64) -> Result<Self> {
        let (wake, woken) = UnixStream::pair()?;
        woken.set_nonblocking(true)?;
        let (tx, rx) = channel();
        std::thread::spawn(move || Deck { rx, out, woken, server: None, cur: None, next: None, paused: false, volume, key: 0, sent: 0, marks: VecDeque::new(), draining: false }.run());
        Ok(Player { tx, wake })
    }

    fn order(&mut self, o: Order) {
        let _ = self.tx.send(o);
        let _ = self.wake.write_all(&[1]);
    }
    /// `key` comes back with every `Time`, to tell songs apart.
    pub fn play(&mut self, key: u64, song: Input) {
        self.order(Order::Play(key, Box::new(song)));
    }
    /// What follows without a gap when the current song ends.
    pub fn next(&mut self, song: Option<(u64, Input)>) {
        self.order(Order::Next(song.map(|(k, i)| (k, Box::new(i)))));
    }
    pub fn pause(&mut self, on: bool) {
        self.order(Order::Pause(on));
    }
    pub fn seek(&mut self, key: u64, t: f64) {
        self.order(Order::Seek(key, t));
    }
    pub fn volume(&mut self, v: i64) {
        self.order(Order::Volume(v));
    }
    pub fn stop(&mut self) {
        self.order(Order::Stop);
    }
}

struct Server {
    sock: BufReader<UnixStream>,
    version: u16,
    channel: u32,
    index: u32,
    rate: u32,
    /// Bytes the server is waiting for.
    asked: usize,
}

const LATENCY: u32 = 50;
const DRAINED: u32 = 51;

impl Server {
    fn new(rate: u32, volume: i64) -> Result<Server> {
        let path = pulseaudio::socket_path_from_env().context(tr("ses sunucusu bulunamadı (PipeWire ya da PulseAudio çalışıyor olmalı)", "no sound server (PipeWire or PulseAudio must be running)"))?;
        let mut sock = BufReader::new(UnixStream::connect(path).context(tr("ses sunucusuna bağlanılamadı", "could not connect to the sound server"))?);
        sock.get_ref().set_read_timeout(Some(Duration::from_secs(5)))?;
        sock.get_ref().set_write_timeout(Some(Duration::from_secs(5)))?;
        // Computers that only ever had PipeWire may lack the file; the length is checked all the same.
        let cookie = pulseaudio::cookie_path_from_env().and_then(|p| std::fs::read(p).ok()).filter(|c| c.len() == 256).unwrap_or_else(|| vec![0; 256]);
        pa::write_command_message(sock.get_mut(), 0, &Command::Auth(pa::AuthParams { version: pa::MAX_VERSION, supports_shm: false, supports_memfd: false, cookie }), pa::MAX_VERSION)?;
        let version = pa::read_reply_message::<pa::AuthReply>(&mut sock, pa::MAX_VERSION)?.1.version.min(pa::MAX_VERSION);
        let name = |s: &str| CString::new(s).unwrap_or_default();
        let mut props = pa::Props::new();
        props.set(pa::Prop::ApplicationName, name("ezgi"));
        pa::write_command_message(sock.get_mut(), 1, &Command::SetClientName(props), version)?;
        pa::read_reply_message::<pa::SetClientNameReply>(&mut sock, version)?;
        let mut props = pa::Props::new();
        props.set(pa::Prop::MediaName, name("ezgi"));
        props.set(pa::Prop::MediaRole, name("music"));
        let second = rate * 4;
        let params = pa::PlaybackStreamParams {
            sample_spec: pa::SampleSpec { format: pa::SampleFormat::S16Le, channels: 2, sample_rate: rate },
            channel_map: pa::ChannelMap::stereo(),
            cvolume: Some(level(volume)),
            // Where the user wants this program to be heard, as other players do it.
            sink_name: Some(std::env::var("PULSE_SINK").ok().and_then(|s| CString::new(s).ok()).unwrap_or_else(|| pa::DEFAULT_SINK.to_owned())),
            // Large bites: the processor sleeps between them. Pausing, seeking and the
            // volume act on the server, so they do not wait for this to run out.
            buffer_attr: pa::stream::BufferAttr { max_length: u32::MAX, target_length: second * 6 / 10 / 4 * 4, pre_buffering: second / 10 / 4 * 4, minimum_request_length: second / 5 / 4 * 4, fragment_size: u32::MAX },
            props,
            ..Default::default()
        };
        pa::write_command_message(sock.get_mut(), 2, &Command::CreatePlaybackStream(params), version)?;
        let info = pa::read_reply_message::<pa::CreatePlaybackStreamReply>(&mut sock, version)?.1;
        Ok(Server { sock, version, channel: info.channel, index: info.stream_index, rate, asked: info.requested_bytes as usize })
    }

    fn tell(&mut self, seq: u32, c: Command) -> Result<(), ProtocolError> {
        pa::write_command_message(self.sock.get_mut(), seq, &c, self.version)
    }

    fn ask_time(&mut self) -> Result<(), ProtocolError> {
        let c = Command::GetPlaybackLatency(pa::LatencyParams { channel: self.channel, now: SystemTime::now() });
        self.tell(LATENCY, c)
    }
}

/// The server's own scale is already the way ears hear.
fn level(v: i64) -> pa::ChannelVolume {
    let mut c = pa::ChannelVolume::empty();
    let v = pa::Volume::from_u32_clamped((v.clamp(0, 100) * 0x10000 / 100) as u32);
    c.push(v);
    c.push(v);
    c
}

struct Deck {
    rx: Receiver<Order>,
    out: Sender<Msg>,
    woken: UnixStream,
    server: Option<Server>,
    cur: Option<(u64, Box<Input>)>,
    next: Option<(u64, Box<Input>)>,
    paused: bool,
    volume: i64,
    /// The song that plays or played last.
    key: u64,
    /// Bytes handed to the server so far, and which song and second started at which byte.
    sent: u64,
    marks: VecDeque<(u64, u64, f64)>,
    draining: bool,
}

impl Deck {
    fn say(&self, e: Event) {
        let _ = self.out.send(Msg::Sound(e));
    }

    fn run(mut self) {
        loop {
            loop {
                match self.rx.try_recv() {
                    Ok(o) => {
                        if let Err(e) = self.obey(o) {
                            self.lost(e);
                        }
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty) => break,
                    Err(_) => return,
                }
            }
            if let Err(e) = self.feed().and_then(|wait| self.hear(wait)) {
                self.lost(e);
            }
        }
    }

    /// The song or the sound server failed: stop here and let the app decide.
    fn lost(&mut self, e: anyhow::Error) {
        self.server = None;
        self.cur = None;
        self.next = None;
        self.say(Event::Failed(self.key, e.to_string()));
    }

    /// Everything handed over but not played yet is thrown away.
    fn flush(&mut self) -> Result<()> {
        self.marks.clear();
        self.draining = false;
        if let Some(s) = &mut self.server {
            let c = s.channel;
            s.tell(3, Command::FlushPlaybackStream(c))?;
        }
        Ok(())
    }

    fn cork(&mut self) -> Result<()> {
        let cork = self.paused;
        if let Some(s) = &mut self.server {
            let channel = s.channel;
            s.tell(4, Command::CorkPlaybackStream(pa::CorkStreamParams { channel, cork }))?;
            s.ask_time()?;
        }
        Ok(())
    }

    fn mark(&mut self) {
        if let Some((key, i)) = &self.cur {
            self.marks.push_back((self.sent, *key, i.at));
        }
    }

    fn obey(&mut self, o: Order) -> Result<()> {
        match o {
            Order::Play(key, input) => {
                // A drained stream is over for some servers.
                if self.draining || self.server.as_ref().is_some_and(|s| s.rate != input.rate) {
                    self.server = None;
                }
                // `next` stays: it may have been ready before this one.
                self.key = key;
                self.flush()?;
                self.paused = false;
                if self.server.is_none() {
                    self.server = Some(Server::new(input.rate, self.volume)?);
                } else {
                    self.cork()?;
                }
                self.cur = Some((key, input));
                self.mark();
            }
            Order::Next(n) => self.next = n,
            Order::Pause(on) => {
                self.paused = on;
                self.cork()?;
            }
            Order::Seek(key, t) => {
                // The next song may already be on its way out of here: too late then.
                let Some((_, i)) = self.cur.as_mut().filter(|c| c.0 == key) else { return Ok(()) };
                i.seek(t)?;
                if self.draining {
                    self.server = Some(Server::new(i.rate, self.volume)?);
                    if self.paused {
                        self.cork()?;
                    }
                }
                self.flush()?;
                self.mark();
            }
            Order::Volume(v) => {
                self.volume = v;
                if let Some(s) = &mut self.server {
                    let index = s.index;
                    s.tell(5, Command::SetSinkInputVolume(pa::SetStreamVolumeParams { index, volume: level(v) }))?;
                }
            }
            Order::Stop => {
                (self.cur, self.next) = (None, None);
                self.flush()?;
            }
        }
        Ok(())
    }

    /// Give the server what it asked for. True if the song itself has to be waited for.
    fn feed(&mut self) -> Result<bool> {
        let Some(s) = &mut self.server else { return Ok(false) };
        let mut wrote = false;
        while s.asked >= 4 && !self.draining {
            let Some((_, input)) = &mut self.cur else { break };
            let want = (s.asked / 4 * 2).min(16384);
            let mut state = Step::Data;
            while input.pcm.len() < want && matches!(state, Step::Data) {
                state = input.step()?;
            }
            let pcm = input.take(want);
            if !pcm.is_empty() {
                let bytes: Vec<u8> = pcm.iter().flat_map(|v| ((v * 32767.0).clamp(-32768.0, 32767.0) as i16).to_le_bytes()).collect();
                pa::write_memblock(s.sock.get_mut(), s.channel, &bytes, 0)?;
                s.asked = s.asked.saturating_sub(bytes.len());
                self.sent += bytes.len() as u64;
                wrote = true;
            }
            match state {
                Step::Data => {}
                Step::Wait => {
                    if wrote {
                        s.ask_time()?;
                    }
                    return Ok(true);
                }
                Step::End if !input.pcm.is_empty() => {}
                Step::End => {
                    if self.next.as_ref().is_some_and(|n| n.1.rate == s.rate) {
                        self.cur = self.next.take();
                        self.key = self.cur.as_ref().map_or(self.key, |c| c.0);
                        self.marks.push_back((self.sent, self.cur.as_ref().map_or(0, |c| c.0), 0.0));
                    } else {
                        let c = s.channel;
                        s.tell(DRAINED, Command::DrainPlaybackStream(c))?;
                        self.draining = true;
                    }
                }
            }
        }
        if wrote {
            s.ask_time()?;
        }
        Ok(false)
    }

    /// Sleep until the server, the app or (when waiting for data) a moment passes.
    fn hear(&mut self, waiting: bool) -> Result<()> {
        let buffered = self.server.as_ref().is_some_and(|s| !s.sock.buffer().is_empty());
        if !buffered {
            let nap = rustix::time::Timespec { tv_sec: 0, tv_nsec: 40_000_000 };
            let mut fds = vec![PollFd::new(&self.woken, PollFlags::IN)];
            if let Some(s) = &self.server {
                fds.push(PollFd::new(s.sock.get_ref(), PollFlags::IN));
            }
            match poll(&mut fds, waiting.then_some(&nap)) {
                Ok(_) | Err(rustix::io::Errno::INTR) => {}
                Err(e) => return Err(e.into()),
            }
            let (app, server) = (!fds[0].revents().is_empty(), fds.get(1).is_some_and(|f| !f.revents().is_empty()));
            if app {
                let mut junk = [0; 64];
                while std::io::Read::read(&mut &self.woken, &mut junk).is_ok_and(|n| n == junk.len()) {}
            }
            if !server {
                return Ok(());
            }
        }
        let Some(s) = &mut self.server else { return Ok(()) };
        let (seq, msg) = pa::read_command_message(&mut s.sock, s.version).context(tr("ses sunucusu kapandı", "the sound server went away"))?;
        match msg {
            Command::Request(r) if r.channel == s.channel => s.asked += r.length as usize,
            Command::Reply if seq == LATENCY => {
                let l = pa::TagStructReader::new(&mut s.sock, s.version).read::<pa::PlaybackLatency>()?;
                let ahead = (l.write_offset - l.read_offset).max(0) as u64 + l.sink_usec * s.rate as u64 * 4 / 1_000_000;
                let at = self.sent.saturating_sub(ahead);
                while self.marks.get(1).is_some_and(|m| m.0 <= at) {
                    self.marks.pop_front();
                }
                if let Some((from, key, t)) = self.marks.front() {
                    let t = t + at.saturating_sub(*from) as f64 / (s.rate * 4) as f64;
                    self.say(Event::Time { key: *key, t, playing: l.playing && !self.paused });
                }
            }
            Command::Reply if seq == DRAINED && self.draining => {
                self.cur = None;
                self.say(Event::Ended(self.key));
            }
            Command::Started(_) | Command::Underflow(_) => s.ask_time()?,
            Command::PlaybackStreamKilled(_) => bail!("{}", tr("ses sunucusu sesi kapattı", "the sound server closed the stream")),
            Command::Error(e) if seq != 5 => bail!("{}: {e:?}", tr("ses sunucusu", "sound server")),
            _ => {}
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seeking_to_a_part_that_is_not_here_yet_begins_where_it_was_asked() {
        let part = Arc::new([0xFF, 0xF1, 0x50, 0x80, 1, 0x3F, 0xFC, 0, 0].repeat(500));
        let got = Got { data: vec![Some(part.clone()), None], busy: vec![false; 2], want: 0, error: None };
        let song = Arc::new(Remote { parts: vec![(0.0, String::new()), (10.0, String::new())], secs: 20.0, got: Mutex::new(got), news: Condvar::new() });
        let mut i = Input::new(&Song::Remote(song.clone())).unwrap();
        i.seek(14.0).unwrap();
        assert!((i.at - 14.0).abs() < 0.03 && matches!(i.step().unwrap(), Step::Wait));
        song.got.lock().unwrap().data[1] = Some(part);
        i.step().unwrap();
        let Source::Remote { at, part, .. } = &i.src else { panic!() };
        assert!((i.at - 14.0).abs() < 0.03 && *part == 1 && *at / 9 == (4.0 * 44100.0 / 1024.0) as usize + 1);
    }

    #[test]
    fn finds_frames_between_tags_and_garbage() {
        let mut b = b"ID3\x04\x00\x00\x00\x00\x00\x02xx".to_vec();
        // Two frames of 7 + 3 bytes, 44.1 kHz stereo, with a stray byte between them.
        let f = [0xFF, 0xF1, 0x50, 0x80, 0x01, 0x5F, 0xFC, 1, 2, 3];
        b.extend(f);
        b.push(0xFF);
        b.extend(f);
        let (d, next, rate) = frame(&b, 0).unwrap();
        assert_eq!((d, rate), (&[1u8, 2, 3][..], 44100));
        let (d, next, _) = frame(&b, next).unwrap();
        assert_eq!((d, next), (&[1u8, 2, 3][..], b.len()));
        assert!(frame(&b, next).is_none() && frame(&b[..15], 0).is_none());
    }

    /// How long a song takes from the click to its first sound. Needs the internet.
    #[test]
    #[ignore]
    fn first_sound_comes_soon() {
        for id in ["xMPft1wqHSE", "J7p4bzqLvCw", "X8Kp4sraui0"] {
            let from = std::time::Instant::now();
            let song = Song::open(id).unwrap();
            let open = from.elapsed();
            let mut i = Input::new(&song).unwrap();
            i.step().unwrap();
            println!("{id}: address {open:.2?}, sound {:.2?}", from.elapsed());
        }
    }

    /// Plays ticks into a sink nobody hears, records what comes out and compares it with what
    /// the player reports, through a pause, a seek and a change of songs. Needs:
    ///   pactl load-module module-null-sink sink_name=ezgi_test
    ///   PULSE_SINK=ezgi_test cargo test told -- --ignored --nocapture
    #[test]
    #[ignore]
    fn heard_when_told() {
        use std::time::Instant;
        assert_eq!(std::env::var("PULSE_SINK").as_deref(), Ok("ezgi_test"));
        // A short tick at every whole second.
        let wav = |name: &str, secs: usize| {
            let data: Vec<u8> = (0..secs * 44100).flat_map(|i| [if i % 44100 < 200 && i % 40 < 20 { 16000i16 } else { 0 }; 2]).flat_map(i16::to_le_bytes).collect();
            let n = data.len() as u32;
            let mut b = [b"RIFF", &(n + 36).to_le_bytes()[..], b"WAVEfmt ", &16u32.to_le_bytes(), &1u16.to_le_bytes(), &2u16.to_le_bytes(), &44100u32.to_le_bytes(), &176400u32.to_le_bytes(), &4u16.to_le_bytes(), &16u16.to_le_bytes(), b"data", &n.to_le_bytes()].concat();
            b.extend(data);
            let path = std::env::temp_dir().join(name);
            std::fs::write(&path, b).unwrap();
            Input::new(&Song::File(path)).unwrap()
        };
        let (a, b) = (wav("ezgi-a.wav", 9), wav("ezgi-b.wav", 5));
        let mut rec = std::process::Command::new("parec").args(["-d", "ezgi_test.monitor", "--raw", "--rate=44100", "--channels=1", "--format=s16le", "--latency-msec=5"]).stdout(std::process::Stdio::piped()).spawn().unwrap();
        let mut pipe = rec.stdout.take().unwrap();
        let ear = std::thread::spawn(move || {
            let (mut buf, mut heard, mut quiet) = ([0u8; 882], vec![], 0);
            while std::io::Read::read_exact(&mut pipe, &mut buf).is_ok() {
                let loud = buf.chunks(2).position(|v| i16::from_le_bytes([v[0], v[1]]).abs() > 4000);
                if let Some(i) = loud.filter(|_| quiet > 10) {
                    heard.push(Instant::now() - Duration::from_secs_f64((441 - i) as f64 / 44100.0));
                }
                quiet = if loud.is_some() { 0 } else { quiet + 1 };
            }
            heard
        });
        std::thread::sleep(Duration::from_millis(500));
        let (tx, rx) = channel();
        let mut p = Player::new(tx, 100).unwrap();
        let start = Instant::now();
        p.play(1, a);
        p.next(Some((2, b)));
        let mut plan = vec![(2.3, 0), (3.0, 1), (4.6, 2)].into_iter().peekable();
        let mut told = vec![];
        while start.elapsed() < Duration::from_secs(14) {
            match rx.recv_timeout(Duration::from_millis(20)) {
                Ok(Msg::Sound(Event::Time { key, t, playing })) => told.push((Instant::now(), key, t, playing)),
                Ok(Msg::Sound(Event::Ended(_))) => break,
                _ => {}
            }
            if plan.peek().is_some_and(|p| start.elapsed().as_secs_f64() > p.0) {
                match plan.next().unwrap().1 {
                    0 => p.pause(true),
                    1 => p.pause(false),
                    _ => p.seek(1, 6.4),
                }
            }
        }
        rec.kill().unwrap();
        rec.wait().unwrap();
        let heard = ear.join().unwrap();
        let mut worst: f64 = 0.0;
        for h in &heard {
            let Some((at, key, t, _)) = told.iter().rev().find(|e| e.0 <= *h && e.3) else { continue };
            let t = t + (*h - *at).as_secs_f64();
            println!("{:6.2} s: song {key} at {t:.3}, off by {:+.0} ms", (*h - start).as_secs_f64(), (t - t.round()) * 1000.0);
            worst = worst.max((t - t.round()).abs());
        }
        assert!(heard.len() >= 10 && told.iter().any(|t| t.1 == 2) && worst < 0.05, "{} ticks, {worst}", heard.len());
    }
}
