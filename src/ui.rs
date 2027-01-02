//! Everything around the lyrics, made of the same things as they are: poster letters, strips of
//! the cover's colours and dark ink.
use crate::feel::Kind;
use crate::stage::upper;
use crate::{App, Face, Hit, VIEWS, View, stage, tr};
use image::RgbImage;
use ratatui::Frame;
use ratatui::buffer::Buffer;
use ratatui::crossterm::event::KeyCode;
use ratatui::layout::{Alignment, Constraint, Layout, Rect};
use ratatui::style::{Color, Style, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph, Wrap};

// Not the theme's white: that may be any colour.
const WHITE: Color = Color::Rgb(255, 255, 255);
const COVER: u16 = 18; // columns; a row is two pixels tall
const CARD: u16 = COVER + 2;
const SHELF: u16 = COVER / 2 + 4;

/// Move `top` just enough to show `at`.
fn follow(top: &mut usize, at: usize, len: usize, fit: usize) {
    let fit = fit.max(1);
    *top = (*top).clamp((at + 1).saturating_sub(fit), at).min(len.saturating_sub(fit));
}

pub fn draw(f: &mut Frame, a: &mut App) {
    a.hits.clear();
    let art = a.current().map(|t| t.art.clone()).unwrap_or_default();
    let cover = a.cover(&art, 128);
    a.stage.tint(cover.as_deref(), &art);
    let k = a.stage.inks();
    f.render_widget(Block::new().style(Style::new().fg(k.paper).bg(k.ground)), f.area());
    // One row for the player with the shape of the song above it, and one for the keys, if they
    // are wanted and there is room.
    let keys = !a.st.hide_keys && f.area().height >= 16;
    let [whole, bar] = Layout::vertical([Constraint::Min(0), Constraint::Length(if a.full { 0 } else { 2 + keys as u16 })]).areas(f.area());
    let main = whole.inner(ratatui::layout::Margin::new(2, 1));
    match a.face() {
        Face::Player if a.on_stage() => show(f, a, whole),
        Face::Player => playing(f, a, main),
        Face::Shelves => home(f, a, main),
        Face::Folders => folders(f, a, main),
        Face::Songs => list(f, a, main),
    }
    if !a.full {
        player(f, a, bar);
    } else if let Some((s, _)) = &a.toast {
        f.render_widget(Line::from(format!(" {s} ").fg(k.ink).bg(k.strip).bold()), Rect { y: whole.bottom().saturating_sub(1), height: 1, ..whole }.intersection(whole));
    }
}

/// In capitals, for text in the language of the interface.
fn caps(s: &str) -> String {
    upper(s, tr("tr", "") == "tr")
}

/// A strip of paper a row high, with half a row more above and below if `tall`. The first
/// `done` columns are of colour `on`, the rest of `off`.
fn strip(buf: &mut Buffer, r: Rect, done: u16, on: Color, off: Color, tall: bool) {
    for x in 0..r.width {
        let color = if x < done { on } else { off };
        let mut put = |y: Option<u16>, sign: char| {
            if let Some(c) = y.and_then(|y| buf.cell_mut((r.x + x, y))) {
                if sign == ' ' { c.set_char(' ').set_bg(color) } else { c.set_char(sign).set_fg(color) };
            }
        };
        put(Some(r.y), ' ');
        if tall {
            put(r.y.checked_sub(1), '▄');
            put(Some(r.y + 1), '▀');
        }
    }
}

/// The name of a page, big if there is room, and a word on what can be done. Gives what is left.
fn title(f: &mut Frame, a: &mut App, r: Rect, name: &str, hint: &str, cursor: bool) -> Rect {
    let k = a.stage.inks();
    let coarse = a.coarse();
    let big = Rect::new(r.x, r.y, r.width, 5);
    let hollow = a.view == View::Search && a.query.is_empty() && !a.typing;
    let small = Line::from(vec![name.to_string().fg(k.strip).bold(), if cursor { "█" } else { "" }.fg(k.strip), format!("   {hint}").fg(k.dim)]);
    if r.height < 18 || !a.stage.headline(f.buffer_mut(), big, name, k.strip, k.ground, hollow, cursor, coarse) {
        f.render_widget(small, Rect { height: 1, ..r }.intersection(r));
        return Rect::new(r.x, r.y + 2, r.width, r.height.saturating_sub(2)).intersection(r);
    }
    f.render_widget(Line::from(hint.to_string().fg(k.dim)), Rect::new(r.x, r.y + 5, r.width, 1));
    Rect::new(r.x, r.y + 7, r.width, r.height - 7)
}

/// Draw a cover that is two dots wide and four tall for every character.
fn paint(buf: &mut Buffer, r: Rect, img: Option<&RgbImage>, coarse: bool) {
    let r = r.intersection(buf.area);
    for y in 0..r.height {
        for x in 0..r.width {
            let c = &mut buf[(r.x + x, r.y + y)];
            let dot = |k: u32| img.and_then(|i| i.get_pixel_checked(x as u32 * 2 + k % 2, y as u32 * 4 + k / 2)).map(|p| p.0.map(f32::from));
            if dot(7).is_none() {
                c.set_char(' ').set_bg(Color::Rgb(40, 40, 46));
                continue;
            }
            stage::fit(c, &std::array::from_fn(|k| dot(k as u32).unwrap_or_default()), coarse, 2.0);
        }
    }
}

fn home(f: &mut Frame, a: &mut App, mut r: Rect) {
    let k = a.stage.inks();
    if let Some(name) = a.open().map(caps) {
        let rest = title(f, a, r, &name, tr("Esc geri", "Esc back"), false);
        a.hits.push((Rect::new(r.x, r.y, r.width, rest.y - r.y).intersection(r), Hit::Key(KeyCode::Esc)));
        r = rest;
    }
    if a.shelves().is_empty() {
        f.render_widget(Paragraph::new(tr("YouTube Music yükleniyor…\n\n/ ile bir şarkı ara.", "Loading YouTube Music…\n\nPress / to search.")).fg(k.dim), r);
        return;
    }
    let (row, col) = a.home_at;
    let fit = (r.height / SHELF).max(1) as usize;
    let across = (r.width / CARD).max(1) as usize;
    a.home_fit = (fit, across);
    let count = a.shelves().len();
    follow(&mut a.home_top, row, count, fit);
    let first = a.home_top;
    // In a low window the names matter more than whole covers.
    let tall = if r.height < SHELF { (COVER / 2).min(r.height.saturating_sub(3)) } else { COVER / 2 };
    // One more than fits: a cut-off shelf shows there is more below.
    for i in first..count.min(first + fit + 1) {
        let y = r.y + (i - first) as u16 * SHELF;
        if y >= r.bottom() {
            break;
        }
        let s = &mut a.shelves()[i];
        let len = s.cards.len();
        if i == row {
            follow(&mut s.from, col, len, across);
        }
        let from = s.from.min(len.saturating_sub(across));
        let arrow = |on: bool, c: &'static str| if on { c.fg(k.strip).bold() } else { c.fg(k.empty) };
        let title = format!(" {} ", caps(&s.title));
        let shown: Vec<_> = s.cards.iter().skip(from).take(across).cloned().collect();
        let x = r.x + Line::from(title.as_str()).width() as u16;
        let name = if i == row { title.fg(k.ink).bg(k.strip).bold() } else { title.fg(k.paper).bg(k.empty).bold() };
        let head = Line::from(vec![name, arrow(from > 0, "  ‹ "), arrow(len > from + across, " › ")]);
        f.render_widget(head, Rect::new(r.x, y, r.width, 1));
        a.hits.push((Rect::new(r.x, y, r.width, SHELF).intersection(r), Hit::Shelf(i, 0)));
        a.hits.push((Rect::new(x, y, 4, 1).intersection(r), Hit::Shelf(i, -1)));
        a.hits.push((Rect::new(x + 4, y, 3, 1).intersection(r), Hit::Shelf(i, 1)));
        for (n, card) in shown.into_iter().enumerate() {
            let on = i == row && from + n == col;
            let x = r.x + n as u16 * CARD;
            let clip = |y: u16, h: u16| Rect::new(x, y, COVER, h).intersection(r);
            a.hits.push((clip(y + 1, tall + 2), Hit::Card(i, from + n)));
            let cover = a.cover(card.art(), COVER as u32 * 2);
            paint(f.buffer_mut(), clip(y + 1, tall), cover.as_deref(), a.coarse());
            let style = if on { Style::new().fg(k.ink).bg(k.strip).bold() } else { Style::new().bold() };
            f.render_widget(Paragraph::new(Line::styled(card.title(), style)).style(style), clip(y + 1 + tall, 1));
            f.render_widget(Paragraph::new(card.sub()).fg(k.dim), clip(y + 2 + tall, 1));
        }
    }
}

fn folders(f: &mut Frame, a: &mut App, r: Rect) {
    let k = a.stage.inks();
    let hint = match (a.logged_in, a.synced) {
        _ if a.connecting => tr("oturum aranıyor…", "looking for a session…").into(),
        (false, _) => tr("tarayıcındaki YouTube Music oturumuyla bağlan", "connect with the YouTube Music session of your browser").into(),
        (true, s) => {
            let how = match s {
                _ if a.syncing => tr("eşitleniyor…", "syncing…").into(),
                Some((_, false)) | None => tr("eşitlenemedi, yeniden denenecek", "could not sync, will try again").into(),
                Some((at, _)) if at.elapsed().as_secs() < 60 => tr("az önce eşitlendi", "synced just now").into(),
                Some((at, _)) => format!("{} {}", at.elapsed().as_secs() / 60, tr("dk önce eşitlendi", "min since the last sync")),
            };
            format!("{} · {how}", a.st.account.as_deref().unwrap_or("YouTube Music"))
        }
    };
    let r = title(f, a, r, &caps(tr("Kitaplık", "Library")), &hint, false);
    let names = a.folders();
    let step = if names.len() * 2 <= r.height as usize { 2 } else { 1 };
    a.page = r.height as usize / step;
    follow(&mut a.top, a.folder, names.len(), a.page);
    for (n, (i, name)) in names.into_iter().enumerate().skip(a.top).take(a.page).enumerate() {
        let name = format!(" {} ", caps(&name));
        let row = Rect::new(r.x, r.y + (n * step) as u16, r.width, 1).intersection(r);
        a.hits.push((row, Hit::Row(i)));
        let on = i == a.folder;
        if on {
            let wide = (Line::from(name.as_str()).width() as u16 + 2).min(row.width);
            strip(f.buffer_mut(), Rect { width: wide, ..row }, wide, k.strip, k.strip, step == 2);
        }
        f.render_widget(Line::from(format!(" {name}").fg(if on { k.ink } else { k.paper }).bold()), row);
    }
}

fn list(f: &mut Frame, a: &mut App, r: Rect) {
    let k = a.stage.inks();
    let (name, hint) = match (a.open(), a.view) {
        (Some(t), _) => (caps(t), tr("Esc geri", "Esc back")),
        (_, View::Search) if a.typing => (caps(&a.query), tr("Enter ara", "Enter search")),
        (_, View::Search) if a.query.is_empty() => (caps(tr("Ara", "Search")), tr("/ aramaya başla", "/ start searching")),
        (_, View::Search) if a.searching => (caps(&a.query), tr("aranıyor…", "searching…")),
        (_, View::Search) => (caps(&a.query), tr("/ yeni arama", "/ search again")),
        _ => (caps(tr("Sıradaki", "Queue")), tr("∞ YouTube Music radyosu", "∞ YouTube Music radio")),
    };
    let body = title(f, a, r, &name, hint, a.typing);
    let head = Rect::new(r.x, r.y, r.width, body.y - r.y).intersection(r);
    let key = if a.open().is_some() { Some(KeyCode::Esc) } else { (a.view == View::Search).then_some(KeyCode::Char('/')) };
    a.hits.extend(key.map(|k| (head, Hit::Key(k))));
    let count = a.tracks().len();
    if count == 0 {
        f.render_widget(Paragraph::new(if a.view == View::Search { "" } else { tr("Burada henüz bir şey yok.", "Nothing here yet.") }).fg(k.dim), body);
        return;
    }
    let h = body.height as usize;
    a.page = h;
    follow(&mut a.top, a.sel, count, h);
    let from = a.top;
    let tracks: Vec<_> = a.tracks().into_iter().skip(from).take(h).cloned().collect();
    let playing = a.current().map(|t| t.id.clone());
    for (n, t) in tracks.iter().enumerate() {
        let i = from + n;
        let row = Rect::new(body.x, body.y + n as u16, body.width, 1);
        let on = i == a.sel && !a.typing;
        let base = if on { Style::new().fg(k.ink).bg(k.strip).bold() } else { Style::new() };
        let soft = if on { base } else { Style::new().fg(k.dim) };
        f.render_widget(Block::new().style(base), row);
        let [mark, name, artist, album, time] =
            Layout::horizontal([Constraint::Length(4), Constraint::Fill(4), Constraint::Fill(3), Constraint::Fill(3), Constraint::Length(6)]).spacing(1).areas(row);
        a.hits.push((row, Hit::Row(i)));
        a.hits.push((mark, Hit::Heart(i)));
        let current = if a.view == View::Queue { a.pos == Some(i) } else { playing.as_deref() == Some(&t.id) };
        let auto = a.view == View::Queue && a.q[i].auto;
        let m = if current { " ▶" } else if auto { " ∞" } else if a.st.liked.contains(&t.id) { " ♥" } else { "" };
        f.render_widget(Span::styled(m, if on { base } else { Style::new().fg(k.strip) }), mark);
        f.render_widget(Span::styled(&t.title, if current && !on { base.fg(k.strip).bold() } else { base }), name);
        f.render_widget(Span::styled(&t.artist, soft), artist);
        f.render_widget(Span::styled(&t.album, soft), album);
        f.render_widget(Line::styled(clock(t.secs as f64), soft).alignment(Alignment::Right), time);
    }
}

/// Words to read while nobody knows yet when they are sung.
fn playing(f: &mut Frame, a: &mut App, r: Rect) {
    let k = a.stage.inks();
    let Some(t) = a.current().cloned() else {
        f.render_widget(Paragraph::new(tr("Çalan bir şey yok. / ile ara.", "Nothing is playing. Press / to search.")).fg(k.dim), r);
        return;
    };
    let wide = r.width >= 60;
    // A narrow window has room for the words only; the bar names the song.
    let size = if wide { (r.width * 2 / 5).min(r.height.saturating_sub(4) * 2) / 2 * 2 } else { 0 };
    let img = a.cover(&t.art, size.max(COVER) as u32 * 2);
    let mut words = r;
    if wide {
        let cover = Rect::new(r.x, r.y, size, size / 2);
        paint(f.buffer_mut(), cover, img.as_deref(), a.coarse());
        let heart = if a.st.liked.contains(&t.id) { " ♥" } else { "" };
        let info = vec![Line::from(vec![song_caps(a, &t.title).fg(k.strip).bold(), heart.fg(k.strip)]), Line::from(t.artist), Line::from(t.album.fg(k.dim))];
        f.render_widget(Paragraph::new(info), Rect::new(r.x, cover.bottom() + 1, size, 3).intersection(r));
        words = Rect::new(r.x + size + 4, r.y, r.width.saturating_sub(size + 4), r.height);
    }
    let lyrics = a.latin.as_ref().unwrap_or(&a.lyrics);
    let lines = lyrics.to_read().unwrap_or(&lyrics.lines);
    if lines.is_empty() {
        f.render_widget(Paragraph::new(tr("Söz bulunamadı.", "No lyrics found.")).fg(k.dim), words);
    } else {
        // The page moves along with the song.
        if a.timing {
            f.render_widget(Paragraph::new(Span::styled(if a.lyrics.lines.is_empty() { tr("  OLASI SÖZLER, DİNLENİYOR  ", "  POSSIBLE LYRICS, LISTENING  ") } else { tr("  SÖZLER DİNLENEREK ZAMANLANIYOR  ", "  TIMING THE LYRICS BY EAR  ") }, Style::new().fg(k.ink).bg(k.strip).bold())), Rect { height: 1, ..words }.intersection(words));
            words = Rect { y: words.y + 2, height: words.height.saturating_sub(2), ..words }.intersection(r);
        }
        let text: Vec<Line> = lines.iter().map(|l| Line::from(l.text.as_str())).collect();
        let tall: usize = text.iter().map(|l| l.width().div_ceil(words.width.max(1) as usize).max(1)).sum();
        let gone = (a.clock() / a.dur.max(1.0)).clamp(0.0, 1.0);
        let top = (tall + 1).saturating_sub(words.height as usize) as f64 * gone;
        f.render_widget(Paragraph::new(text).wrap(Wrap { trim: true }).scroll((top as u16, 0)), words);
    }
}

/// The moving page: poster lyrics, or the record while nobody sings or if it was switched on.
fn show(f: &mut Frame, a: &mut App, r: Rect) {
    a.hits.push((r, Hit::Key(KeyCode::Char(' '))));
    let track = a.current().cloned();
    let art = track.as_ref().map(|t| t.art.clone()).unwrap_or_default();
    let cover = a.cover(&art, 128);
    let t = if track.is_some() { a.lyric_clock() } else { 0.0 };
    let db = a.levels(a.clock());
    let coarse = a.coarse();
    a.stage.motion = a.feel().0.motion();
    let cues = if a.st.record { &[][..] } else { &a.cues };
    a.stage.draw(f.buffer_mut(), r, t, cues, db, cover.as_deref(), &art, coarse);
    let mut write = |row: u16, s: &str, style: Style| {
        let wide = (Line::from(s).width() as u16).min(r.width);
        let at = Rect::new(r.x + (r.width - wide) / 2, r.y + row, wide, 1).intersection(r);
        f.render_widget(Line::styled(s, style), at);
    };
    let k = a.stage.inks();
    let bold = Style::new().fg(WHITE).bold();
    let soft = Style::new().fg(Color::Rgb(205, 205, 210));
    let Some(track) = track else {
        write(r.height * 5 / 6, tr("Çalan bir şey yok. / ile ara.", "Nothing is playing. Press / to search."), bold);
        return;
    };
    if let Some((ink, paper)) = a.stage.print.filter(|_| r.height > 12) {
        let style = Style::new().fg(ink).bg(paper).bold();
        let row = Rect::new(r.x + 3, r.bottom() - 2, r.width.saturating_sub(6), 1);
        let half = Layout::horizontal([Constraint::Fill(1); 2]).spacing(2).split(row);
        for (text, at, right) in [(&track.title, half[0], false), (&track.artist, half[1], true)] {
            let wide = (Line::from(text.as_str()).width() as u16).min(at.width);
            let x = if right { at.right() - wide } else { at.x };
            f.render_widget(Line::styled(text.as_str(), style), Rect::new(x, at.y, wide, 1));
        }
    } else if stage::rest(cues, t).0 > 0.7 {
        write(r.height * 5 / 6, &format!("  {}  ", song_caps(a, &track.title)), Style::new().fg(k.ink).bg(k.strip).bold());
        write(r.height * 5 / 6 + 1, &track.artist, soft);
    } else if let Some(words) = stage::at(cues, t).and_then(|c| c.plain()) {
        write(r.height / 2, &words, bold);
    }
}

/// Capitals the way the language of the song has them.
fn song_caps(a: &App, s: &str) -> String {
    upper(s, a.lyrics.lang == "tr" || s.contains(['ğ', 'ı', 'ş', 'İ', 'Ğ', 'Ş']))
}

pub fn feel_name(k: Kind) -> &'static str {
    match k {
        Kind::Calm => tr("SAKİN", "CALM"),
        Kind::Flow => tr("AKICI", "FLOW"),
        Kind::Dance => tr("KIVRAK", "DANCE"),
        Kind::Hard => tr("SERT", "HARD"),
    }
}

/// Eighths of a cell, from the bottom.
const PART: [char; 9] = [' ', '▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];

/// All in one row: buttons, the pages, the song as a strip that fills up, the volume and switches.
fn player(f: &mut Frame, a: &mut App, r: Rect) {
    let k = a.stage.inks();
    let mut hits = vec![];
    let line = Rect::new(r.x + 1, r.y + 1, r.width.saturating_sub(2), 1).intersection(r);
    if line.is_empty() {
        return;
    }
    let key = |c: char| Hit::Key(KeyCode::Char(c));
    let track = a.current().cloned();
    let state = if a.loading { "◌" } else if a.paused || track.is_none() { "▶" } else { "‖" };
    let heart = if track.as_ref().is_some_and(|t| a.st.liked.contains(&t.id)) { " ♥ " } else { " ♡ " };
    // A switch with two sides; the one that is on is lit.
    let [poster, record] = [tr("AFİŞ", "POSTER"), tr("PLAK", "RECORD")].map(|s| format!("{s:^8}"));
    let lit = |on: bool| if on { (k.ink, k.strip) } else { (k.dim, k.ground) };
    let (off, on) = (lit(!a.st.record), lit(a.st.record));
    // How the song moves, as a small picture, a word and its tempo.
    let (feel, own) = a.feel();
    let sign = match feel.kind {
        Kind::Calm => "▁▂▃▂▁",
        Kind::Flow => "▂▄▆▄▂",
        Kind::Dance => "▆▂▆▂▆",
        Kind::Hard => "█▃█▇█",
    };
    let feel = format!(" {sign} {:<6} {:>3} ", feel_name(feel.kind), feel.bpm.map_or(String::new(), |b| format!("{b:.0}")));
    // What does not fit is left out; every one of these has a key as well.
    let names = [tr("Şimdi Dinle", "Listen now"), tr("Ara", "Search"), tr("Çalan", "Playing"), tr("Sıradaki", "Queue"), tr("Kitaplık", "Library")];
    let tabs: Vec<(View, String)> = VIEWS.into_iter().zip(names).enumerate().filter(|_| !a.st.hide_menu && line.width >= 80).map(|(i, (v, name))| {
        // Without room for all the names, the others are numbers: the keys that open them.
        (v, if line.width >= 140 || v == a.view { format!(" {} ", caps(name)) } else { format!(" {} ", i + 1) })
    }).collect();
    let wide = line.width - tabs.iter().map(|t| Line::from(t.1.as_str()).width() as u16).sum::<u16>();
    let left = [(" |◀ ", k.paper, k.ground, key('p')), (&*format!("  {state}  "), k.ink, k.other, key(' ')), (" ▶| ", k.paper, k.ground, key('n'))];
    let right = [("l", heart, k.strip, k.ground, Hit::LikeCurrent, 40), ("v", "            ", k.paper, k.empty, Hit::Volume, 64), ("feel", &*feel, if own { k.other } else { k.dim }, k.ground, key('e'), 112), ("poster", &*poster, off.0, off.1, Hit::Record(false), 84), ("record", &*record, on.0, on.1, Hit::Record(true), 84), ("h", " ? ", k.dim, k.ground, key('h'), 84)];
    let mut tile = |x: u16, text: &str, fg: Color, bg: Color, hit: Hit| {
        let at = Rect::new(x, line.y, Line::from(text).width() as u16, 1).intersection(line);
        strip(f.buffer_mut(), at, at.width, bg, bg, false);
        f.render_widget(Line::from(text.fg(fg).bg(bg).bold()), at);
        hits.push((Rect { y: r.y, height: 2, ..at }.intersection(r), hit));
        at
    };
    let mut x = line.x;
    for (text, fg, bg, hit) in left {
        x = tile(x, text, fg, bg, hit).right();
    }
    if line.width >= 80 {
        x = tile(x + 1, " ≡ ", k.dim, k.ground, key('m')).right();
    }
    for (v, name) in &tabs {
        let (fg, bg) = if *v == a.view { (k.ink, k.strip) } else { (k.dim, k.ground) };
        x = tile(x, name, fg, bg, Hit::View(*v)).right();
    }
    let mut end = line.right();
    let mut level = None;
    for (id, text, fg, bg, hit, _) in right.into_iter().rev().filter(|b| wide >= b.5) {
        let at = tile(end.saturating_sub(Line::from(text).width() as u16), text, fg, bg, hit);
        if id == "v" {
            level = Some(at);
        }
        end = at.x;
    }
    if let Some(at) = level {
        // The volume is a strip too.
        let full = (a.st.volume as f64 / 100.0 * at.width as f64).round() as u16;
        strip(f.buffer_mut(), at, full, k.strip, k.empty, false);
        ink(f.buffer_mut(), Rect { x: at.x + 1, width: at.width.saturating_sub(1), ..at }, &format!("{} {}", tr("SES", "VOL"), a.st.volume), (at.x + full, &k), true);
    }
    // The song: as tall as it is loud there.
    let song = Rect::new(x + 1, line.y, end.saturating_sub(x + 2), 1).intersection(line);
    let time = a.scrub.unwrap_or_else(|| a.clock());
    let ratio = if a.dur > 0.0 && track.is_some() { (time / a.dur).clamp(0.0, 1.0) } else { 0.0 };
    let done = (ratio * song.width as f64).round() as u16;
    for (i, loud) in a.wave(song.width as usize).iter().enumerate() {
        let i = i as u16;
        let color = if i < done { k.strip } else { k.empty };
        let tall = (loud * 5.99) as usize;
        let buf = f.buffer_mut();
        buf[(song.x + i, song.y)].set_char(' ').set_bg(color);
        if let Some(c) = buf.cell_mut((song.x + i, song.y - 1)) {
            c.set_char(PART[tall]).set_fg(color).set_bg(k.ground);
        }
    }
    let edge = (song.x + done, &k);
    let inner = Rect { x: song.x + 1, width: song.width.saturating_sub(2), ..song };
    if let Some((s, _)) = &a.toast {
        ink(f.buffer_mut(), inner, s, edge, true);
    } else if let Some(t) = track {
        hits.push((Rect { y: r.y, height: 2, ..song }.intersection(r), Hit::Seek));
        let total = clock(a.dur);
        let room = inner.width.saturating_sub(total.len() as u16 + 2);
        let name = format!("{}   {}", clock(time), song_caps(a, &t.title));
        let wide = (Line::from(name.as_str()).width() as u16).min(room);
        ink(f.buffer_mut(), Rect { width: wide, ..inner }, &name, edge, true);
        ink(f.buffer_mut(), Rect { x: inner.x + wide + 3, width: room.saturating_sub(wide + 3), ..inner }, &t.artist, edge, false);
        ink(f.buffer_mut(), Rect { x: inner.right().saturating_sub(total.len() as u16), width: total.len() as u16, ..inner }.intersection(inner), &total, edge, true);
    }
    let help = Rect::new(r.x + 1, r.y + 2, r.width.saturating_sub(2), 1).intersection(r);
    let keys = [("⏎", tr("çal", "play"), KeyCode::Enter), ("b", tr("beğen", "like"), KeyCode::Char('b')), ("a", tr("sıraya ekle", "queue"), KeyCode::Char('a')), ("/", tr("ara", "search"), KeyCode::Char('/')), ("s", if a.view == View::Playing { tr("afiş/plak", "poster/record") } else { tr("sözler", "lyrics") }, KeyCode::Char('s')), ("e", tr("hava", "feel"), KeyCode::Char('e')), ("r", if a.st.romaji { tr("japonca", "japanese") } else { "romaji" }, KeyCode::Char('r')), ("[", "", KeyCode::Char('[')), ("]", tr("söz kaydır", "shift lyrics"), KeyCode::Char(']')), (",", "", KeyCode::Char(',')), (".", tr("sar", "seek"), KeyCode::Char('.')), ("f", tr("tam ekran", "full"), KeyCode::Char('f')), ("m", tr("menü", "menu"), KeyCode::Char('m')), ("h", tr("gizle", "hide"), KeyCode::Char('h')), ("q", tr("çık", "quit"), KeyCode::Char('q'))];
    let keys = keys.into_iter().filter(|k| k.0 != "r" || a.japanese);
    let parts = keys.flat_map(|(key, what, code)| [(key.fg(k.strip).bold(), Some(Hit::Key(code))), (if what.is_empty() { " ".into() } else { format!(" {what}   ").fg(k.dim) }, Some(Hit::Key(code)))]).collect();
    buttons(f, &mut hits, help, parts);
    a.hits.extend(hits);
}

/// Write on a strip: ink on the full part, which ends at column `edge.0`, paper on the rest.
fn ink(buf: &mut Buffer, at: Rect, s: &str, edge: (u16, &stage::Inks), bold: bool) {
    let at = at.intersection(buf.area);
    if at.is_empty() {
        return;
    }
    buf.set_stringn(at.x, at.y, s, at.width as usize, if bold { Style::new().bold() } else { Style::new() });
    for x in at.x..at.right() {
        buf[(x, at.y)].set_fg(if x < edge.0 { edge.1.ink } else { edge.1.paper });
    }
}

fn buttons(f: &mut Frame, hits: &mut Vec<(Rect, Hit)>, r: Rect, parts: Vec<(Span, Option<Hit>)>) {
    let mut x = r.x;
    for (s, hit) in parts {
        // Nothing is cut in half; the spaces after a word do not count.
        if x + Line::from(s.content.trim_end()).width() as u16 > r.right() {
            break;
        }
        let here = Rect::new(x, r.y, s.width() as u16, 1).intersection(r);
        x += s.width() as u16;
        hits.extend(hit.map(|h| (here, h)));
        f.render_widget(s, here);
    }
}

fn clock(s: f64) -> String {
    let s = s.max(0.0) as u64;
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_strip_ends_where_the_song_is() {
        let mut b = Buffer::empty(Rect::new(0, 0, 10, 3));
        let (on, off) = (Color::Rgb(9, 9, 9), Color::Rgb(1, 1, 1));
        strip(&mut b, Rect::new(0, 1, 10, 1), 4, on, off, true);
        assert_eq!((b[(3, 1)].bg, b[(4, 1)].bg, b[(3, 0)].fg, b[(4, 2)].fg), (on, off, on, off));
        // Never outside the window.
        strip(&mut b, Rect::new(5, 0, 10, 1), 10, on, off, true);
    }
}
