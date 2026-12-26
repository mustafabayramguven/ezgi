use crate::{App, Face, Hit, VIEWS, View, stage, tr};
use image::RgbImage;
use ratatui::Frame;
use ratatui::buffer::Buffer;
use ratatui::crossterm::event::KeyCode;
use ratatui::layout::{Alignment, Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Paragraph, Wrap};

const PINK: Color = Color::Rgb(250, 45, 72);
// Not the theme's white: that may be any colour.
const WHITE: Color = Color::Rgb(255, 255, 255);
const DIM: Color = Color::DarkGray;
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
    let [top, bar] = Layout::vertical([Constraint::Min(0), Constraint::Length(4)]).areas(f.area());
    let side_w = if top.width < 70 { 0 } else { 20 };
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
    player(f, a, bar);
}

fn sidebar(f: &mut Frame, a: &mut App, r: Rect) {
    let mut lines = vec![Line::from(" ♪ ezgi".fg(PINK).bold()), Line::default()];
    let names = [tr("Şimdi Dinle", "Listen now"), tr("Ara", "Search"), tr("Çalan", "Playing"), tr("Sıradaki", "Queue"), tr("Kitaplık", "Library")];
    for (i, (v, name)) in VIEWS.iter().zip(names).enumerate() {
        let s = format!(" {} {name:<15}", i + 1);
        a.hits.push((Rect::new(r.x, r.y + 2 + i as u16, r.width, 1).intersection(r), Hit::View(*v)));
        lines.push(if *v == a.view { Line::from(s.fg(WHITE).bg(PINK).bold()) } else { Line::from(s) });
    }
    lines.push(Line::default());
    lines.push(Line::from(if a.logged_in { " ● YouTube Music" } else { tr(" ○ ezgi giris", " ○ ezgi login") }.fg(DIM)));
    f.render_widget(Paragraph::new(lines).block(Block::new().borders(Borders::RIGHT).border_style(DIM)), r);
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
    if let Some(title) = a.open().map(String::from) {
        f.render_widget(Line::from(vec![title.bold(), tr("   Esc geri", "   Esc back").fg(DIM)]), Rect::new(r.x, r.y, r.width, 1).intersection(r));
        a.hits.push((Rect::new(r.x, r.y, r.width, 1).intersection(r), Hit::Key(KeyCode::Esc)));
        r = Rect::new(r.x, r.y + 2, r.width, r.height.saturating_sub(2));
    }
    if a.shelves().is_empty() {
        f.render_widget(Paragraph::new(tr("YouTube Music yükleniyor…\n\n/ ile bir şarkı ara.", "Loading YouTube Music…\n\nPress / to search.")).fg(DIM), r);
        return;
    }
    let (row, col) = a.home_at;
    let fit = (r.height / SHELF).max(1) as usize;
    let across = (r.width / CARD).max(1) as usize;
    a.home_fit = (fit, across);
    let count = a.shelves().len();
    follow(&mut a.home_top, row, count, fit);
    let first = a.home_top;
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
        let arrow = |on: bool, c: &'static str| if on { c.fg(PINK).bold() } else { c.fg(DIM) };
        let title = s.title.clone();
        let shown: Vec<_> = s.cards.iter().skip(from).take(across).cloned().collect();
        let x = r.x + Line::from(title.as_str()).width() as u16;
        let head = Line::from(vec![title.bold(), arrow(from > 0, "  ‹ "), arrow(len > from + across, " › ")]);
        f.render_widget(head, Rect::new(r.x, y, r.width, 1));
        a.hits.push((Rect::new(r.x, y, r.width, SHELF).intersection(r), Hit::Shelf(i, 0)));
        a.hits.push((Rect::new(x, y, 4, 1).intersection(r), Hit::Shelf(i, -1)));
        a.hits.push((Rect::new(x + 4, y, 3, 1).intersection(r), Hit::Shelf(i, 1)));
        for (n, card) in shown.into_iter().enumerate() {
            let on = i == row && from + n == col;
            let x = r.x + n as u16 * CARD;
            let clip = |y: u16, h: u16| Rect::new(x, y, COVER, h).intersection(r);
            a.hits.push((clip(y + 1, COVER / 2 + 2), Hit::Card(i, from + n)));
            let cover = a.cover(card.art(), COVER as u32 * 2);
            paint(f.buffer_mut(), clip(y + 1, COVER / 2), cover.as_deref(), a.coarse());
            let style = if on { Style::new().fg(WHITE).bg(PINK).bold() } else { Style::new() };
            f.render_widget(Paragraph::new(Line::styled(card.title(), style)).style(style), clip(y + 1 + COVER / 2, 1));
            f.render_widget(Paragraph::new(card.sub()).fg(DIM), clip(y + 2 + COVER / 2, 1));
        }
    }
}

fn folders(f: &mut Frame, a: &mut App, r: Rect) {
    let names = a.folders();
    a.page = r.height.saturating_sub(2) as usize;
    follow(&mut a.top, a.folder, names.len(), a.page);
    let mut lines = vec![Line::from(tr("Kitaplık", "Library").bold()), Line::default()];
    for (n, (i, name)) in names.into_iter().enumerate().skip(a.top).take(a.page).enumerate() {
        a.hits.push((Rect::new(r.x, r.y + 2 + n as u16, r.width, 1), Hit::Row(i)));
        lines.push(if i == a.folder { Line::from(format!(" {name} ").fg(WHITE).bg(PINK).bold()) } else { Line::from(format!(" {name}")) });
    }
    f.render_widget(Paragraph::new(lines), r);
}

fn list(f: &mut Frame, a: &mut App, r: Rect) {
    let [head, body] = Layout::vertical([Constraint::Length(2), Constraint::Min(0)]).areas(r);
    let find = tr("Ara: ", "Search: ");
    let title = match (a.open(), a.view) {
        (Some(t), _) => Line::from(vec![t.to_string().bold(), tr("   Esc geri", "   Esc back").fg(DIM)]),
        (_, View::Search) if a.typing => Line::from(vec![find.fg(PINK).bold(), a.query.clone().into(), "█".fg(PINK)]),
        (_, View::Search) if a.searching => Line::from(format!("“{}”…", a.query)),
        (_, View::Search) => Line::from(vec![find.bold(), a.query.clone().into(), tr("   / yeni arama", "   / search again").fg(DIM)]),
        _ => Line::from(vec![tr("Sıradaki", "Queue").bold(), tr("   ∞ YouTube Music radyosu", "   ∞ YouTube Music radio").fg(DIM)]),
    };
    f.render_widget(title, head);
    let key = if a.open().is_some() { Some(KeyCode::Esc) } else { (a.view == View::Search).then_some(KeyCode::Char('/')) };
    a.hits.extend(key.map(|k| (head, Hit::Key(k))));
    let tracks = a.tracks();
    if tracks.is_empty() {
        f.render_widget(Paragraph::new(if a.view == View::Search { "" } else { tr("Burada henüz bir şey yok.", "Nothing here yet.") }).fg(DIM), body);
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
        let base = if on { Style::new().fg(WHITE).bg(PINK) } else { Style::new() };
        let soft = if on { base } else { Style::new().fg(DIM) };
        f.render_widget(Block::new().style(base), row);
        let [mark, name, artist, album, time] =
            Layout::horizontal([Constraint::Length(4), Constraint::Fill(4), Constraint::Fill(3), Constraint::Fill(3), Constraint::Length(6)]).spacing(1).areas(row);
        a.hits.push((row, Hit::Row(i)));
        a.hits.push((mark, Hit::Heart(i)));
        let current = if a.view == View::Queue { a.pos == Some(i) } else { playing.as_deref() == Some(&t.id) };
        let auto = a.view == View::Queue && a.q[i].auto;
        let m = if current { " ▶" } else if auto { " ∞" } else if a.st.liked.contains(&t.id) { " ♥" } else { "" };
        f.render_widget(Span::styled(m, if on { base } else { Style::new().fg(PINK) }), mark);
        f.render_widget(Span::styled(&t.title, if current { base.bold() } else { base }), name);
        f.render_widget(Span::styled(&t.artist, soft), artist);
        f.render_widget(Span::styled(&t.album, soft), album);
        f.render_widget(Line::styled(clock(t.secs as f64), soft).alignment(Alignment::Right), time);
    }
}

fn playing(f: &mut Frame, a: &mut App, r: Rect) {
    let Some(t) = a.current().cloned() else {
        f.render_widget(Paragraph::new(tr("Çalan bir şey yok. / ile ara.", "Nothing is playing. Press / to search.")).fg(DIM), r);
        return;
    };
    let wide = r.width >= 60;
    // A narrow window has room for the words only; the bar names the song.
    let size = if wide { (r.width * 2 / 5).min(r.height.saturating_sub(4) * 2) / 2 * 2 } else { 0 };
    let img = a.cover(&t.art, size.max(COVER) as u32 * 2);
    // The whole page takes a dark tint of the cover, like Apple Music's player.
    if let Some(i) = &img {
        let n = i.pixels().len().max(1) as u64;
        let avg = |c: usize| (i.pixels().map(|p| p[c] as u64).sum::<u64>() / n * 3 / 10) as u8;
        let area = Rect::new(r.x - 2, r.y - 1, r.width + 4, r.height + 2).intersection(f.area());
        f.render_widget(Block::new().style(Style::new().bg(Color::Rgb(avg(0), avg(1), avg(2))).fg(WHITE)), area);
    }
    let mut words = r;
    if wide {
        let cover = Rect::new(r.x, r.y, size, size / 2);
        paint(f.buffer_mut(), cover, img.as_deref(), a.coarse());
        let heart = if a.st.liked.contains(&t.id) { " ♥" } else { "" };
        let info = vec![Line::from(vec![t.title.bold(), heart.fg(PINK)]), Line::from(t.artist), Line::from(t.album.italic())];
        f.render_widget(Paragraph::new(info), Rect::new(r.x, cover.bottom() + 1, size, 3).intersection(r));
        words = Rect::new(r.x + size + 4, r.y, r.width.saturating_sub(size + 4), r.height);
    }
    let grey = |v: u8| Color::Rgb(v, v, v);
    let lines = &a.lyrics.lines;
    if lines.is_empty() {
        f.render_widget(Paragraph::new(tr("Söz bulunamadı.", "No lyrics found.")).fg(grey(140)), words);
    } else if lines[0].at < 0.0 {
        // Nobody knows when these are sung: the page moves along with the song.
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
            let far = i.abs_diff(line).min(20) as u8;
            let s = if at == Some(i) { Style::new().fg(WHITE).add_modifier(Modifier::BOLD) } else { Style::new().fg(grey((190 - far * 10).max(125))) };
            let p = Paragraph::new(if l.text.is_empty() { "♪" } else { l.text.trim() }).style(s).wrap(Wrap { trim: true });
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
    a.stage.draw(f.buffer_mut(), r, t, &a.cues, db, cover.as_deref(), &art, coarse);
    let mut write = |row: u16, s: &str, style: Style| {
        let wide = (Line::from(s).width() as u16).min(r.width);
        let at = Rect::new(r.x + (r.width - wide) / 2, r.y + row, wide, 1).intersection(r);
        f.render_widget(Line::styled(s, style), at);
    };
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
        write(r.height * 5 / 6, &track.title, bold);
        write(r.height * 5 / 6 + 1, &track.artist, soft);
        if a.timing {
            write(r.height * 5 / 6 + 2, tr("sözler dinlenerek zamanlanıyor…", "timing the lyrics by ear…"), soft);
        }
    } else if let Some(words) = stage::at(&a.cues, t).and_then(|c| c.plain()) {
        write(r.height / 2, &words, bold);
    }
}

fn player(f: &mut Frame, a: &mut App, r: Rect) {
    let block = Block::new().borders(Borders::TOP).border_style(DIM);
    let r2 = block.inner(r);
    f.render_widget(block, r);
    let [now, bar, help] = Layout::vertical([Constraint::Length(1); 3]).horizontal_margin(1).areas(r2);
    let mut hits = vec![];
    if let Some(t) = a.current() {
        let liked = a.st.liked.contains(&t.id);
        let state = if a.loading { "◌" } else if a.paused { "▶" } else { "‖" };
        // Text and what a click on it does, left to right.
        let parts: Vec<(Span, Option<Hit>)> = vec![
            (" |◀ ".fg(PINK), Some(Hit::Key(KeyCode::Char('p')))),
            (format!("  {state}  ").fg(PINK).bold(), Some(Hit::Key(KeyCode::Char(' ')))),
            (" ▶| ".fg(PINK), Some(Hit::Key(KeyCode::Char('n')))),
            (if liked { "  ♥  ".fg(PINK) } else { "  ♡  ".fg(DIM) }, Some(Hit::LikeCurrent)),
            (t.title.clone().bold(), Some(Hit::View(View::Playing))),
            (format!("  {}", t.artist).fg(DIM), Some(Hit::View(View::Playing))),
        ];
        buttons(f, &mut hits, now, parts);
        let [l, mid, rr, vol] = Layout::horizontal([Constraint::Length(7), Constraint::Min(5), Constraint::Length(8), Constraint::Length(17)]).areas(bar);
        let time = a.scrub.unwrap_or_else(|| a.clock());
        f.render_widget(clock(time), l);
        let ratio = if a.dur > 0.0 { (time / a.dur).clamp(0.0, 1.0) } else { 0.0 };
        let done = (ratio * mid.width.saturating_sub(1) as f64).round() as usize;
        let left = (mid.width as usize).saturating_sub(done + 1);
        f.render_widget(Line::from(vec!["━".repeat(done).fg(PINK), "●".fg(PINK), "─".repeat(left).fg(DIM)]), mid);
        hits.push((mid, Hit::Seek));
        f.render_widget(Line::from(clock(a.dur)).alignment(Alignment::Right), rr);
        let [_, name, level] = Layout::horizontal([Constraint::Length(2), Constraint::Length(4), Constraint::Length(11)]).areas(vol);
        let full = (a.st.volume as usize).div_ceil(10);
        f.render_widget(tr("ses", "vol").fg(DIM), name);
        f.render_widget(Line::from(vec!["▮".repeat(full).fg(PINK), "▯".repeat(10 - full.min(10)).fg(DIM)]), level);
        hits.push((level, Hit::Volume));
    }
    if let Some((s, _)) = &a.toast {
        f.render_widget(Line::from(s.as_str().fg(PINK)), help);
    } else {
        let keys = [(tr("⏎ çal", "⏎ play"), KeyCode::Enter), (tr("b beğen", "b like"), KeyCode::Char('b')), (tr("a sıraya ekle", "a queue"), KeyCode::Char('a')), (tr("/ ara", "/ search"), KeyCode::Char('/')), (tr("s söz stili", "s lyric style"), KeyCode::Char('s')), ("[", KeyCode::Char('[')), (tr("] söz kaydır", "] shift lyrics"), KeyCode::Char(']')), (",", KeyCode::Char(',')), (tr(". sar", ". seek"), KeyCode::Char('.')), (tr("␣ duraklat", "␣ pause"), KeyCode::Char(' ')), (tr("q çık", "q quit"), KeyCode::Char('q'))];
        let parts = keys.into_iter().flat_map(|(s, k)| [(s.fg(DIM), Some(Hit::Key(k))), ("  ".into(), None)]).collect();
        buttons(f, &mut hits, help, parts);
    }
    a.hits.extend(hits);
}

fn buttons(f: &mut Frame, hits: &mut Vec<(Rect, Hit)>, r: Rect, parts: Vec<(Span, Option<Hit>)>) {
    let mut x = r.x;
    for (s, hit) in parts {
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
