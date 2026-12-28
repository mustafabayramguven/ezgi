//! The way to the terminal. A moving picture is a lot of text for the terminal to read; this says
//! only what is different from the cell before.
use ratatui::backend::{Backend, ClearType, CrosstermBackend, IntoCrossterm, WindowSize};
use ratatui::buffer::Cell;
use ratatui::crossterm::queue;
use ratatui::crossterm::style::{Colors, SetColors};
use ratatui::layout::{Position, Size};
use ratatui::style::{Color, Modifier};
use std::io::{Result, Write};

pub struct Thrifty<W: Write> {
    to: CrosstermBackend<W>,
    out: Vec<u8>,
}

const BOLD: Modifier = Modifier::BOLD;

impl<W: Write> Thrifty<W> {
    pub fn new(to: W) -> Self {
        Thrifty { to: CrosstermBackend::new(to), out: vec![] }
    }
}

fn number(out: &mut Vec<u8>, n: u16) {
    if n >= 10 {
        number(out, n / 10);
    }
    out.push(b'0' + (n % 10) as u8);
}

/// Ask for a colour of letters (`kind` 38) or of the ground (48).
fn color(out: &mut Vec<u8>, kind: u16, c: Color) -> Result<()> {
    match c {
        Color::Rgb(r, g, b) => {
            out.extend(b"\x1b[");
            for (n, end) in [(kind, b';'), (2, b';'), (r as u16, b';'), (g as u16, b';'), (b as u16, b'm')] {
                number(out, n);
                out.push(end);
            }
        }
        Color::Reset => {
            out.extend(b"\x1b[");
            number(out, kind + 1);
            out.push(b'm');
        }
        c => {
            let c = Some(c.into_crossterm());
            queue!(out, SetColors(if kind == 38 { Colors { foreground: c, background: None } } else { Colors { foreground: None, background: c } }))?;
        }
    }
    Ok(())
}

/// Surely one column wide, so that it is known where the cursor is afterwards.
fn narrow(s: &str) -> bool {
    let mut c = s.chars();
    c.next().is_some_and(|c| c.is_ascii() || ('\u{2500}'..='\u{259F}').contains(&c) || ('\u{1CD00}'..='\u{1CDEF}').contains(&c)) && c.next().is_none()
}

impl<W: Write> Backend for Thrifty<W> {
    type Error = std::io::Error;

    fn draw<'a, I: Iterator<Item = (u16, u16, &'a Cell)>>(&mut self, content: I) -> Result<()> {
        let out = &mut self.out;
        out.clear();
        let (mut fg, mut bg, mut look) = (Color::Reset, Color::Reset, Modifier::empty());
        // Where the cursor is, if that is certain.
        let mut cursor: Option<(u16, u16)> = None;
        for (x, y, cell) in content {
            match cursor {
                Some(at) if at == (x, y) => {}
                Some((cx, cy)) if cy == y && cx < x => {
                    out.extend(b"\x1b[");
                    if x - cx > 1 {
                        number(out, x - cx);
                    }
                    out.push(b'C');
                }
                _ => {
                    out.extend(b"\x1b[");
                    number(out, y + 1);
                    out.push(b';');
                    number(out, x + 1);
                    out.push(b'H');
                }
            }
            let sign = cell.symbol();
            cursor = narrow(sign).then_some((x + 1, y));
            // On an empty cell nobody sees the colour or weight of the letter.
            let empty = sign == " " && (cell.modifier | look | BOLD) == BOLD;
            if cell.modifier != look && !empty {
                out.extend(b"\x1b[0m");
                (fg, bg, look) = (Color::Reset, Color::Reset, cell.modifier);
                for (i, code) in [1, 2, 3, 4, 5, 6, 7, 8, 9].into_iter().enumerate() {
                    // The library keeps them in the order of their numbers.
                    if look.bits() >> i & 1 == 1 {
                        out.extend(b"\x1b[");
                        number(out, code);
                        out.push(b'm');
                    }
                }
            }
            if cell.fg != fg && !empty {
                color(out, 38, cell.fg)?;
                fg = cell.fg;
            }
            if cell.bg != bg {
                color(out, 48, cell.bg)?;
                bg = cell.bg;
            }
            out.extend(sign.as_bytes());
        }
        if !out.is_empty() {
            out.extend(b"\x1b[0m");
        }
        self.to.write_all(out)
    }

    fn append_lines(&mut self, n: u16) -> Result<()> {
        self.to.append_lines(n)
    }
    fn hide_cursor(&mut self) -> Result<()> {
        self.to.hide_cursor()
    }
    fn show_cursor(&mut self) -> Result<()> {
        self.to.show_cursor()
    }
    fn get_cursor_position(&mut self) -> Result<Position> {
        self.to.get_cursor_position()
    }
    fn set_cursor_position<P: Into<Position>>(&mut self, p: P) -> Result<()> {
        self.to.set_cursor_position(p)
    }
    fn clear(&mut self) -> Result<()> {
        self.to.clear()
    }
    fn clear_region(&mut self, what: ClearType) -> Result<()> {
        self.to.clear_region(what)
    }
    fn size(&self) -> Result<Size> {
        self.to.size()
    }
    fn window_size(&mut self) -> Result<WindowSize> {
        self.to.window_size()
    }
    fn flush(&mut self) -> Result<()> {
        Backend::flush(&mut self.to)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::buffer::Buffer;
    use ratatui::layout::Rect;
    use ratatui::style::Style;

    /// What a terminal makes of it: sign, colour of the letter, of the ground, and if it is bold.
    type Seen = Vec<(String, String, String, bool)>;

    fn terminal(seen: &mut Seen, wide: usize, text: &str) {
        let (mut x, mut y, mut fg, mut bg, mut bold) = (0, 0, String::new(), String::new(), false);
        let mut rest = text;
        while let Some(c) = rest.chars().next() {
            let Some(tail) = rest.strip_prefix("\x1b[") else {
                seen[y * wide + x] = (c.into(), fg.clone(), bg.clone(), bold);
                x += 1 + usize::from(c == '君');
                rest = &rest[c.len_utf8()..];
                continue;
            };
            let end = tail.find(|c: char| c.is_ascii_alphabetic()).unwrap();
            let n: Vec<usize> = tail[..end].split(';').map(|n| n.parse().unwrap_or((tail.as_bytes()[end] != b'm').into())).collect();
            match tail.as_bytes()[end] {
                b'H' => (y, x) = (n[0] - 1, n[1] - 1),
                b'C' => x += n[0],
                b'm' => {
                    let mut n = &n[..];
                    while let Some(code) = n.first() {
                        let long = if matches!(code, 38 | 48) { 5 } else { 1 };
                        match code {
                            0 => (fg, bg, bold) = Default::default(),
                            1 => bold = true,
                            22 => bold = false,
                            38 => fg = format!("{:?}", &n[2..5]),
                            48 => bg = format!("{:?}", &n[2..5]),
                            39 => fg.clear(),
                            49 => bg.clear(),
                            59 => {} // lines under letters
                            n => panic!("{n}"),
                        }
                        n = &n[long..];
                    }
                }
                c => panic!("{c}"),
            }
            rest = &tail[end + 1..];
        }
    }

    #[test]
    fn the_terminal_shows_the_same_for_less_text() {
        let area = Rect::new(0, 0, 24, 6);
        let mut seed = 7u32;
        let mut any = |n: u32| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 16) % n
        };
        let mut seen: [Seen; 2] = std::array::from_fn(|_| vec![(" ".into(), String::new(), String::new(), false); area.area() as usize + 1]);
        let mut old = Buffer::empty(area);
        let mut long = [0; 2];
        for _ in 0..300 {
            let mut new = old.clone();
            for _ in 0..any(60) {
                let c = |n: u32| if n == 0 { Color::Reset } else { Color::Rgb(n as u8 * 60, 9, 100) };
                let style = Style::new().fg(c(any(4))).bg(c(any(4)));
                let style = if any(3) == 0 { style.bold() } else { style.not_bold() };
                new.set_string(any(23) as u16, any(6) as u16, [" ", "a", "▄", "\u{1CD05}", "♥", "君", "  "][any(7) as usize], style);
            }
            let (mut a, mut b) = (vec![], vec![]);
            CrosstermBackend::new(&mut a).draw(old.diff(&new).into_iter()).unwrap();
            Thrifty::new(&mut b).draw(old.diff(&new).into_iter()).unwrap();
            for (k, out) in [a, b].iter().enumerate() {
                long[k] += out.len();
                terminal(&mut seen[k], 24, std::str::from_utf8(out).unwrap());
            }
            for (a, b) in seen[0].iter().zip(&seen[1]) {
                assert_eq!((&a.0, &a.2), (&b.0, &b.2));
                assert!(a.0 == " " || a == b, "{a:?} {b:?}");
            }
            old = new;
        }
        assert!(long[1] * 10 < long[0] * 9, "{long:?}");
    }
}
