//! The YouTube cookies of the user's own browsers. Values, keys and passwords never go into messages or logs.

use crate::tr;
use aes::Aes128;
use aes::cipher::{BlockCipherDecrypt, KeyInit};
use anyhow::{Context, Result, anyhow, bail, ensure};
use rusqlite::{Connection, OptionalExtension};
use std::io::{Read, Write};
use std::os::linux::net::SocketAddrExt;
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::os::unix::net::{SocketAddr, UnixStream};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

/// Where each browser keeps its profiles: in the home folder or its .config, natively or inside Flatpak and Snap.
const FOLDERS: [(&str, &str); 22] = [
    ("brave", "BraveSoftware/*"),
    ("chrome", "google-chrome"),
    ("chrome", "google-chrome-beta"),
    ("chrome", "google-chrome-unstable"),
    ("chromium", "chromium"),
    ("helium", "net.imput.helium"),
    ("vivaldi", "vivaldi"),
    ("vivaldi", "vivaldi-snapshot"),
    ("edge", "microsoft-edge"),
    ("edge", "microsoft-edge-beta"),
    ("edge", "microsoft-edge-dev"),
    ("opera", "opera"),
    ("opera", "opera-beta"),
    ("opera", "opera-developer"),
    ("firefox", ".mozilla/firefox"),
    ("firefox", "mozilla/firefox"),
    ("librewolf", ".librewolf"),
    ("librewolf", "librewolf/librewolf"),
    ("zen", ".zen"),
    ("zen", "zen"),
    ("floorp", ".floorp"),
    ("floorp", "floorp"),
];

/// Browser profiles with cookies, most recently used first, as "kind:/path/to/profile".
pub fn browsers(home: &Path) -> Vec<String> {
    let mut found: Vec<_> = roots(home).into_iter().flat_map(|(kind, root)| profiles(&root).into_iter().map(move |(at, p)| (at, format!("{kind}:{}", p.display())))).collect();
    found.sort_by(|a, b| b.cmp(a));
    found.into_iter().map(|f| f.1).collect()
}

/// The .youtube.com cookies (name, value) of a browser: "firefox", "chrome:/path/to/profile", "chromium:Profile 1".
pub fn read(home: &Path, spec: &str) -> Result<Vec<(String, String)>> {
    let (kind, profile) = spec.split_once(':').map_or((spec, None), |(k, p)| (k, Some(p)));
    // yt-dlp wanted to be told the keyring ("brave+gnomekeyring"), and such a setting may still be stored.
    let kind = kind.split('+').next().unwrap_or(kind).to_lowercase();
    ensure!(FOLDERS.iter().any(|f| f.0 == kind), "'{kind}' {}", tr("desteklenmiyor; firefox, chrome, chromium, helium, brave, vivaldi, edge, opera, librewolf, zen veya floorp yaz", "is not supported; use firefox, chrome, chromium, helium, brave, vivaldi, edge, opera, librewolf, zen or floorp"));
    let roots = roots(home).into_iter().filter(|r| r.0 == kind).map(|r| r.1);
    let places: Vec<PathBuf> = match profile {
        Some(p) if p.contains('/') => vec![p.into()],
        Some(p) => roots.map(|r| r.join(p)).collect(),
        None => roots.collect(),
    };
    let newest = places.iter().flat_map(|p| profiles(p)).max().with_context(|| format!("{}: {spec}", tr("tarayıcı profili bulunamadı", "browser profile not found")))?.1;
    let (_, db) = database(&newest).context(tr("çerez dosyası bulunamadı", "no cookie file found"))?;
    let cookies = if db.ends_with("cookies.sqlite") { firefox(&db)? } else { chromium(&db, &kind)? };
    ensure!(has_session(&cookies), "{}", tr("bu tarayıcıda açık bir YouTube oturumu yok; tarayıcıda music.youtube.com'a giriş yapıp yeniden dene", "no YouTube session in this browser; sign in to music.youtube.com there and try again"));
    Ok(cookies)
}

fn has_session(cookies: &[(String, String)]) -> bool {
    cookies.iter().any(|(n, _)| n == "SAPISID" || n == "__Secure-3PAPISID")
}

// ---------- Profiles ----------

fn subfolders(p: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(p).into_iter().flatten().flatten().map(|e| e.path()).collect()
}

fn roots(home: &Path) -> Vec<(&'static str, PathBuf)> {
    let mut bases = vec![home.to_path_buf()];
    bases.extend(subfolders(&home.join(".var/app")));
    bases.extend(subfolders(&home.join("snap")).iter().flat_map(|s| [s.join("common"), s.join("current")]));
    let mut out = vec![];
    for base in bases {
        // Flatpak calls it "config", without the dot.
        for config in [base.clone(), base.join(".config"), base.join("config")] {
            for (kind, folder) in FOLDERS {
                match folder.strip_suffix("/*") {
                    Some(parent) => out.extend(subfolders(&config.join(parent)).into_iter().map(|p| (kind, p))),
                    None => out.push((kind, config.join(folder))),
                }
            }
        }
    }
    out
}

/// The folder itself if it is a profile (Opera), otherwise the profiles in it.
fn profiles(root: &Path) -> Vec<(SystemTime, PathBuf)> {
    let one = |p: PathBuf| Some((database(&p)?.0, p));
    one(root.into()).map_or_else(|| subfolders(root).into_iter().filter_map(one).collect(), |p| vec![p])
}

/// The newest cookie database of a profile. Fresh Firefox cookies stay in the -wal file for a while.
fn database(profile: &Path) -> Option<(SystemTime, PathBuf)> {
    let time = |p: &Path| p.metadata().ok()?.modified().ok();
    let files = ["Cookies", "Network/Cookies", "cookies.sqlite"].map(|f| profile.join(f));
    files.into_iter().filter_map(|f| Some((time(&f)?.max(time(&beside(&f, "-wal")).unwrap_or(SystemTime::UNIX_EPOCH)), f))).max()
}

fn beside(file: &Path, suffix: &str) -> PathBuf {
    let mut name = file.as_os_str().to_owned();
    name.push(suffix);
    name.into()
}

// ---------- Databases ----------

/// A private folder, in RAM where possible, that is gone when this value is.
struct Private(PathBuf);

impl Private {
    fn new() -> Result<Self> {
        let base = std::env::var_os("XDG_RUNTIME_DIR").map_or_else(std::env::temp_dir, PathBuf::from);
        let stamp = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH)?.as_nanos();
        let dir = base.join(format!("ezgi-{}-{stamp}", std::process::id()));
        // Fails if the name exists, so nobody can prepare the folder for us.
        std::fs::DirBuilder::new().mode(0o700).create(&dir).context(tr("geçici klasör açılamadı", "could not make a temporary folder"))?;
        Ok(Self(dir))
    }
}

impl Drop for Private {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Run a query on a copy: a running browser keeps its own file locked.
fn with_copy<T>(db: &Path, query: impl FnOnce(&Connection) -> rusqlite::Result<T>) -> Result<T> {
    let dir = Private::new()?;
    let copy = dir.0.join("db");
    std::fs::copy(db, &copy).context(tr("tarayıcının çerez dosyası okunamadı", "could not read the browser's cookie file"))?;
    for part in ["-wal", "-shm", "-journal"] {
        let from = beside(db, part);
        if from.exists() {
            std::fs::copy(from, beside(&copy, part)).context(tr("tarayıcının çerez dosyası okunamadı", "could not read the browser's cookie file"))?;
        }
    }
    Connection::open(&copy).and_then(|c| query(&c)).context(tr("tarayıcının çerez dosyası çözülemedi; tarayıcıyı kapatıp yeniden dene", "could not decode the browser's cookie file; close the browser and try again"))
}

fn printable(v: &str) -> bool {
    !v.is_empty() && v.bytes().all(|b| b.is_ascii_graphic() || b == b' ')
}

fn firefox(db: &Path) -> Result<Vec<(String, String)>> {
    // Cookies partitioned under other sites come from embedded videos; those under YouTube itself belong to the session.
    // Firefox keeps expired cookies in the file for a while, and YouTube leaves one of 2 KB behind for every click: together too
    // long to send. The time is in seconds, in newer versions in milliseconds.
    let sql = "SELECT replace(replace(originAttributes, '&' || own, ''), '^' || own, '') AS container, name, value
        FROM moz_cookies, (SELECT 'partitionKey=%28https%2Cyoutube.com%29' AS own)
        WHERE host = '.youtube.com' AND path = '/' AND container NOT LIKE '%partitionKey=%'
            AND iif(expiry > 100000000000, expiry / 1000, expiry) > unixepoch() ORDER BY container";
    let rows: Vec<(String, String, String)> = with_copy(db, |c| c.prepare(sql)?.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect())?;
    // Each container is an account of its own and must not be mixed with another; the ordinary tabs ("") come first.
    let groups = rows.chunk_by(|a, b| a.0 == b.0).map(|g| g.iter().filter(|r| printable(&r.2)).map(|r| (r.1.clone(), r.2.clone())).collect::<Vec<_>>());
    Ok(groups.into_iter().find(|g| has_session(g)).unwrap_or_default())
}

/// (name, plain value, encrypted value)
type Row = (String, String, Vec<u8>);

fn chromium(db: &Path, kind: &str) -> Result<Vec<(String, String)>> {
    let rows: Vec<Row> = with_copy(db, |c| {
        let partitions = c.query_row("SELECT 1 FROM pragma_table_info('cookies') WHERE name = 'top_frame_site_key'", [], |_| Ok(())).optional()?;
        // As above: not the cookies of videos embedded in other sites.
        let own = if partitions.is_some() { "AND top_frame_site_key IN ('', 'https://youtube.com')" } else { "" };
        let sql = format!("SELECT name, value, encrypted_value FROM cookies WHERE host_key = '.youtube.com' AND path = '/' {own}");
        c.prepare(&sql)?.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect()
    })?;
    // Chromium itself falls back to the empty password; trying it first may spare the user a keyring prompt.
    let mut passwords = vec![vec![]];
    let (mut cookies, mut missing) = open_all(&rows, &passwords);
    let mut trouble = None;
    if missing && rows.iter().any(|r| r.2.starts_with(b"v11")) {
        // Vivaldi, Edge and Opera kept the names of the project they come from.
        let name = match kind {
            "brave" => "Brave",
            "chrome" | "vivaldi" => "Chrome",
            _ => "Chromium",
        };
        let kde = std::env::var("XDG_CURRENT_DESKTOP").is_ok_and(|d| d.split(':').any(|p| p == "KDE"));
        let mut stores: [Store; 2] = [secret_service, kwallet];
        if kde {
            stores.reverse();
        }
        for store in stores {
            match store(name, kde) {
                Ok(found) => passwords.extend(found),
                Err(e) => trouble = trouble.or(Some(e)),
            }
            (cookies, missing) = open_all(&rows, &passwords);
            if !missing {
                break;
            }
        }
    }
    if missing && !has_session(&cookies) {
        return Err(trouble.unwrap_or_else(|| anyhow!("{}", tr("tarayıcı çerezlerinin şifresi çözülemedi; anahtarlığın açık olduğundan emin ol ya da Firefox ile dene", "could not decrypt the browser's cookies; make sure the keyring is unlocked, or try Firefox"))));
    }
    Ok(cookies)
}

/// The readable cookies, and whether some could not be opened with these passwords.
fn open_all(rows: &[Row], passwords: &[Vec<u8>]) -> (Vec<(String, String)>, bool) {
    let mut missing = false;
    let mut out = vec![];
    for (name, plain, secret) in rows {
        let value = if plain.is_empty() && !secret.is_empty() { decrypt(secret, passwords) } else { Some(plain.clone()) };
        missing |= value.is_none();
        out.extend(value.filter(|v| printable(v)).map(|v| (name.clone(), v)));
    }
    (out, missing)
}

// ---------- Decryption ----------

/// SHA-256 of ".youtube.com": newer databases (version 24 on) put the hash of the host before the value.
const HOST_HASH: [u8; 32] = *b"\x3c\xb2\x61\x5e\xa9\x28\x98\xb6\xaf\x65\xd2\x83\x95\x21\x2b\x7a\xfb\xc9\x1b\x2a\xfd\x06\x0e\x81\x63\xd1\x28\x4f\x83\x6a\xef\x49";

fn decrypt(secret: &[u8], passwords: &[Vec<u8>]) -> Option<String> {
    let (version, data) = secret.split_at_checked(3)?;
    let fixed = [b"peanuts".to_vec(), vec![]];
    let passwords = match version {
        b"v10" => &fixed,
        b"v11" => passwords,
        _ => return None,
    };
    passwords.iter().find_map(|p| {
        let plain = cbc_decrypt(data, key(p))?;
        let value = plain.strip_prefix(&HOST_HASH).unwrap_or(&plain);
        // The wrong key can by chance end in valid padding, but hardly in readable text.
        String::from_utf8(value.to_vec()).ok().filter(|v| v.is_empty() || printable(v))
    })
}

fn cbc_decrypt(data: &[u8], key: [u8; 16]) -> Option<Vec<u8>> {
    let (blocks, rest) = data.as_chunks::<16>();
    if blocks.is_empty() || !rest.is_empty() {
        return None;
    }
    let cipher = Aes128::new(&key.into());
    let mut before = [b' '; 16];
    let mut out = Vec::with_capacity(data.len());
    for block in blocks {
        let mut b = (*block).into();
        cipher.decrypt_block(&mut b);
        out.extend(b.iter().zip(before).map(|(x, y)| x ^ y));
        before = *block;
    }
    let pad = *out.last()?;
    let end = out.len().checked_sub(pad.into())?;
    let valid = (1..=16).contains(&pad) && out[end..].iter().all(|b| *b == pad);
    out.truncate(end);
    valid.then_some(out)
}

/// PBKDF2-HMAC-SHA1 with one round, which is a single HMAC.
fn key(password: &[u8]) -> [u8; 16] {
    let sha1 = |parts: [&[u8]; 2]| sha1_smol::Sha1::from(parts.concat()).digest().bytes();
    let mut block = [0; 64];
    if password.len() > 64 {
        block[..20].copy_from_slice(&sha1([password, b""]));
    } else {
        block[..password.len()].copy_from_slice(password);
    }
    let inner = sha1([&block.map(|b| b ^ 0x36), b"saltysalt\0\0\0\x01"]);
    let outer = sha1([&block.map(|b| b ^ 0x5c), &inner]);
    std::array::from_fn(|i| outer[i])
}

// ---------- Keyrings ----------

/// An answer from the service itself.
const QUICK: Duration = Duration::from_secs(10);
/// An answer that may need the user to type a password.
const PATIENT: Duration = Duration::from_secs(60);
type Store = fn(&str, bool) -> Result<Vec<Vec<u8>>>;
fn shut() -> &'static str {
    tr("anahtarlık kilitli; açılan pencerede parolanı girip yeniden dene", "the keyring is locked; type your password in the window that opens and try again")
}

/// GNOME Keyring, KeePassXC and others.
fn secret_service(name: &str, _kde: bool) -> Result<Vec<Vec<u8>>> {
    const TO: &str = "org.freedesktop.secrets";
    const SERVICE: Target = [TO, "/org/freedesktop/secrets", "org.freedesktop.Secret.Service"];
    const PROMPT: &str = "org.freedesktop.Secret.Prompt";
    let mut bus = Bus::connect()?;
    let args = Args::default().text("plain").variant_text("");
    let mut r = bus.call(SERVICE, "OpenSession", "sv", args, QUICK).context(tr("masaüstü anahtarlığına ulaşılamadı; gnome-keyring çalışıyor mu?", "could not reach the desktop keyring; is gnome-keyring running?"))?;
    r.variant_text()?;
    let session = r.text()?;

    let args = Args::default().pairs(&[("application", &name.to_lowercase())]);
    let mut r = bus.call(SERVICE, "SearchItems", "a{ss}", args, QUICK)?;
    let (mut items, locked) = (r.texts()?, r.texts()?);
    if items.is_empty() && !locked.is_empty() {
        let mut r = bus.call(SERVICE, "Unlock", "ao", Args::default().texts(&locked), QUICK)?;
        r.texts()?;
        let prompt = r.text()?;
        if prompt != "/" {
            let rule = format!("type='signal',interface='{PROMPT}',member='Completed',path='{prompt}'");
            bus.call(DBUS, "AddMatch", "s", Args::default().text(&rule), QUICK)?;
            let asked = bus.send([TO, &prompt, PROMPT], "Prompt", "s", Args::default().text(""))?;
            // Completed may arrive before the reply to Prompt.
            let done = bus.wait(PATIENT, |m| (m.kind == 4 && m.member == "Completed" && m.path == prompt) || (m.kind == 3 && m.reply_to == asked));
            let mut done = done.with_context(shut)?;
            ensure!(done.kind == 4 && done.body.u32()? == 0, "{}", shut());
        }
        items = locked;
    }
    ensure!(!items.is_empty(), "{} {name}", tr("anahtarlıkta tarayıcının anahtarı yok; tarayıcıyı bir kez açıp yeniden dene:", "the keyring has no key for the browser; open it once and try again:"));
    let secret = |item: &String| {
        let mut r = bus.call([TO, item, "org.freedesktop.Secret.Item"], "GetSecret", "o", Args::default().text(&session), QUICK).with_context(shut)?;
        // (session, parameters, value, content type)
        r.text()?;
        r.bytes()?;
        Ok(r.bytes()?.to_vec())
    };
    items.iter().map(secret).collect()
}

fn kwallet(name: &str, kde: bool) -> Result<Vec<Vec<u8>>> {
    const APP: &str = "ezgi";
    let mut bus = Bus::connect()?;
    for version in ["6", "5"] {
        let (service, path) = (format!("org.kde.kwalletd{version}"), format!("/modules/kwalletd{version}"));
        let wallet = [&service[..], &path, "org.kde.KWallet"];
        // Elsewhere than in KDE asking would start the service, which greets the user with a setup window.
        let running = bus.call(DBUS, "NameHasOwner", "s", Args::default().text(&service), QUICK)?.u32()? == 1;
        if !running && !kde {
            continue;
        }
        let Ok(mut r) = bus.call(wallet, "networkWallet", "", Args::default(), QUICK) else { continue };
        let args = Args::default().text(&r.text()?).i64(0).text(APP);
        let handle = bus.call(wallet, "open", "sxs", args, PATIENT).with_context(shut)?.u32()?;
        ensure!(handle.cast_signed() >= 0, "{}", shut());
        let args = Args::default().u32(handle).text(&format!("{name} Keys")).text(&format!("{name} Safe Storage")).text(APP);
        let password = bus.call(wallet, "readPassword", "isss", args, PATIENT)?.text()?;
        if !password.is_empty() {
            return Ok(vec![password.into_bytes()]);
        }
    }
    bail!("{} {name}", tr("KWallet'ta tarayıcının anahtarı yok; tarayıcıyı bir kez açıp yeniden dene:", "KWallet has no key for the browser; open it once and try again:"))
}

// ---------- D-Bus, as little of it as the keyrings need ----------

/// Service, object path, interface.
type Target<'a> = [&'a str; 3];
const DBUS: Target = ["org.freedesktop.DBus", "/org/freedesktop/DBus", "org.freedesktop.DBus"];

struct Bus {
    sock: UnixStream,
    serial: u32,
}

/// Arguments in wire format. Object paths are written like strings.
#[derive(Default)]
struct Args(Vec<u8>);

impl Args {
    fn align(mut self, to: usize) -> Self {
        self.0.resize(self.0.len().next_multiple_of(to), 0);
        self
    }
    fn raw(mut self, b: &[u8]) -> Self {
        self.0.extend(b);
        self
    }
    fn u32(self, n: u32) -> Self {
        self.align(4).raw(&n.to_le_bytes())
    }
    fn i64(self, n: i64) -> Self {
        self.align(8).raw(&n.to_le_bytes())
    }
    fn text(self, s: &str) -> Self {
        self.u32(s.len() as u32).raw(s.as_bytes()).raw(&[0])
    }
    fn variant_text(self, s: &str) -> Self {
        self.raw(b"\x01s\0").text(s)
    }
    /// An array; `first` is the alignment of its items, whose padding does not count as length.
    fn array(self, first: usize, items: impl FnOnce(Self) -> Self) -> Self {
        let out = self.u32(0);
        let at = out.0.len() - 4;
        let out = out.align(first);
        let start = out.0.len();
        let mut out = items(out);
        let len = (out.0.len() - start) as u32;
        out.0[at..at + 4].copy_from_slice(&len.to_le_bytes());
        out
    }
    fn texts(self, list: &[String]) -> Self {
        self.array(4, |a| list.iter().fold(a, |a, s| a.text(s)))
    }
    fn pairs(self, list: &[(&str, &str)]) -> Self {
        self.array(8, |a| list.iter().fold(a, |a, (k, v)| a.align(8).text(k).text(v)))
    }
}

/// Reads values off a message; every length is checked.
struct Reply {
    data: Vec<u8>,
    at: usize,
}

impl Reply {
    fn take(&mut self, n: usize) -> Result<&[u8]> {
        let part = self.at.checked_add(n).and_then(|end| self.data.get(self.at..end)).context(tr("anahtarlıktan bozuk yanıt geldi", "the keyring sent a broken answer"))?;
        self.at += n;
        Ok(part)
    }
    fn align(&mut self, to: usize) {
        self.at = self.at.next_multiple_of(to);
    }
    fn u32(&mut self) -> Result<u32> {
        self.align(4);
        Ok(u32::from_le_bytes(self.take(4)?.try_into()?))
    }
    fn bytes(&mut self) -> Result<&[u8]> {
        let n = self.u32()? as usize;
        self.take(n)
    }
    fn text(&mut self) -> Result<String> {
        let s = String::from_utf8(self.bytes()?.to_vec()).map_err(|_| anyhow!("{}", tr("anahtarlıktan bozuk yanıt geldi", "the keyring sent a broken answer")))?;
        self.take(1)?;
        Ok(s)
    }
    fn signature(&mut self) -> Result<Vec<u8>> {
        let n = self.take(1)?[0] as usize;
        Ok(self.take(n + 1)?[..n].to_vec())
    }
    fn variant_text(&mut self) -> Result<String> {
        ensure!(self.signature()? == b"s", "{}", tr("anahtarlıktan bozuk yanıt geldi", "the keyring sent a broken answer"));
        self.text()
    }
    fn texts(&mut self) -> Result<Vec<String>> {
        let end = self.u32()? as usize + self.at;
        let mut out = vec![];
        while self.at < end {
            out.push(self.text()?);
        }
        Ok(out)
    }
}

struct Message {
    /// 2 reply, 3 error, 4 signal
    kind: u8,
    reply_to: u32,
    path: String,
    member: String,
    error: String,
    body: Reply,
}

impl Bus {
    fn connect() -> Result<Self> {
        let addresses = std::env::var("DBUS_SESSION_BUS_ADDRESS").or_else(|_| std::env::var("XDG_RUNTIME_DIR").map(|d| format!("unix:path={d}/bus"))).unwrap_or_default();
        let sock = addresses.split(';').filter_map(|a| a.strip_prefix("unix:")).flat_map(|a| a.split(',')).find_map(|part| match part.split_once('=')? {
            ("path", p) => UnixStream::connect(p).ok(),
            ("abstract", n) => UnixStream::connect_addr(&SocketAddr::from_abstract_name(n).ok()?).ok(),
            _ => None,
        });
        let mut bus = Bus { sock: sock.context(tr("masaüstü anahtarlığına ulaşılamadı; ezgi'yi masaüstü oturumunun içinden çalıştır", "could not reach the desktop keyring; run ezgi inside the desktop session"))?, serial: 0 };
        bus.sock.set_read_timeout(Some(QUICK))?;
        bus.sock.set_write_timeout(Some(QUICK))?;
        // The user id as text, and that in hexadecimal.
        let uid: String = std::fs::metadata("/proc/self")?.uid().to_string().bytes().map(|b| format!("{b:02x}")).collect();
        bus.sock.write_all(format!("\0AUTH EXTERNAL {uid}\r\n").as_bytes())?;
        let mut line = vec![];
        while !line.ends_with(b"\r\n") {
            let mut b = [0];
            bus.sock.read_exact(&mut b)?;
            line.push(b[0]);
        }
        ensure!(line.starts_with(b"OK"), "{}", tr("D-Bus oturumu bağlantıyı kabul etmedi", "D-Bus refused the connection"));
        bus.sock.write_all(b"BEGIN\r\n")?;
        bus.call(DBUS, "Hello", "", Args::default(), QUICK)?;
        Ok(bus)
    }

    fn send(&mut self, to: Target, member: &str, signature: &str, args: Args) -> Result<u32> {
        self.serial += 1;
        let head = Args::default().raw(b"l\x01\0\x01").u32(args.0.len() as u32).u32(self.serial).array(8, |a| {
            let fields = [(1, "o", to[1]), (2, "s", to[2]), (3, "s", member), (6, "s", to[0])];
            let a = fields.iter().fold(a, |a, (code, kind, v)| a.align(8).raw(&[*code, 1]).raw(kind.as_bytes()).raw(&[0]).text(v));
            if signature.is_empty() { a } else { a.align(8).raw(b"\x08\x01g\0").raw(&[signature.len() as u8]).raw(signature.as_bytes()).raw(&[0]) }
        });
        self.sock.write_all(&head.align(8).raw(&args.0).0)?;
        Ok(self.serial)
    }

    fn call(&mut self, to: Target, member: &str, signature: &str, args: Args, patience: Duration) -> Result<Reply> {
        let serial = self.send(to, member, signature, args)?;
        let m = self.wait(patience, |m| m.reply_to == serial)?;
        ensure!(m.kind == 2, "{} ({member}: {})", tr("anahtarlık isteği reddetti", "the keyring refused"), m.error);
        Ok(m.body)
    }

    fn wait(&mut self, patience: Duration, wanted: impl Fn(&Message) -> bool) -> Result<Message> {
        let until = Instant::now() + patience;
        loop {
            let left = until.saturating_duration_since(Instant::now());
            ensure!(!left.is_zero(), "{}", tr("anahtarlık yanıt vermedi", "the keyring did not answer"));
            self.sock.set_read_timeout(Some(left))?;
            let m = self.receive().map_err(|_| anyhow!("{}", tr("anahtarlık yanıt vermedi", "the keyring did not answer")))?;
            if wanted(&m) {
                return Ok(m);
            }
        }
    }

    fn receive(&mut self) -> Result<Message> {
        let mut head = [0; 16];
        self.sock.read_exact(&mut head)?;
        let number = |at: usize| u32::from_le_bytes([head[at], head[at + 1], head[at + 2], head[at + 3]]) as usize;
        let (body, fields) = (number(4), number(12));
        ensure!(head[0] == b'l' && body < 1 << 24 && fields < 1 << 24, "{}", tr("anahtarlıktan bozuk yanıt geldi", "the keyring sent a broken answer"));
        let mut data = vec![0; fields.next_multiple_of(8) + body];
        self.sock.read_exact(&mut data)?;
        let body = data.split_off(fields.next_multiple_of(8));
        let mut m = Message { kind: head[1], reply_to: 0, path: String::new(), member: String::new(), error: String::new(), body: Reply { data: body, at: 0 } };
        let mut r = Reply { data, at: 0 };
        while r.at < fields {
            r.align(8);
            let code = r.take(1)?[0];
            match (code, &r.signature()?[..]) {
                (1, b"o") => m.path = r.text()?,
                (3, b"s") => m.member = r.text()?,
                (4, b"s") => m.error = r.text()?,
                (5, b"u") => m.reply_to = r.u32()?,
                (_, b"s" | b"o") => drop(r.text()?),
                (_, b"g") => drop(r.signature()?),
                (_, b"u") => drop(r.u32()?),
                _ => bail!("{}", tr("anahtarlıktan bozuk yanıt geldi", "the keyring sent a broken answer")),
            }
        }
        Ok(m)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aes::cipher::BlockCipherEncrypt;

    fn encrypt(version: &str, password: &[u8], plain: &[u8]) -> Vec<u8> {
        let cipher = Aes128::new(&key(password).into());
        let pad = 16 - plain.len() % 16;
        let padded = [plain, &vec![pad as u8; pad]].concat();
        let mut before = [b' '; 16];
        let mut out = version.as_bytes().to_vec();
        for block in padded.as_chunks::<16>().0 {
            let mut b = std::array::from_fn(|i| block[i] ^ before[i]).into();
            cipher.encrypt_block(&mut b);
            before = b.into();
            out.extend(before);
        }
        out
    }

    #[test]
    fn key_matches_chromium() {
        // python3 -c "import hashlib; print(hashlib.pbkdf2_hmac('sha1', b'peanuts', b'saltysalt', 1, 16).hex())"
        assert_eq!(key(b"peanuts").map(|b| format!("{b:02x}")).concat(), "fd621fe5a2b402539dfa147ca9272778");
        assert_eq!(key(&[b'x'; 70]).map(|b| format!("{b:02x}")).concat(), "874326381a4ad8046b3869a747ca7d2c");
    }

    #[test]
    fn decrypts_only_with_the_right_key() {
        let passwords = [b"yanlis".to_vec(), b"dogru".to_vec()];
        let hashed = [&HOST_HASH[..], b"a value/of=20 chars."].concat();
        assert_eq!(decrypt(&encrypt("v11", b"dogru", b"kisa"), &passwords).as_deref(), Some("kisa"));
        assert_eq!(decrypt(&encrypt("v11", b"dogru", &hashed), &passwords).as_deref(), Some("a value/of=20 chars."));
        assert_eq!(decrypt(&encrypt("v10", b"peanuts", &hashed), &[]).as_deref(), Some("a value/of=20 chars."));
        assert_eq!(decrypt(&encrypt("v10", b"", b"bos parola"), &[]).as_deref(), Some("bos parola"));
        assert_eq!(decrypt(&encrypt("v11", b"dogru", &hashed), &passwords[..1]), None);
        // Valid padding, unreadable text; the hash of another host is unreadable too.
        assert_eq!(decrypt(&encrypt("v11", b"dogru", b"a\x01\xff"), &passwords), None);
        assert_eq!(decrypt(&encrypt("v11", b"dogru", &[&[0xab; 32][..], b"x"].concat()), &passwords), None);
        for broken in [&b""[..], b"v1", b"v10", b"v10abc", b"v99aaaaaaaaaaaaaaaa"] {
            assert_eq!(decrypt(broken, &passwords), None);
        }
    }

    #[test]
    fn wrong_keys_never_give_text() {
        let secret = encrypt("v11", b"dogru", b"0123456789");
        assert!((0..20_000u32).all(|n| decrypt(&secret, &[n.to_le_bytes().to_vec()]).is_none()));
    }

    fn profile(home: &Path, path: &str, sql: &str) -> PathBuf {
        let db = home.join(path);
        std::fs::create_dir_all(db.parent().unwrap()).unwrap();
        Connection::open(&db).unwrap().execute_batch(sql).unwrap();
        db.parent().unwrap().into()
    }

    #[test]
    fn reads_chromium_profiles() {
        let home = Private::new().unwrap();
        let hex = |v: Vec<u8>| v.iter().map(|b| format!("{b:02x}")).collect::<String>();
        let table = "CREATE TABLE cookies (host_key TEXT, name TEXT, value TEXT, encrypted_value BLOB, path TEXT, top_frame_site_key TEXT);";
        let sql = format!(
            "{table} INSERT INTO cookies VALUES
            ('.youtube.com', 'SAPISID', '', x'{}', '/', ''), ('.youtube.com', 'PREF', 'duz', x'', '/', ''),
            ('.youtube.com', 'SID', '', x'{}', '/', ''), ('.youtube.com', 'SID', 'gomulu', x'', '/', 'https://x.com'),
            ('.youtube.com', 'YSC', 'uc', x'', '/', 'https://youtube.com'),
            ('.bank.com', 'x', 'gizli', x'', '/', '');",
            hex(encrypt("v10", b"peanuts", &[&HOST_HASH[..], b"bir"].concat())),
            hex(encrypt("v11", b"", b"iki")),
        );
        let p = profile(&home.0, ".var/app/com.brave.Browser/config/BraveSoftware/Brave-Browser/Profile 1/Cookies", &sql);
        let empty = profile(&home.0, ".config/opera/Cookies", table);
        let helium = profile(&home.0, ".config/net.imput.helium/Default/Cookies", &sql);
        let want = [("SAPISID", "bir"), ("PREF", "duz"), ("SID", "iki"), ("YSC", "uc")].map(|(n, v)| (n.to_string(), v.to_string()));
        for spec in ["brave".to_string(), "helium".into(), "brave:Profile 1".into(), format!("brave+gnomekeyring:{}", p.display())] {
            assert_eq!(read(&home.0, &spec).unwrap(), want);
        }
        let mut all = browsers(&home.0);
        all.sort();
        assert_eq!(all, [format!("brave:{}", p.display()), format!("helium:{}", helium.display()), format!("opera:{}", empty.display())]);
        assert!(read(&home.0, "opera").unwrap_err().to_string().contains("no YouTube session"));
        assert!(read(&home.0, "chrome").unwrap_err().to_string().contains("not found"));
        assert!(read(&home.0, "safari").unwrap_err().to_string().contains("not supported"));
    }

    #[test]
    fn reads_a_running_firefox() {
        let home = Private::new().unwrap();
        let p = profile(&home.0, "snap/firefox/common/.mozilla/firefox/ab.default/cookies.sqlite", "PRAGMA journal_mode = WAL");
        // Still open, so the rows are only in the -wal file.
        let running = Connection::open(p.join("cookies.sqlite")).unwrap();
        let sql = "CREATE TABLE moz_cookies (originAttributes TEXT, name TEXT, value TEXT, host TEXT, path TEXT, expiry INTEGER DEFAULT 9999999999);
            INSERT INTO moz_cookies (originAttributes, name, value, host, path) VALUES ('', 'PREF', 'a', '.youtube.com', '/'), ('^userContextId=2', 'SAPISID', 'b', '.youtube.com', '/'),
            ('^partitionKey=%28https%2Cx.com%29', 'SAPISID', 'c', '.youtube.com', '/'), ('', 'SAPISID', 'd', '.bank.com', '/'),
            ('^userContextId=2&partitionKey=%28https%2Cyoutube.com%29', 'YSC', 'f', '.youtube.com', '/');
            INSERT INTO moz_cookies VALUES ('^userContextId=2', 'ST-1', 'x', '.youtube.com', '/', 1700000000), ('^userContextId=2', 'ST-2', 'y', '.youtube.com', '/', 1700000000000),
            ('^userContextId=2', 'new', 'g', '.youtube.com', '/', 9999999999000);";
        running.execute_batch(sql).unwrap();
        assert!(p.join("cookies.sqlite-wal").metadata().unwrap().len() > 0);
        let values = |spec| read(&home.0, spec).unwrap().into_iter().map(|c| c.1).collect::<String>();
        assert_eq!(values("firefox"), "bfg");
        running.execute("INSERT INTO moz_cookies (originAttributes, name, value, host, path) VALUES ('', 'SAPISID', 'e', '.youtube.com', '/')", []).unwrap();
        assert_eq!(values("firefox:ab.default"), "ae");
    }

    #[test]
    fn copies_are_deleted() {
        let dir = Private::new().unwrap();
        let path = dir.0.clone();
        assert_eq!(path.metadata().unwrap().mode() & 0o777, 0o700);
        std::fs::write(path.join("db"), "x").unwrap();
        drop(dir);
        assert!(!path.exists());
    }

    #[test]
    fn dbus_values_survive_the_wire() {
        let a = Args::default().variant_text("x").texts(&["/a".into(), "/bc".into()]).pairs(&[("k", "v")]).u32(7);
        let mut r = Reply { data: a.0, at: 0 };
        assert_eq!((r.variant_text().unwrap().as_str(), r.texts().unwrap()), ("x", vec!["/a".to_string(), "/bc".into()]));
        // The length of an array leaves out the padding before its first item.
        assert_eq!(r.u32().unwrap(), 14);
        r.align(8);
        assert_eq!((r.text().unwrap().as_str(), r.text().unwrap().as_str(), r.u32().unwrap()), ("k", "v", 7));
        assert!(r.u32().is_err());
        assert!(Reply { data: vec![0xff; 8], at: 0 }.texts().is_err());
    }
}
