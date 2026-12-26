//! Everything around the lyrics, made of the same things as they are: poster letters, strips of
//! the cover's colours and dark ink.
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
    // Three rows for the player and one for the keys, if they are wanted and there is room.
    let keys = !a.st.hide_keys && f.area().height >= 16;
    let [top, bar] = Layout::vertical([Constraint::Min(0), Constraint::Length(if a.full { 0 } else { 3 + keys as u16 })]).areas(f.area());
    let side_w = if top.width < 70 || a.st.hide_menu || a.full { 0 } else { 20 };
    let [side, main] = Layout::horizontal([Constraint::Length(side_w), Constraint::Min(0)]).areas(top);
    sidebar(f, a, side);
    let whole = main;
    let main = main.inner(ratatui::layout::Margin::new(2, 1));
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
        f.render_widget(Line::from(format!(" {s} ").fg(k.ink).bg(k.strip).bold()), Rect { y: top.bottom().saturating_sub(1), height: 1, ..top }.intersection(top));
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

fn sidebar(f: &mut Frame, a: &mut App, r: Rect) {
    if r.width == 0 {
        return;
    }
    let k = a.stage.inks();
    let names = [tr("Şimdi Dinle", "Listen now"), tr("Ara", "Search"), tr("Çalan", "Playing"), tr("Sıradaki", "Queue"), tr("Kitaplık", "Library")];
    let roomy = r.height >= 21;
    let mut y = r.y + 1;
    let coarse = a.coarse();
    if roomy && a.stage.headline(f.buffer_mut(), Rect::new(r.x + 2, y, r.width - 4, 6), "EZGİ", k.strip, k.ground, false, false, coarse) {
        y += 7;
    } else {
        f.render_widget(Line::from("EZGİ".fg(k.strip).bold()), Rect::new(r.x + 2, y, r.width - 2, 1).intersection(r));
        y += 2;
    }
    let step = if roomy { 2 } else { 1 };
    for (i, (v, name)) in VIEWS.iter().zip(names).enumerate() {
        let row = Rect::new(r.x + 1, y + i as u16 * step, r.width - 3, 1).intersection(r);
        a.hits.push((row, Hit::View(*v)));
        let on = *v == a.view;
        if on && row.height > 0 {
            strip(f.buffer_mut(), row, row.width, k.strip, k.strip, roomy);
        }
        let (number, text) = if on { (k.ink, k.ink) } else { (k.strip, k.paper) };
        f.render_widget(Line::from(vec![format!(" {}  ", i + 1).fg(number).bold(), caps(name).fg(text).bold()]), row);
    }
    let foot = Rect::new(r.x + 2, y + 5 * step + 1, r.width - 2, 1).intersection(r);
    f.render_widget(Line::from(if a.logged_in { "● YOUTUBE MUSIC" } else { tr("○ ezgi giris", "○ ezgi login") }.fg(k.dim)), foot);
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
    let r = title(f, a, r, &caps(tr("Kitaplık", "Library")), "", false);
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
    let tracks = a.tracks();
    if tracks.is_empty() {
        f.render_widget(Paragraph::new(if a.view == View::Search { "" } else { tr("Burada henüz bir şey yok.", "Nothing here yet.") }).fg(k.dim), body);
        return;
    }
    let h = body.height as usize;
    a.page = h;
    follow(&mut a.top, a.sel, tracks.len(), h);
    let from = a.top;
    let playing = a.current().map(|t| t.id.clone());
    for (n, (i, t)) in tracks.iter().enumerate().skip(from).take(h).enumerate() {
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
    let lines = a.lyrics.to_read().unwrap_or(&a.lyrics.lines);
    if lines.is_empty() {
        f.render_widget(Paragraph::new(tr("Söz bulunamadı.", "No lyrics found.")).fg(k.dim), words);
    } else if lines[0].at < 0.0 {
        // Nobody knows when these are sung: the page moves along with the song.
        if a.timing {
            f.render_widget(Paragraph::new(Span::styled(if a.lyrics.lines.is_empty() { tr("  OLASI SÖZLER, DİNLENİYOR  ", "  POSSIBLE LYRICS, LISTENING  ") } else { tr("  SÖZLER DİNLENEREK ZAMANLANIYOR  ", "  TIMING THE LYRICS BY EAR  ") }, Style::new().fg(k.ink).bg(k.strip).bold())), Rect { height: 1, ..words }.intersection(words));
            words = Rect { y: words.y + 2, height: words.height.saturating_sub(2), ..words }.intersection(r);
        }
        let text: Vec<Line> = lines.iter().map(|l| Line::from(l.text.as_str())).collect();
        let tall: usize = text.iter().map(|l| l.width().div_ceil(words.width.max(1) as usize).max(1)).sum();
        let gone = (a.clock() / a.dur.max(1.0)).clamp(0.0, 1.0);
        let top = (tall + 1).saturating_sub(words.height as usize) as f64 * gone;
        f.render_widget(Paragraph::new(text).wrap(Wrap { trim: true }).scroll((top as u16, 0)), words);
    } else {
        let at = lines.iter().rposition(|l| l.at <= a.lyric_clock() + 0.1);
        let line = at.unwrap_or(0);
        // Blank line between lyrics, current one a third of the way down.
        let mut y = words.y;
        for (i, l) in lines.iter().enumerate().skip(line.saturating_sub(words.height as usize / 6)) {
            // The line being sung is on a strip, as on the stage.
            let s = if at == Some(i) { Style::new().fg(k.ink).bg(k.strip).bold() } else if at > Some(i) { Style::new().fg(k.dim) } else { Style::new() };
            let p = Paragraph::new(Span::styled(if l.text.is_empty() { "♪" } else { l.text.trim() }, s)).wrap(Wrap { trim: true });
            let tall = (Line::from(l.text.as_str()).width() as u16).div_ceil(words.width.max(1)).max(1) + 1;
            let row = Rect::new(words.x, y, words.width, tall).intersection(words);
            f.render_widget(p, row);
            a.hits.push((row, Hit::Time(l.at)));
            y += tall;
            if y >= words.bottom() {
                break;
            }
        }
    }
}

/// The moving page: poster lyrics, or the record while nobody sings.
fn show(f: &mut Frame, a: &mut App, r: Rect) {
    a.hits.push((r, Hit::Key(KeyCode::Char(' '))));
    let track = a.current().cloned();
    let art = track.as_ref().map(|t| t.art.clone()).unwrap_or_default();
    let cover = a.cover(&art, 128);
    let t = if track.is_some() { a.lyric_clock() } else { 0.0 };
    let db = a.levels(a.clock());
    let coarse = a.coarse();
    a.stage.plain = a.st.plain_lyrics;
    a.stage.draw(f.buffer_mut(), r, t, &a.cues, db, cover.as_deref(), &art, coarse);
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
    } else if stage::rest(&a.cues, t).0 > 0.7 {
        write(r.height * 5 / 6, &format!("  {}  ", song_caps(a, &track.title)), Style::new().fg(k.ink).bg(k.strip).bold());
        write(r.height * 5 / 6 + 1, &track.artist, soft);
    } else if let Some(words) = stage::at(&a.cues, t).and_then(|c| c.plain()) {
        write(r.height / 2, &words, bold);
    }
}

/// Capitals the way the language of the song has them.
fn song_caps(a: &App, s: &str) -> String {
    upper(s, a.lyrics.lang == "tr" || s.contains(['ğ', 'ı', 'ş', 'İ', 'Ğ', 'Ş']))
}

/// Eighths of a cell, from the bottom.
const PART: [char; 9] = [' ', '▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];

/// All in one row: buttons, the song as a strip that fills up, the volume and switches.
fn player(f: &mut Frame, a: &mut App, r: Rect) {
    let k = a.stage.inks();
    let mut hits = vec![];
    let line = Rect::new(r.x + 1, r.y + 1, r.width.saturating_sub(2), 1).intersection(r);
    let key = |c: char| Hit::Key(KeyCode::Char(c));
    let track = a.current().cloned();
    let state = if a.loading { "◌" } else if a.paused || track.is_none() { "▶" } else { "‖" };
    let heart = if track.as_ref().is_some_and(|t| a.st.liked.contains(&t.id)) { " ♥ " } else { " ♡ " };
    let style = match (a.st.list_lyrics, a.st.plain_lyrics) {
        (true, _) => tr("LİSTE", "LIST"),
        (_, true) => tr("DÜZ", "FLAT"),
        _ => tr("AFİŞ", "POSTER"),
    };
    let style = format!("{style:^8}");
    // What does not fit is left out; every one of these has a key as well.
    let wide = line.width;
    let left = [("≡", " ≡ ", k.strip, k.empty, key('m')), ("p", " |◀ ", k.paper, k.empty, key('p')), (" ", &*format!("  {state}  "), k.ink, k.other, key(' ')), ("n", " ▶| ", k.paper, k.empty, key('n'))];
    let right = [("l", heart, k.strip, k.empty, Hit::LikeCurrent, 40), ("v", "            ", k.paper, k.empty, Hit::Volume, 64), ("s", &*style, k.ink, k.other, key('s'), 84), ("h", " ? ", k.strip, k.empty, key('h'), 84)];
    let mut tile = |x: u16, text: &str, fg: Color, bg: Color, hit: Hit| {
        let at = Rect::new(x, line.y, Line::from(text).width() as u16, 1).intersection(line);
        strip(f.buffer_mut(), at, at.width, bg, bg, true);
        f.render_widget(Line::from(text.fg(fg).bg(bg).bold()), at);
        hits.push((Rect { y: r.y, height: 3, ..at }.intersection(r), hit));
        at
    };
    let mut x = line.x;
    for (id, text, fg, bg, hit) in left {
        if id != "≡" || r.width >= 70 {
            x = tile(x, text, fg, bg, hit).right();
        }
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
        strip(f.buffer_mut(), at, full, k.strip, k.empty, true);
        ink(f.buffer_mut(), Rect { x: at.x + 1, width: at.width.saturating_sub(1), ..at }, &format!("{} {}", tr("SES", "VOL"), a.st.volume), (at.x + full, &k), true);
    }
    // The song: its edges are as far apart as it is loud there.
    let song = Rect::new(x + 1, line.y, end.saturating_sub(x + 2), 1).intersection(line);
    let time = a.scrub.unwrap_or_else(|| a.clock());
    let ratio = if a.dur > 0.0 && track.is_some() { (time / a.dur).clamp(0.0, 1.0) } else { 0.0 };
    let done = (ratio * song.width as f64).round() as u16;
    for (i, loud) in a.wave(song.width as usize).into_iter().enumerate() {
        let i = i as u16;
        let color = if i < done { k.strip } else { k.empty };
        let tall = 1 + (loud * 6.99) as usize;
        let buf = f.buffer_mut();
        buf[(song.x + i, song.y)].set_char(' ').set_bg(color);
        if let Some(c) = buf.cell_mut((song.x + i, song.y - 1)) {
            c.set_char(PART[tall]).set_fg(color).set_bg(k.ground);
        }
        if let Some(c) = buf.cell_mut((song.x + i, song.y + 1)).filter(|_| r.height > 2) {
            c.set_char(PART[8 - tall]).set_fg(k.ground).set_bg(color);
        }
    }
    let edge = (song.x + done, &k);
    let inner = Rect { x: song.x + 1, width: song.width.saturating_sub(2), ..song };
    if let Some((s, _)) = &a.toast {
        ink(f.buffer_mut(), inner, s, edge, true);
    } else if let Some(t) = track {
        hits.push((Rect { y: r.y, height: 3, ..song }.intersection(r), Hit::Seek));
        let total = clock(a.dur);
        let room = inner.width.saturating_sub(total.len() as u16 + 2);
        let name = format!("{}   {}", clock(time), song_caps(a, &t.title));
        let wide = (Line::from(name.as_str()).width() as u16).min(room);
        ink(f.buffer_mut(), Rect { width: wide, ..inner }, &name, edge, true);
        ink(f.buffer_mut(), Rect { x: inner.x + wide + 3, width: room.saturating_sub(wide + 3), ..inner }, &t.artist, edge, false);
        ink(f.buffer_mut(), Rect { x: inner.right().saturating_sub(total.len() as u16), width: total.len() as u16, ..inner }.intersection(inner), &total, edge, true);
    }
    let help = Rect::new(r.x + 1, r.y + 3, r.width.saturating_sub(2), 1).intersection(r);
    let keys = [("⏎", tr("çal", "play"), KeyCode::Enter), ("b", tr("beğen", "like"), KeyCode::Char('b')), ("a", tr("sıraya ekle", "queue"), KeyCode::Char('a')), ("/", tr("ara", "search"), KeyCode::Char('/')), ("s", if a.view == View::Playing { tr("söz stili", "lyric style") } else { tr("sözler", "lyrics") }, KeyCode::Char('s')), ("[", "", KeyCode::Char('[')), ("]", tr("söz kaydır", "shift lyrics"), KeyCode::Char(']')), (",", "", KeyCode::Char(',')), (".", tr("sar", "seek"), KeyCode::Char('.')), ("f", tr("tam ekran", "full"), KeyCode::Char('f')), ("m", tr("menü", "menu"), KeyCode::Char('m')), ("h", tr("gizle", "hide"), KeyCode::Char('h')), ("q", tr("çık", "quit"), KeyCode::Char('q'))];
    let parts = keys.into_iter().flat_map(|(key, what, code)| [(key.fg(k.strip).bold(), Some(Hit::Key(code))), (if what.is_empty() { " ".into() } else { format!(" {what}   ").fg(k.dim) }, Some(Hit::Key(code)))]).collect();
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
