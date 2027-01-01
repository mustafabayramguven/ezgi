//! YouTube Music: search, shelves, lists, account, covers and the audio itself.
use crate::cookies;
use crate::state::Track;
use crate::tr;
use anyhow::{Context, Result, anyhow, bail};
use image::RgbImage;
use serde_json::{Value, json};
use std::path::Path;
use std::sync::{Arc, LazyLock, Mutex, RwLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const YTM: &str = "https://music.youtube.com";
const BROWSER: &str = "Mozilla/5.0 (X11; Linux x86_64; rv:140.0) Gecko/20100101 Firefox/140.0";
const SONGS_ONLY: &str = "EgWKAQIIAWoKEAkQBRAKEAMQBA==";

const VIDEOS_ONLY: &str = "EgWKAQIQAWoKEAkQChAFEAMQBA==";

pub static HTTP: LazyLock<ureq::Agent> = LazyLock::new(|| ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(30))).build().into());
static SESSION: RwLock<Option<Arc<Session>>> = RwLock::new(None);

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

pub fn logged_in() -> bool {
    SESSION.read().unwrap().is_some()
}

/// Headers that say whose request it is.
fn signed<B>(req: ureq::RequestBuilder<B>) -> Result<ureq::RequestBuilder<B>> {
    let s = SESSION.read().unwrap().clone().context(tr("YouTube oturumu yok", "not signed in"))?;
    Ok(req.header("Cookie", &s.cookie).header("Authorization", s.auth(now())).header("X-Goog-AuthUser", "0"))
}

// ---------- YouTube Music ----------

fn call(endpoint: &str, body: Value, account: bool) -> Result<Value> {
    call_as("WEB_REMIX", endpoint, body, account)
}

pub fn call_as(client: &str, endpoint: &str, mut body: Value, account: bool) -> Result<Value> {
    let version = if client == "WEB_REMIX" { "1.20261201.01.00" } else { "7.21.50" };
    body["context"] = json!({"client": {"clientName": client, "clientVersion": version, "hl": tr("tr", "en"), "gl": tr("TR", "US")}});
    // More shelves of the same page are asked for in the address.
    let more = body.as_object_mut().and_then(|b| b.remove("more")).and_then(|m| m.as_str().map(|m| format!("&ctoken={m}&continuation={m}&type=next"))).unwrap_or_default();
    let mut req = HTTP
        .post(format!("{YTM}/youtubei/v1/{endpoint}?prettyPrint=false{more}"))
        .header("Origin", YTM)
        .header("User-Agent", BROWSER);
    if account {
        req = signed(req)?;
    }
    Ok(req.send_json(&body)?.body_mut().read_json()?)
}

/// Every value stored under `key`, at any depth.
fn find<'a>(v: &'a Value, key: &str, out: &mut Vec<&'a Value>) {
    match v {
        Value::Object(m) => {
            for (k, v) in m {
                if k == key { out.push(v) } else { find(v, key, out) }
            }
        }
        Value::Array(a) => a.iter().for_each(|v| find(v, key, out)),
        _ => {}
    }
}

pub fn all<'a>(v: &'a Value, key: &str) -> Vec<&'a Value> {
    let mut out = vec![];
    find(v, key, &mut out);
    out
}

pub fn runs(v: &Value) -> Vec<&Value> {
    all(v, "runs").into_iter().filter_map(Value::as_array).flatten().collect()
}

pub fn text(run: &Value) -> &str {
    run["text"].as_str().unwrap_or("")
}

/// "3:45" or "1:02:03" in seconds.
fn clock(s: &str) -> Option<u32> {
    if !s.contains(':') {
        return None;
    }
    s.split(':').try_fold(0u32, |acc, p| Some(acc.checked_mul(60)? + p.parse::<u32>().ok()?))
}

pub fn is_video_id(s: &str) -> bool {
    s.len() == 11 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn track(id: Option<&str>, title: &str, info: &[&Value], thumbs: &Value) -> Option<Track> {
    let id = id.filter(|i| is_video_id(i))?;
    let page = |r: &Value| r["navigationEndpoint"]["browseEndpoint"]["browseId"].as_str().unwrap_or("").to_string();
    let mut artists: Vec<&str> = info.iter().filter(|r| page(r).starts_with("UC")).map(|r| text(r)).collect();
    if artists.is_empty() {
        artists.extend(info.first().map(|r| text(r)));
    }
    Some(Track {
        id: id.into(),
        title: title.into(),
        artist: artists.join(", "),
        lead: artists.first().unwrap_or(&"").to_string(),
        album: info.iter().find(|r| page(r).starts_with("MPRE")).map_or("", |r| text(r)).into(),
        secs: info.iter().find_map(|r| clock(text(r))).unwrap_or(0),
        art: thumb(thumbs),
    })
}

/// Rows of search results, playlists, history and shelves.
fn rows(v: &Value) -> Vec<Track> {
    all(v, "musicResponsiveListItemRenderer")
        .into_iter()
        .filter_map(|r| {
            let title = runs(&r["flexColumns"][0]).first().copied()?;
            let mut info: Vec<&Value> = r["flexColumns"].as_array()?.iter().skip(1).flat_map(runs).collect();
            info.extend(runs(&r["fixedColumns"]));
            let id = title["navigationEndpoint"]["watchEndpoint"]["videoId"].as_str().or(r["playlistItemData"]["videoId"].as_str());
            track(id, text(title), &info, &r["thumbnail"])
        })
        .collect()
}

pub fn search(q: &str) -> Result<Vec<Track>> {
    Ok(rows(&call("search", json!({"query": q, "params": SONGS_ONLY}), false)?))
}

pub fn videos(q: &str) -> Result<Vec<Track>> {
    Ok(rows(&call("search", json!({"query": q, "params": VIDEOS_ONLY}), false)?))
}

/// What is known about the words of a video.
#[derive(Debug, Default)]
pub struct Said {
    /// As YouTube itself wrote them down by listening, every word with its second.
    pub words: Vec<(f64, String)>,
    pub lang: String,
    /// Subtitles that a person wrote.
    pub written: Vec<String>,
    /// The text below the video.
    pub about: String,
}

pub fn captions(id: &str) -> Result<Said> {
    let v = player("player", json!({"videoId": id, "contentCheckOk": true, "racyCheckOk": true}), &visitor()?)?;
    let tracks = v["captions"]["playerCaptionsTracklistRenderer"]["captionTracks"].as_array().cloned().unwrap_or_default();
    let about = v["videoDetails"]["shortDescription"].as_str().unwrap_or("").to_string();
    let get = |t: &Value| -> Result<Value> { Ok(serde_json::from_slice(&bytes_within(&format!("{}&fmt=json3", t["baseUrl"].as_str().unwrap_or("")), 10)?)?) };
    // The one made by listening says which language is sung; the others may be translations.
    let (by_ear, by_hand): (Vec<&Value>, Vec<&Value>) = tracks.iter().partition(|t| t["kind"] == "asr");
    let hand = match (by_ear.first(), &by_hand[..]) {
        (Some(e), all) => all.iter().find(|t| t["languageCode"] == e["languageCode"]).copied(),
        (None, [one]) => Some(*one),
        _ => None,
    };
    let hand_list = hand.and_then(|t| get(t).ok());
    let written = hand_list.iter().flat_map(|l| l["events"].as_array().into_iter().flatten()).map(|e| event_words(e).into_iter().map(|w| w.1).collect::<Vec<_>>().join(" ")).filter(|l| !l.is_empty()).collect();
    let Some(t) = by_ear.first().copied().or(hand) else { return Ok(Said { about, ..Default::default() }) };
    let words = match hand_list {
        Some(l) if by_ear.is_empty() => caption_words(&l),
        _ => caption_words(&get(t)?),
    };
    Ok(Said { words, lang: t["languageCode"].as_str().unwrap_or("").into(), written, about })
}

fn caption_words(list: &Value) -> Vec<(f64, String)> {
    list["events"].as_array().into_iter().flatten().flat_map(event_words).collect()
}

fn event_words(e: &Value) -> Vec<(f64, String)> {
    let mut out = vec![];
    for s in e["segs"].as_array().into_iter().flatten() {
        let at = e["tStartMs"].as_f64().unwrap_or(0.0) + s["tOffsetMs"].as_f64().unwrap_or(0.0);
        // "[Müzik]" is not sung and ">>" only says that somebody else goes on.
        let mut said = String::new();
        let mut depth = 0;
        for c in s["utf8"].as_str().unwrap_or("").chars() {
            match c {
                '[' | '(' => depth += 1,
                ']' | ')' => depth -= 1,
                c if depth <= 0 && c != '>' => said.push(c),
                _ => {}
            }
        }
        let words = said.split_whitespace().filter(|w| w.chars().any(char::is_alphanumeric));
        // Mostly there is one word; more follow each other at an ordinary pace.
        out.extend(words.enumerate().map(|(i, w)| (at / 1000.0 + i as f64 * 0.3, w.to_string())));
    }
    out
}

/// Songs YouTube Music would play after this one, closest first.
pub fn radio(id: &str) -> Result<Vec<Track>> {
    let v = call("next", json!({"videoId": id, "playlistId": format!("RDAMVM{id}"), "isAudioOnly": true}), false)?;
    Ok(all(&v, "playlistPanelVideoRenderer")
        .into_iter()
        .filter_map(|r| {
            let mut info = runs(&r["longBylineText"]);
            info.extend(runs(&r["lengthText"]));
            track(r["videoId"].as_str(), text(runs(&r["title"]).first()?), &info, &r["thumbnail"])
        })
        .collect())
}

/// Something on a shelf that can be opened or played.
#[derive(Clone)]
pub enum Card {
    Song(Track),
    /// Playlist, album or artist: title, line under it, cover, page id.
    Page { title: String, sub: String, art: String, id: String },
}

impl Card {
    pub fn title(&self) -> &str {
        match self {
            Card::Song(t) => &t.title,
            Card::Page { title, .. } => title,
        }
    }
    pub fn sub(&self) -> &str {
        match self {
            Card::Song(t) => &t.artist,
            Card::Page { sub, .. } => sub,
        }
    }
    pub fn art(&self) -> &str {
        match self {
            Card::Song(t) => &t.art,
            Card::Page { art, .. } => art,
        }
    }
}

pub struct Shelf {
    pub title: String,
    pub cards: Vec<Card>,
    /// First visible card.
    pub from: usize,
}

fn thumb(v: &Value) -> String {
    all(v, "thumbnails").first().and_then(|t| t.as_array()?.first()?["url"].as_str()).unwrap_or("").into()
}

fn joined(v: &Value) -> String {
    runs(v).into_iter().map(text).collect()
}

fn card(r: &Value) -> Option<Card> {
    let title = joined(&r["title"]);
    let go = &r["navigationEndpoint"];
    if let Some(id) = go["watchEndpoint"]["videoId"].as_str() {
        return track(Some(id), &title, &runs(&r["subtitle"]), &r["thumbnailRenderer"]).map(Card::Song);
    }
    let id = go["browseEndpoint"]["browseId"].as_str().map(String::from).or_else(|| Some(format!("VL{}", go["watchPlaylistEndpoint"]["playlistId"].as_str()?)))?;
    // Podcasts and the like have pages of another kind.
    ["VL", "MPRE", "UC"].iter().any(|p| id.starts_with(p)).then(|| Card::Page { title, sub: joined(&r["subtitle"]), art: thumb(&r["thumbnailRenderer"]), id })
}

fn shelves(v: &Value) -> Vec<Shelf> {
    all(v, "musicCarouselShelfRenderer")
        .into_iter()
        .filter_map(|s| {
            let title = all(&s["header"], "title").first().map(|t| joined(t)).unwrap_or_default();
            let cards: Vec<Card> = s["contents"].as_array()?.iter().flat_map(|c| match &c["musicTwoRowItemRenderer"] {
                Value::Null => rows(c).into_iter().map(Card::Song).collect(),
                r => card(r).into_iter().collect::<Vec<_>>(),
            }).collect();
            (!cards.is_empty()).then_some(Shelf { title, cards, from: 0 })
        })
        .collect()
}

/// YouTube Music's own front page: listen again, quick picks, mixes... Personal when signed in.
/// `show` gets the first shelves at once and the rest as they come.
pub fn home(mut show: impl FnMut(Vec<Shelf>)) -> Result<()> {
    let mut page = call("browse", json!({"browseId": "FEmusic_home"}), logged_in())?;
    // shortcut: four pages are ~15 shelves; more could be fetched while scrolling.
    for _ in 0..4 {
        show(shelves(&page));
        let Some(token) = all(&page, "nextContinuationData").iter().find_map(|c| c["continuation"].as_str()).map(String::from) else { break };
        page = call("browse", json!({"more": token}), logged_in())?;
    }
    Ok(())
}

pub enum Page {
    Songs(String, Vec<Track>),
    Shelves(String, Vec<Shelf>),
}

/// A playlist, an album or an artist.
pub fn page(id: &str, title: &str) -> Result<Page> {
    if id.starts_with("VL") {
        return Ok(Page::Songs(title.into(), playlist(id, logged_in())?));
    }
    let v = call("browse", json!({"browseId": id}), logged_in())?;
    let mut songs = rows(&v);
    if id.starts_with("MPRE") {
        // Album rows leave out what the header says for all of them.
        let head = all(&v, "musicResponsiveHeaderRenderer").first().copied().cloned().unwrap_or_default();
        let (artist, art) = (joined(&head["straplineTextOne"]), thumb(&head["thumbnail"]));
        for t in &mut songs {
            t.album = title.into();
            if t.art.is_empty() {
                t.art.clone_from(&art);
            }
            // Without a singer of its own the row starts with how often it was played.
            if t.artist.is_empty() || t.artist.starts_with(|c: char| c.is_ascii_digit()) {
                t.artist.clone_from(&artist);
                t.lead = artist.split([',', '&']).next().unwrap_or("").trim().into();
            }
        }
        return Ok(Page::Songs(title.into(), songs));
    }
    let mut out = shelves(&v);
    let top: Vec<Card> = all(&v, "musicShelfRenderer").first().map(|s| rows(s)).unwrap_or_default().into_iter().map(Card::Song).collect();
    if !top.is_empty() {
        out.insert(0, Shelf { title: tr("En çok dinlenenler", "Top songs").into(), cards: top, from: 0 });
    }
    Ok(Page::Shelves(title.into(), out))
}

/// A whole playlist. Fails rather than returning part of one.
pub fn playlist(id: &str, account: bool) -> Result<Vec<Track>> {
    let mut page = call("browse", json!({"browseId": id}), account)?;
    let mut out = rows(&page);
    // shortcut: stops at 100 pages (~10,000 songs), raise if a playlist is ever longer.
    for _ in 0..100 {
        // Only the song list's own token; the "suggestions" under it have one too.
        let lists = [all(&page, "musicPlaylistShelfRenderer"), all(&page, "appendContinuationItemsAction")].concat();
        let Some(token) = lists.iter().flat_map(|l| all(l, "continuationCommand")).find_map(|c| c["token"].as_str()).map(String::from) else {
            return Ok(out);
        };
        page = call("browse", json!({"continuation": token}), account)?;
        out.extend(rows(&page));
    }
    bail!("{}", tr("çalma listesi çok uzun", "the playlist is too long"))
}

// ---------- Google account ----------

struct Session {
    cookie: String,
    sapisid: String,
}

impl Session {
    fn auth(&self, at: u64) -> String {
        format!("SAPISIDHASH {at}_{}", sha1_smol::Sha1::from(format!("{at} {} {YTM}", self.sapisid)).digest())
    }
}

pub struct Account {
    pub name: String,
    pub likes: Vec<Track>,
    /// Liked as well, but not on the list: YouTube Music leaves out what it does not take for music.
    pub unlisted: Vec<String>,
    pub history: Vec<Track>,
    /// (title, page id)
    pub playlists: Vec<(String, String)>,
}

/// Use the YouTube session of a browser. The cookies stay in memory.
pub fn login(home: &Path, browser: &str) -> Result<()> {
    let jar = cookies::read(home, browser)?;
    let one = |n: &str| jar.iter().find(|c| c.0 == n).map(|c| c.1.clone());
    let sapisid = one("__Secure-3PAPISID").or_else(|| one("SAPISID")).context(tr("bu tarayıcıda açık bir YouTube oturumu bulunamadı", "no YouTube session found in this browser"))?;
    let cookie = jar.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join("; ");
    *SESSION.write().unwrap() = Some(Arc::new(Session { cookie, sapisid }));
    Ok(())
}

/// Look for a session in these browsers, the first one that YouTube still accepts. Gives the
/// browser and the name of the account.
pub fn connect(home: &Path, browsers: &[String]) -> Result<(String, String)> {
    let mut why = None;
    for b in browsers {
        match login(home, b).and_then(|()| account_name()) {
            Ok(name) => return Ok((b.clone(), name)),
            Err(e) => why = why.or(Some(e)),
        }
    }
    *SESSION.write().unwrap() = None;
    Err(why.unwrap_or_else(|| anyhow!("{}", tr("tarayıcı bulunamadı", "no browser found"))))
}

/// Whose session it is; None if YouTube does not accept it any more.
fn who() -> Result<Option<String>> {
    let v = match call("account/account_menu", json!({}), true) {
        Err(e) if matches!(e.downcast_ref(), Some(ureq::Error::StatusCode(401 | 403))) => return Ok(None),
        v => v?,
    };
    Ok(all(&v, "accountName").iter().flat_map(|n| runs(n)).map(text).next().map(String::from))
}

fn account_name() -> Result<String> {
    who()?.context(tr("YouTube oturumu geçersiz, tarayıcıda yeniden giriş yap", "the YouTube session has expired, sign in again in the browser"))
}

/// Everything on the account. `browser` is read again if its session has moved on since.
/// `known`: songs that were liked there the last time.
pub fn account(home: &Path, browser: &str, known: &[String]) -> Result<Account> {
    // An expired session answers with empty lists, which must not look like "no likes".
    let name = match who()? {
        Some(n) => n,
        None => {
            login(home, browser)?;
            account_name()?
        }
    };
    let playlists = call("browse", json!({"browseId": "FEmusic_liked_playlists"}), true)?;
    let likes = playlist("VLLM", true)?;
    // shortcut: asks about 30 songs at most and believes the best of the rest.
    let gone = known.iter().filter(|id| likes.iter().all(|t| t.id != **id)).enumerate();
    let unlisted = gone.filter_map(|(n, id)| if n >= 30 { Some(Ok(id.clone())) } else { liked(id).map(|l| l.then(|| id.clone())).transpose() }).collect::<Result<_>>()?;
    Ok(Account {
        name,
        likes,
        unlisted,
        history: rows(&call("browse", json!({"browseId": "FEmusic_history"}), true)?),
        playlists: all(&playlists, "musicTwoRowItemRenderer")
            .into_iter()
            .filter_map(|r| {
                let id = r["navigationEndpoint"]["browseEndpoint"]["browseId"].as_str()?;
                (id.starts_with("VL") && id != "VLLM").then(|| Some((text(runs(&r["title"]).first()?).to_string(), id.to_string())))?
            })
            .collect(),
    })
}

/// Whether the account likes this song. A song that is gone keeps what it had.
fn liked(id: &str) -> Result<bool> {
    let v = call("next", json!({"videoId": id}), true)?;
    let b = all(&v, "likeButtonRenderer").into_iter().find(|b| b["target"]["videoId"] == id);
    Ok(b.is_none_or(|b| b["likeStatus"] == "LIKE"))
}

pub fn like(id: &str, on: bool) -> Result<()> {
    call(if on { "like/like" } else { "like/removelike" }, json!({"target": {"videoId": id}}), true)?;
    Ok(())
}

/// Put a song into the account's history, the way the web page does when it starts to play.
pub fn played(id: &str) -> Result<()> {
    let v = call("player", json!({"videoId": id}), true)?;
    // A song that is gone has no such address, and the cookies are for YouTube only.
    let Some(url) = v["playbackTracking"]["videostatsPlaybackUrl"]["baseUrl"].as_str().filter(|u| u.starts_with("https://s.youtube.com/")) else { return Ok(()) };
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let once = &sha1_smol::Sha1::from(format!("{id}{stamp}")).digest().to_string()[..16];
    signed(HTTP.get(format!("{url}&ver=2&c=WEB_REMIX&cpn={once}")).header("User-Agent", BROWSER))?.call()?;
    Ok(())
}

// ---------- Audio and covers ----------

/// The one client that is given whole songs as plain addresses, without solving a puzzle in
/// JavaScript first.
const PLAYER: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 15_7_3) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/26.0 Safari/605.1.15";

static VISITOR: Mutex<String> = Mutex::new(String::new());

/// The name YouTube gives a new visitor; songs are only handed to those who have one. Asked
/// for when the program starts, so that the first song need not wait for it.
pub fn visitor() -> Result<String> {
    let mut v = VISITOR.lock().unwrap();
    if v.is_empty() {
        *v = player("visitor_id", json!({}), "")?["responseContext"]["visitorData"].as_str().unwrap_or("").into();
    }
    Ok(v.clone())
}

fn player(endpoint: &str, mut body: Value, visitor: &str) -> Result<Value> {
    let mut client = json!({"clientName": "VISIONOS", "clientVersion": "1.02", "deviceMake": "Apple", "deviceModel": "RealityDevice17,1", "osName": "visionOS", "osVersion": "26.5.23O471", "hl": tr("tr", "en")});
    if !visitor.is_empty() {
        client["visitorData"] = visitor.into();
    }
    body["context"] = json!({ "client": client });
    let req = HTTP.post(format!("https://www.youtube.com/youtubei/v1/{endpoint}?prettyPrint=false")).header("User-Agent", PLAYER).header("X-YouTube-Client-Name", "101").header("X-YouTube-Client-Version", "1.02").header("X-Goog-Visitor-Id", visitor);
    Ok(req.send_json(&body)?.body_mut().read_json()?)
}

pub fn bytes(url: &str) -> Result<Vec<u8>> {
    bytes_within(url, 30)
}

pub fn bytes_within(url: &str, secs: u64) -> Result<Vec<u8>> {
    let req = HTTP.get(url).header("User-Agent", PLAYER).config().timeout_global(Some(Duration::from_secs(secs))).build();
    Ok(req.call()?.body_mut().read_to_vec()?)
}

/// Where the parts of a song's audio (AAC, 128 kbit/s) are: start second and address of each,
/// and the length of the whole.
pub fn stream(id: &str) -> Result<(Vec<(f64, String)>, f64)> {
    if !is_video_id(id) {
        bail!("{}", tr("geçersiz şarkı kimliği", "bad song id"));
    }
    let mut why = String::new();
    for _ in 0..2 {
        let visitor = visitor()?;
        let v = player("player", json!({"videoId": id, "contentCheckOk": true, "racyCheckOk": true}), &visitor)?;
        if let Some(list) = v["streamingData"]["hlsManifestUrl"].as_str() {
            let list = String::from_utf8(bytes(list)?)?;
            let url = audio_list(&list).context(tr("ses akışı bulunamadı", "no audio stream"))?;
            return parts(&String::from_utf8(bytes(url)?)?).context(tr("ses akışı boş", "the audio stream is empty"));
        }
        why = v["playabilityStatus"]["reason"].as_str().unwrap_or(tr("YouTube bu şarkıyı vermedi", "YouTube refused this song")).into();
        // Servers and VPNs are taken for robots, whoever sits behind them: signing in does not help.
        if v["playabilityStatus"]["status"] == "LOGIN_REQUIRED" && why.to_lowercase().split(|c: char| !c.is_alphanumeric()).any(|w| w == "bot") {
            why = tr("YouTube bu bağlantıyı bot sanıyor; VPN açıksa YouTube'u onun dışında bırak", "YouTube takes this connection for a bot; if a VPN is on, leave YouTube out of it").into();
        }
        // A new visitor often gets what a worn-out one is refused.
        VISITOR.lock().unwrap().clear();
    }
    bail!("{why}")
}

/// The better of the audio-only lists.
fn audio_list(master: &str) -> Option<&str> {
    let audio = master.lines().filter(|l| l.contains("TYPE=AUDIO"));
    let best = audio.max_by_key(|l| l.contains("GROUP-ID=\"234\""))?;
    best.split_once("URI=\"")?.1.split('"').next()
}

fn parts(list: &str) -> Option<(Vec<(f64, String)>, f64)> {
    let (mut at, mut long) = (0.0, 0.0);
    let mut out = vec![];
    for l in list.lines() {
        if let Some(d) = l.strip_prefix("#EXTINF:") {
            long = d.split(',').next()?.trim().parse().ok()?;
        } else if l.starts_with("https://") {
            out.push((at, l.to_string()));
            at += long;
        }
    }
    (!out.is_empty()).then_some((out, at))
}

/// Title without "(Official Video)", "[Remaster]", "feat. ..." and the like.
pub fn clean_title(t: &str) -> String {
    let mut depth = 0;
    let mut out = String::new();
    for c in t.chars() {
        match c {
            '(' | '[' => depth += 1,
            ')' | ']' => depth = (depth - 1).max(0),
            c if depth == 0 => out.push(c),
            _ => {}
        }
    }
    let out = out.split(" feat.").next().unwrap_or("").split_whitespace().collect::<Vec<_>>().join(" ");
    if out.is_empty() { t.to_string() } else { out }
}

pub fn cover(url: &str, px: u32) -> Result<RgbImage> {
    // It is asked for once only, so a line that is down for a moment must not cost the picture.
    for wait in [1, 5, 20] {
        if let Ok(c) = cover_once(url, px) {
            return Ok(c);
        }
        std::thread::sleep(Duration::from_secs(wait));
    }
    cover_once(url, px)
}

fn cover_once(url: &str, px: u32) -> Result<RgbImage> {
    let base = url.split_once("=w").filter(|_| url.contains("googleusercontent.com")).map(|u| u.0);
    let url = base.map_or(url.to_string(), |b| format!("{b}=w{0}-h{0}-l90-rj", if px > 40 { 544 } else { 120 }));
    let bytes = HTTP.get(url).call()?.body_mut().read_to_vec()?;
    let img = image::load_from_memory(&bytes)?;
    Ok(img.resize_to_fill(px, px, image::imageops::FilterType::Triangle).to_rgb8())
}

/// Artist and title from a file name, without the track number of "01. Artist - Title".
fn named(stem: &str) -> (&str, &str) {
    let stem = stem.split_once(". ").filter(|(n, _)| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())).map_or(stem, |(_, rest)| rest);
    stem.split_once(" - ").unwrap_or(("", stem))
}

/// Music files under `dir`, named "Artist - Title" or taken as they are.
pub fn local(dir: &Path, out: &mut Vec<Track>) {
    let mut items: Vec<_> = std::fs::read_dir(dir).into_iter().flatten().flatten().collect();
    items.sort_by_key(|e| e.file_name());
    for e in items {
        let path = e.path();
        // file_type does not follow links, so a link loop cannot trap us.
        if e.file_type().is_ok_and(|t| t.is_dir()) {
            local(&path, out);
            continue;
        }
        let ext = path.extension().and_then(|x| x.to_str()).unwrap_or("").to_lowercase();
        let (Some(id), Some(stem)) = (path.to_str(), path.file_stem().and_then(|s| s.to_str())) else { continue };
        if ["mp3", "flac", "m4a", "opus", "ogg", "wav"].contains(&ext.as_str()) {
            let (artist, title) = named(stem);
            out.push(Track { id: id.into(), title: title.into(), artist: artist.into(), lead: artist.into(), ..Default::default() });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_result_row() {
        let v = json!({"x": [{"musicResponsiveListItemRenderer": {
            "thumbnail": {"thumbnails": [{"url": "https://a/s=w60"}]},
            "flexColumns": [
                {"text": {"runs": [{"text": "Şarkı", "navigationEndpoint": {"watchEndpoint": {"videoId": "khnokW3Mw24"}}}]}},
                {"text": {"runs": [
                    {"text": "A", "navigationEndpoint": {"browseEndpoint": {"browseId": "UC1"}}}, {"text": " ve "},
                    {"text": "B", "navigationEndpoint": {"browseEndpoint": {"browseId": "UC2"}}}, {"text": " • "},
                    {"text": "Albüm", "navigationEndpoint": {"browseEndpoint": {"browseId": "MPREb_1"}}}, {"text": " • "}, {"text": "5:38"}]}}]
        }}, {"musicResponsiveListItemRenderer": {"flexColumns": [{"text": {"runs": [{"text": "sanatçı, şarkı değil"}]}}]}}]});
        let r = rows(&v);
        assert_eq!(r.len(), 1);
        assert_eq!((r[0].title.as_str(), r[0].artist.as_str(), r[0].lead.as_str(), r[0].album.as_str(), r[0].secs), ("Şarkı", "A, B", "A", "Albüm", 338));
    }

    #[test]
    fn file_names() {
        assert_eq!(named("01. Zakkum - Arsenik"), ("Zakkum", "Arsenik"));
        assert_eq!(named("Zakkum - Arsenik"), ("Zakkum", "Arsenik"));
        assert_eq!(named("07. Intro"), ("", "Intro"));
        assert_eq!(named("Dr. Dre - 2. Kat"), ("Dr. Dre", "2. Kat"));
    }

    #[test]
    fn titles_and_lengths() {
        assert_eq!(clean_title("Get Lucky (Official Audio) (feat. X)"), "Get Lucky");
        assert_eq!(clean_title("(Intro)"), "(Intro)");
        assert_eq!(clock("1:02:03"), Some(3723));
        assert_eq!(clock("890 Mn"), None);
    }

    #[test]
    fn shelves_keep_songs_and_pages_apart() {
        let two = |go: Value| json!({"musicTwoRowItemRenderer": {"title": {"runs": [{"text": "T"}]}, "subtitle": {"runs": [{"text": "S"}]}, "navigationEndpoint": go}});
        let v = json!({"a": [{"musicCarouselShelfRenderer": {
            "header": {"h": {"strapline": {"runs": [{"text": "üst"}]}, "title": {"runs": [{"text": "Tekrar dinleyin"}]}}},
            "contents": [two(json!({"watchEndpoint": {"videoId": "khnokW3Mw24"}})), two(json!({"browseEndpoint": {"browseId": "MPREb_1"}})),
                two(json!({"watchPlaylistEndpoint": {"playlistId": "RDX"}})), two(json!({"browseEndpoint": {"browseId": "MPSPpodcast"}}))]}}]});
        let s = shelves(&v);
        assert_eq!((s.len(), s[0].title.as_str(), s[0].cards.len()), (1, "Tekrar dinleyin", 3));
        assert!(matches!(&s[0].cards[0], Card::Song(t) if t.id == "khnokW3Mw24"));
        assert!(matches!(&s[0].cards[2], Card::Page { id, .. } if id == "VLRDX"));
    }

    #[test]
    fn audio_lists() {
        let m = "#EXTM3U\n#EXT-X-MEDIA:URI=\"https://a/233\",TYPE=AUDIO,GROUP-ID=\"233\"\n#EXT-X-MEDIA:URI=\"https://a/234\",TYPE=AUDIO,GROUP-ID=\"234\"\n";
        assert_eq!(audio_list(m), Some("https://a/234"));
        let (p, secs) = parts("#EXTM3U\n#EXTINF:7.0,\nhttps://a/1\n#EXTINF:3.5,\nhttps://a/2\n").unwrap();
        assert_eq!((p.len(), p[1].0, secs), (2, 7.0, 10.5));
        assert!(parts("#EXTM3U").is_none());
    }

    #[test]
    fn signs_requests() {
        let s = Session { cookie: String::new(), sapisid: "bb".into() };
        // echo -n "1 bb https://music.youtube.com" | sha1sum
        assert_eq!(s.auth(1), "SAPISIDHASH 1_e3fe9f6e0b1639a13527d2b24cd1d2250eb35c31");
    }

    #[test]
    fn only_what_is_said_is_kept() {
        let v = json!({"events": [{"tStartMs": 1000, "segs": [{"utf8": ">> [müzik] >> Uyan Alim"}, {"utf8": " uyan", "tOffsetMs": 900}]}, {"tStartMs": 3000, "segs": [{"utf8": "\n"}]}]});
        let w = caption_words(&v);
        assert_eq!(w.iter().map(|w| w.1.as_str()).collect::<Vec<_>>(), ["Uyan", "Alim", "uyan"]);
        assert_eq!((w[0].0, w[2].0), (1.0, 1.9));
    }

    /// Whether YouTube Music answers a search: cargo test search_answers -- --ignored --nocapture
    #[test]
    #[ignore]
    fn search_answers() {
        for (what, r) in [("songs", search("Semiramis Pekkan Çöpçatan")), ("videos", videos("Semiramis Pekkan Çöpçatan"))] {
            println!("{what}: {:?}", r.map(|r| r.iter().take(4).map(|t| format!("{} {} - {} {} s", t.id, t.artist, t.title, t.secs)).collect::<Vec<_>>()));
        }
    }

    /// IDS="a b" cargo test captions_come -- --ignored --nocapture
    #[test]
    #[ignore]
    fn captions_come() {
        for id in std::env::var("IDS").unwrap().split(' ') {
            println!("{id} {:?}", captions(id));
        }
        for t in videos("Zeynep Elimden Bir Şey Gelmez").unwrap().iter().take(5).chain(videos("kibar gelin").unwrap().iter().take(6)) {
            println!("{} {} | {} | {}", t.id, t.secs, t.artist, t.title);
        }
    }

    /// What the account in a browser answers: BROWSER=brave cargo test account_answers -- --ignored --nocapture
    /// WRITE=1 also likes the newest like once more and plays the last song again.
    #[test]
    #[ignore]
    fn account_answers() {
        let home = std::path::PathBuf::from(std::env::var("HOME").unwrap());
        let browser = std::env::var("BROWSER").unwrap();
        crate::TURKISH.store(crate::speaks_turkish(None), std::sync::atomic::Ordering::Relaxed);
        login(&home, &browser).unwrap();
        // KNOWN="a b": songs that were liked before.
        let known: Vec<String> = std::env::var("KNOWN").unwrap_or_default().split_whitespace().map(String::from).collect();
        let a = account(&home, &browser, &known).unwrap();
        println!("{} likes, {} played, {} playlists, unlisted {:?}", a.likes.len(), a.history.len(), a.playlists.len(), a.unlisted);
        println!("the newest like is one: {:?}, a radio song is one: {:?}", liked(&a.likes[0].id), a.history.iter().find(|t| a.likes.iter().all(|l| l.id != t.id)).map(|t| liked(&t.id)));
        if std::env::var("WRITE").is_ok() {
            like(&a.likes[0].id, true).unwrap();
            // The second newest comes to the top if it worked.
            let t = &a.history[1];
            played(&t.id).unwrap();
            std::thread::sleep(Duration::from_secs(6));
            let b = account(&home, &browser, &[]).unwrap();
            println!("likes the same: {}, played song on top: {}", a.likes.iter().map(|t| &t.id).eq(b.likes.iter().map(|t| &t.id)), b.history[0].id == t.id);
        }
    }

    /// Needs the network: cargo test -- --ignored
    #[test]
    #[ignore]
    fn long_playlist_comes_whole() {
        let t = playlist("VLPLtJCksbabIPyfutcI3Kx9mg6h87p2DXzE", false).unwrap();
        println!("{} songs", t.len());
        assert!(t.len() > 400 && t.iter().all(|t| !t.title.is_empty()));
    }

    #[test]
    fn stream_refuses_anything_but_an_id() {
        assert!(stream("--exec=x; y").is_err());
    }
}
