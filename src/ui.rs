//! What `idyllup` says while it works, in the manner of rustup: each
//! component it downloads has a line of its own, a progress bar while it is
//! downloaded and unpacked, and `installed`, in green, once it is in place:
//!
//! ```text
//! info: installing idyll nightly 2027-01-01 101457e
//! info: downloading idyll for aarch64-apple-darwin
//!     idyll installed                       8.29 MiB
//! info: downloading glade for aarch64-apple-darwin
//!     glade unpacking   [#########      ]  29.87 MiB (25.32 MiB/s, ETA: 1s)
//! ```
//!
//! Everything goes to stderr, as rustup's does, so that what a command
//! *answers* -- `idyllup which` -- is all there is on stdout.
//!
//! The bar is drawn only on a terminal (see [`Board`]). Anywhere else -- a
//! pipe, a CI log -- it would be a screenful of carriage returns, so each
//! component's `installed` line is written once instead. Colour is decided
//! as `idyll` decides it: see [`crate::colour`], where `NO_COLOR` and a dumb
//! terminal turn it off.

use std::io::{IsTerminal, Write};
use std::time::{Duration, Instant};

use crate::release::Download;

/// Whether stderr is a terminal a person is watching.
pub fn interactive() -> bool {
    std::io::stderr().is_terminal()
}

/// Whether to colour what is written: see [`crate::colour`].
fn colour() -> bool {
    crate::colour::stderr()
}

/// `msg` after `word`, which is in bold and the colour `code` where there
/// is colour.
fn labelled(word: &str, code: &str, msg: &str, colour: bool) -> String {
    format!("{} {msg}", paint(word, &format!("1;{code}"), colour))
}

/// The line [`info`] writes.
pub fn info_line(msg: impl AsRef<str>) -> String {
    labelled("info:", "39", msg.as_ref(), colour())
}

/// The line [`warn`] writes.
pub fn warn_line(msg: impl AsRef<str>) -> String {
    labelled("warning:", "33", msg.as_ref(), colour())
}

/// `info: …`, bold as rustup's is.
pub fn info(msg: impl AsRef<str>) {
    eprintln!("{}", info_line(msg));
}

/// `warning: …`, in bold yellow.
pub fn warn(msg: impl AsRef<str>) {
    eprintln!("{}", warn_line(msg));
}

/// `error: …`, in bold red.
pub fn error(msg: impl AsRef<str>) {
    eprintln!("{}", labelled("error:", "31", msg.as_ref(), colour()));
}

/// `text` in bold, for the name of the thing a line is about.
pub fn bold(text: impl AsRef<str>) -> String {
    if colour() {
        format!("\x1b[1m{}\x1b[0m", text.as_ref())
    } else {
        text.as_ref().to_string()
    }
}

/// A size as a person reads one: `512 B`, `8.2 KiB`, `12.4 MiB`.
pub fn size(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["KiB", "MiB", "GiB", "TiB"];
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let mut value = bytes as f64 / 1024.0;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    format!("{value:.1} {}", UNITS[unit])
}

/// A size as rustup writes one beside a component: `512 B`, `5.88 MiB`.
pub fn amount(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["KiB", "MiB", "GiB", "TiB"];
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let mut value = bytes as f64 / 1024.0;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    format!("{value:.2} {}", UNITS[unit])
}

/// A duration to the second: `4s`, `1m 05s`.
fn seconds(d: Duration) -> String {
    let s = d.as_secs();
    if s < 60 {
        format!("{s}s")
    } else {
        format!("{}m {:02}s", s / 60, s % 60)
    }
}

/// How wide a component's bar is, inside its brackets, as rustup's is.
const BAR: usize = 15;

/// How wide the column saying what a component is doing is: as wide as
/// `downloading`, the longest thing it says.
const WORD: usize = 11;

/// What a component's line says it is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    Downloading,
    Unpacking,
}

impl Stage {
    fn word(self) -> &'static str {
        match self {
            Stage::Downloading => "downloading",
            Stage::Unpacking => "unpacking",
        }
    }
}

/// `text` in the SGR `code`, where there is colour.
fn paint(text: &str, code: &str, colour: bool) -> String {
    if colour {
        format!("\x1b[{code}m{text}\x1b[0m")
    } else {
        text.to_string()
    }
}

/// `name` in bold, right-aligned in a column as wide as the longest name
/// of a tool idyllup installs, so that the lines of a run line up as
/// rustup's do.
fn name_column(name: &str, colour: bool) -> String {
    let width = crate::lang::Lang::all()
        .map(|l| l.name().len())
        .max()
        .unwrap_or(0);
    let pad = width.saturating_sub(name.chars().count());
    format!("{}{}", " ".repeat(pad), paint(name, "1", colour))
}

/// `word` padded to the width of the word column, coloured as `code` says.
fn word_column(word: &str, code: Option<&str>, colour: bool) -> String {
    let pad = WORD.saturating_sub(word.len());
    let word = match code {
        Some(code) => paint(word, code, colour),
        None => word.to_string(),
    };
    format!("{word}{}", " ".repeat(pad))
}

/// A component's line as it is downloaded or unpacked, as rustup draws it:
///
/// ```text
///     glade unpacking   [#########      ]  12.40 MiB (25.32 MiB/s, ETA: 1s)
/// ```
///
/// `done` bytes of `total`, where that is known, `elapsed` since it began.
/// Where the terminal is `width` columns wide, what does not fit is left
/// off -- the rate first, then the bar -- for a line that wraps cannot be
/// drawn over. Kept apart from the drawing so that it can be tested.
pub fn working(
    name: &str,
    stage: Stage,
    done: u64,
    total: Option<u64>,
    elapsed: Duration,
    colour: bool,
    width: Option<usize>,
) -> String {
    let secs = elapsed.as_secs_f64();
    let rate = if secs > 0.05 { done as f64 / secs } else { 0.0 };
    let total = total.filter(|&t| t > 0);
    let bar = match total {
        Some(total) => {
            let fraction = done.min(total) as f64 / total as f64;
            let filled = ((fraction * BAR as f64).round() as usize).min(BAR);
            format!("[{}{}]", "#".repeat(filled), " ".repeat(BAR - filled))
        }
        None => " ".repeat(BAR + 2),
    };
    let speed = match total {
        _ if rate <= 0.0 => String::new(),
        Some(total) => {
            let left = total.saturating_sub(done) as f64 / rate;
            format!(
                "({}/s, ETA: {})",
                amount(rate as u64),
                seconds(Duration::from_secs_f64(left))
            )
        }
        None => format!("({}/s)", amount(rate as u64)),
    };
    let head = format!(
        "{} {}",
        name_column(name, colour),
        word_column(stage.word(), None, colour)
    );
    let amount = amount(done);
    let lines = [
        format!("{head} {bar} {amount:>10} {speed}"),
        format!("{head} {bar} {amount:>10}"),
        format!("{head} {amount:>10}"),
    ];
    let Some(width) = width else {
        return lines[0].trim_end().to_string();
    };
    // Narrower than the terminal, not as wide: a line that reaches the last
    // column leaves some terminals on the next.
    match lines.iter().find(|l| visible(l.trim_end()) < width) {
        Some(line) => line.trim_end().to_string(),
        None => {
            let plain = format!("{name} {}", stage.word());
            plain.chars().take(width.saturating_sub(1)).collect()
        }
    }
}

/// A component's line once it is done with, `word` saying how -- in green,
/// as rustup says `installed` -- with its `size` under where the amount
/// was:
///
/// ```text
///     glade installed                      15.90 MiB
/// ```
pub fn settled(name: &str, word: &str, size: u64, colour: bool) -> String {
    format!(
        "{} {} {} {:>10}",
        name_column(name, colour),
        word_column(word, Some("1;32"), colour),
        " ".repeat(BAR + 2),
        amount(size)
    )
}

/// The component a [`Board`] is drawing.
struct Line {
    name: String,
    stage: Stage,
    done: u64,
    total: Option<u64>,
    started: Instant,
    /// Whether it is still downloading or unpacking, rather than waiting to
    /// be put in place.
    busy: bool,
    /// How much was downloaded: the size it is said with when it is done.
    fetched: u64,
}

/// Where idyllup says what it is doing while it installs: lines of text,
/// and for each component it downloads a line of its own, as rustup has,
/// redrawn in place on a terminal until it is installed:
///
/// ```text
/// info: downloading idyll for aarch64-apple-darwin
///     idyll installed                       8.31 MiB
/// info: downloading glade for aarch64-apple-darwin
///     glade downloading [#######        ]   7.42 MiB (12.10 MiB/s, ETA: 1s)
/// ```
///
/// Anywhere but a terminal -- a pipe, a CI log -- nothing is redrawn: each
/// component is one line, written once it is done with. A line said while
/// a component is being downloaded goes above it, and the component is
/// drawn again beneath. Redrawing is a carriage return and spaces, never an
/// erase escape, which an old Windows console would print as text.
pub struct Board<W: Write> {
    out: W,
    live: bool,
    colour: bool,
    /// How wide the terminal is, where that is known.
    width: Option<usize>,
    line: Option<Line>,
    /// How many columns the line drawn last takes, so the next can cover it.
    drawn: usize,
    /// When the component's line was last drawn.
    at: Option<Instant>,
}

/// A [`Board`] on stderr, live where stderr is a terminal.
pub fn board() -> Board<std::io::Stderr> {
    let width = ratatui::crossterm::terminal::size()
        .ok()
        .map(|(w, _)| usize::from(w))
        .filter(|&w| w > 0);
    Board::new(std::io::stderr(), interactive(), colour(), width)
}

impl<W: Write> Board<W> {
    /// A board writing to `out`, redrawing in place where it is `live`.
    pub fn new(out: W, live: bool, colour: bool, width: Option<usize>) -> Board<W> {
        Board {
            out,
            live,
            colour,
            width,
            line: None,
            drawn: 0,
            at: None,
        }
    }

    /// Write `text` as a line of its own.
    pub fn say(&mut self, text: &str) {
        let busy = self.line.as_ref().map(|l| l.busy);
        match busy {
            Some(true) => self.clear(),
            Some(false) => self.settle("downloaded", None),
            None => {}
        }
        let _ = writeln!(self.out, "{text}");
        if busy == Some(true) {
            self.draw(true);
        }
        let _ = self.out.flush();
    }

    /// How the download of the component `name` is going.
    pub fn download(&mut self, name: &str, event: Download) {
        match event {
            Download::Started(total) => {
                match self.line.as_ref().map(|l| l.busy) {
                    Some(true) => self.clear(),
                    Some(false) => self.settle("downloaded", None),
                    None => {}
                }
                self.line = Some(Line {
                    name: name.to_string(),
                    stage: Stage::Downloading,
                    done: 0,
                    total,
                    started: Instant::now(),
                    busy: true,
                    fetched: 0,
                });
                self.draw(true);
            }
            Download::Got(n) | Download::Unpacked(n) => {
                if let Some(line) = &mut self.line {
                    line.done = n;
                    self.draw(false);
                }
            }
            Download::Finished(n) => {
                if let Some(line) = &mut self.line {
                    line.done = n;
                    line.fetched = n;
                    line.total = line.total.or(Some(n));
                    line.busy = false;
                    self.draw(true);
                }
            }
            Download::Unpacking(total) => {
                if let Some(line) = &mut self.line {
                    line.stage = Stage::Unpacking;
                    line.done = 0;
                    line.total = total;
                    line.started = Instant::now();
                    line.busy = true;
                    self.draw(true);
                }
            }
            Download::Opened => {
                if let Some(line) = &mut self.line {
                    line.done = line.total.unwrap_or(line.done);
                    line.busy = false;
                    self.draw(true);
                }
            }
            Download::Abandoned => {
                self.clear();
                self.line = None;
            }
            Download::Unchecked => {
                let warning = labelled("warning:", "33", crate::release::UNCHECKED, self.colour);
                self.say(&warning);
            }
        }
    }

    /// The component `name` is installed, `size` bytes of it: said in
    /// place of its line, with what was downloaded of it, as rustup says
    /// it; or where nothing was, as a line of its own.
    pub fn installed(&mut self, name: &str, size: u64) {
        match &self.line {
            Some(line) if line.name == name => {
                let fetched = Some(line.fetched).filter(|&n| n > 0);
                self.settle("installed", Some(fetched.unwrap_or(size)));
            }
            _ => {
                self.say(&settled(name, "installed", size, self.colour));
            }
        }
    }

    /// Put the component's line down for good, saying `word`, with `size`
    /// or what was downloaded of it.
    fn settle(&mut self, word: &str, size: Option<u64>) {
        let Some(line) = self.line.take() else {
            return;
        };
        let size = size.unwrap_or(line.fetched);
        self.clear();
        let _ = writeln!(self.out, "{}", settled(&line.name, word, size, self.colour));
        let _ = self.out.flush();
    }

    /// Draw the component's line over the last one drawn: at most ten times
    /// a second unless `now`, for more is flicker, not information.
    fn draw(&mut self, now: bool) {
        if !self.live {
            return;
        }
        let Some(line) = &self.line else {
            return;
        };
        if !now
            && self
                .at
                .is_some_and(|t| t.elapsed() < Duration::from_millis(100))
        {
            return;
        }
        self.at = Some(Instant::now());
        let text = working(
            &line.name,
            line.stage,
            line.done,
            line.total,
            line.started.elapsed(),
            self.colour,
            self.width,
        );
        let shown = visible(&text);
        let pad = self.drawn.saturating_sub(shown);
        let _ = write!(self.out, "\r{text}{}", " ".repeat(pad));
        let _ = self.out.flush();
        self.drawn = shown;
    }

    /// Take the component's line off the screen.
    fn clear(&mut self) {
        if self.live && self.drawn > 0 {
            let _ = write!(self.out, "\r{}\r", " ".repeat(self.drawn));
            let _ = self.out.flush();
        }
        self.drawn = 0;
    }
}

impl<W: Write> Drop for Board<W> {
    /// A component downloaded and never installed -- a VS Code extension,
    /// handed to the editor -- is said as downloaded. One cut short by an
    /// error is taken off the screen, for the error to be written there.
    fn drop(&mut self) {
        match self.line.as_ref().map(|l| l.busy) {
            Some(true) => self.clear(),
            Some(false) => self.settle("downloaded", None),
            None => {}
        }
    }
}

/// `text` as it may be written to a terminal when it came from elsewhere --
/// curl, a server: with no escape sequence in it, of any kind, nor any other
/// control character but a line break, nor a character that is drawn as
/// nothing or turns the text around (U+202E and the like). A tab is a space.
///
/// An escape left unfinished ends with its line, so that what follows it is
/// still said.
pub fn printable(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\x1b' => match chars.peek().copied() {
                // CSI: parameters, then a final byte from `@` to `~`.
                Some('[') => {
                    chars.next();
                    while let Some(&n) = chars.peek() {
                        if n == '\n' {
                            break;
                        }
                        chars.next();
                        if ('@'..='~').contains(&n) {
                            break;
                        }
                    }
                }
                // OSC and the other strings: to BEL, or to ESC `\`.
                Some(']' | 'P' | 'X' | '^' | '_') => {
                    chars.next();
                    while let Some(&n) = chars.peek() {
                        if n == '\n' {
                            break;
                        }
                        chars.next();
                        if n == '\x07' {
                            break;
                        }
                        if n == '\x1b' {
                            if chars.peek() == Some(&'\\') {
                                chars.next();
                            }
                            break;
                        }
                    }
                }
                Some(n) if n != '\n' => {
                    chars.next();
                }
                _ => {}
            },
            '\n' => out.push(c),
            '\t' => out.push(' '),
            c if c.is_control() || invisible(c) => {}
            c => out.push(c),
        }
    }
    out
}

/// A character drawn as nothing, or that changes the way text runs.
fn invisible(c: char) -> bool {
    matches!(
        c,
        '\u{00AD}'
            | '\u{034F}'
            | '\u{061C}'
            | '\u{115F}'..='\u{1160}'
            | '\u{17B4}'..='\u{17B5}'
            | '\u{180E}'
            | '\u{200B}'..='\u{200F}'
            | '\u{2028}'..='\u{202E}'
            | '\u{2060}'..='\u{206F}'
            | '\u{3164}'
            | '\u{FE00}'..='\u{FE0F}'
            | '\u{FEFF}'
            | '\u{FFA0}'
            | '\u{FFF9}'..='\u{FFFB}'
            | '\u{E0000}'..='\u{E007F}'
            | '\u{E0100}'..='\u{E01EF}'
    )
}

/// How many columns `line` takes: its characters, less any colour escapes.
fn visible(line: &str) -> usize {
    let mut n = 0;
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            for c in chars.by_ref() {
                if c.is_ascii_alphabetic() {
                    break;
                }
            }
        } else {
            n += 1;
        }
    }
    n
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_read_as_a_person_would_write_them() {
        assert_eq!(size(0), "0 B");
        assert_eq!(size(1023), "1023 B");
        assert_eq!(size(1024), "1.0 KiB");
        assert_eq!(size(8 * 1024 * 1024 + 204_800), "8.2 MiB");
        assert_eq!(size(3 * 1024 * 1024 * 1024), "3.0 GiB");
    }

    #[test]
    fn amounts_read_as_rustup_writes_them() {
        assert_eq!(amount(512), "512 B");
        assert_eq!(amount(6_165_626), "5.88 MiB");
        assert_eq!(amount(25_952_256), "24.75 MiB");
        assert_eq!(amount(3 * 1024 * 1024 * 1024), "3.00 GiB");
    }

    #[test]
    fn a_line_at_work_is_rustups_name_word_bar_amount_and_rate() {
        let line = working(
            "silo",
            Stage::Unpacking,
            5 * MIB,
            Some(10 * MIB),
            Duration::from_secs(1),
            false,
            None,
        );
        assert_eq!(
            line,
            "     silo unpacking   [########       ]   5.00 MiB (5.00 MiB/s, ETA: 1s)"
        );
    }

    #[test]
    fn a_download_of_unknown_length_has_no_bar_and_no_eta() {
        let line = working(
            "idyll",
            Stage::Downloading,
            2 * MIB,
            None,
            Duration::from_secs(2),
            false,
            None,
        );
        assert_eq!(
            line,
            "    idyll downloading                     2.00 MiB (1.00 MiB/s)"
        );
    }

    #[test]
    fn nothing_yet_is_not_a_division_by_zero() {
        let line = working(
            "idyll",
            Stage::Downloading,
            0,
            Some(100),
            Duration::ZERO,
            false,
            None,
        );
        assert!(line.contains("[               ]"), "{line}");
        assert!(!line.contains("ETA"), "{line}");
    }

    #[test]
    fn a_bar_never_runs_past_its_end() {
        // A server that sends more than it said it would must not break the
        // drawing.
        let line = working(
            "idyll",
            Stage::Downloading,
            150,
            Some(100),
            Duration::from_secs(1),
            false,
            None,
        );
        assert!(line.contains(&format!("[{}]", "#".repeat(BAR))), "{line}");
    }

    #[test]
    fn a_narrow_terminal_loses_the_rate_then_the_bar_never_wraps() {
        let at = |width| {
            working(
                "idyll-fmt",
                Stage::Downloading,
                MIB,
                Some(4 * MIB),
                Duration::from_secs(1),
                false,
                Some(width),
            )
        };
        assert!(at(120).contains("ETA"));
        let mid = at(60);
        assert!(!mid.contains("ETA") && mid.contains('['), "{mid}");
        assert!(visible(&mid) < 60, "{mid}");
        let narrow = at(36);
        assert!(!narrow.contains('['), "{narrow}");
        assert!(visible(&narrow) < 36, "{narrow}");
        assert!(visible(&at(8)) < 8);
    }

    #[test]
    fn a_settled_line_says_installed_in_green_beneath_the_amount() {
        let plain = settled("idyll", "installed", 8_714_240, false);
        assert_eq!(plain, "    idyll installed                       8.31 MiB");
        let coloured = settled("idyll", "installed", 8_714_240, true);
        assert!(
            coloured.contains("\x1b[1;32minstalled\x1b[0m"),
            "{coloured:?}"
        );
        assert!(coloured.contains("\x1b[1midyll\x1b[0m"), "{coloured:?}");
        assert_eq!(visible(&coloured), plain.chars().count());
        // The amount sits where the one at work did.
        let work = working(
            "idyll",
            Stage::Downloading,
            8_714_240,
            Some(8_714_240),
            Duration::from_secs(1),
            false,
            None,
        );
        assert_eq!(work.find("8.31 MiB"), plain.find("8.31 MiB"));
    }

    /// What a board wrote, once it is gone.
    fn board_said(live: bool, run: impl FnOnce(&mut Board<&mut Vec<u8>>)) -> String {
        let mut out = Vec::new();
        {
            let mut board = Board::new(&mut out, live, false, None);
            run(&mut board);
        }
        String::from_utf8(out).unwrap()
    }

    fn fetched(b: &mut Board<&mut Vec<u8>>, name: &str, len: u64) {
        b.download(name, Download::Started(Some(len)));
        b.download(name, Download::Got(len / 2));
        b.download(name, Download::Finished(len));
        b.download(name, Download::Unpacking(Some(len * 3)));
        b.download(name, Download::Unpacked(len));
        b.download(name, Download::Opened);
    }

    #[test]
    fn off_a_terminal_each_component_is_one_installed_line() {
        let said = board_said(false, |b| {
            b.say("info: downloading idyll");
            fetched(b, "idyll", 8_714_240);
            b.installed("idyll", 25_000_000);
            fetched(b, "glade", MIB);
            b.installed("glade", 3 * MIB);
        });
        assert_eq!(
            said,
            "info: downloading idyll\n\
             \x20   idyll installed                       8.31 MiB\n\
             \x20   glade installed                       1.00 MiB\n"
        );
    }

    #[test]
    fn on_a_terminal_the_line_is_redrawn_in_place_until_it_is_installed() {
        let said = board_said(true, |b| {
            fetched(b, "idyll", 8_714_240);
            b.installed("idyll", 25_000_000);
        });
        assert!(said.contains("\r    idyll downloading ["), "{said:?}");
        assert!(said.contains("\r    idyll unpacking   ["), "{said:?}");
        let last = said.rsplit('\r').next().unwrap();
        assert_eq!(last, "    idyll installed                       8.31 MiB\n");
        // Only carriage returns and spaces redraw it: an old Windows console
        // prints an erase escape as text.
        assert!(!said.contains('\x1b'), "{said:?}");
    }

    #[test]
    fn a_line_said_mid_download_goes_above_the_bar() {
        let said = board_said(true, |b| {
            b.download("idyll", Download::Started(Some(100)));
            b.say("warning: something");
            b.download("idyll", Download::Finished(100));
            b.installed("idyll", 100);
        });
        let warned = said.find("warning: something\n").expect(&said);
        let redrawn = said[warned..].find("idyll downloading").expect(&said);
        assert!(redrawn > 0);
        assert!(
            said.ends_with("idyll installed                          100 B\n"),
            "{said:?}"
        );
    }

    #[test]
    fn a_download_that_is_never_installed_is_said_as_downloaded() {
        // A VS Code extension is downloaded, then handed to the editor.
        let said = board_said(false, |b| {
            b.download("extension", Download::Started(Some(MIB)));
            b.download("extension", Download::Finished(MIB));
            b.say("info: installing it");
        });
        assert_eq!(
            said,
            "extension downloaded                      1.00 MiB\ninfo: installing it\n"
        );
    }

    #[test]
    fn a_failed_download_leaves_nothing_behind() {
        let abandoned = board_said(true, |b| {
            b.download("idyll", Download::Started(Some(100)));
            b.download("idyll", Download::Got(50));
            b.download("idyll", Download::Abandoned);
        });
        assert!(abandoned.ends_with('\r'), "{abandoned:?}");
        assert!(!abandoned.contains("downloaded"), "{abandoned:?}");
        // Nor one cut short by an error returned past it.
        let dropped = board_said(true, |b| {
            b.download("idyll", Download::Started(Some(100)));
            b.download("idyll", Download::Got(50));
        });
        assert!(dropped.ends_with('\r'), "{dropped:?}");
        assert!(
            board_said(false, |b| {
                b.download("idyll", Download::Started(Some(100)));
            })
            .is_empty()
        );
    }

    #[test]
    fn what_was_installed_without_a_download_is_still_said() {
        // `--from` a directory of builds.
        let said = board_said(false, |b| b.installed("idyll-fmt", 2 * MIB));
        assert_eq!(said, "idyll-fmt installed                       2.00 MiB\n");
    }

    const MIB: u64 = 1024 * 1024;

    #[test]
    fn what_came_from_elsewhere_is_written_without_escapes() {
        let said = "curl: (6) \x1b]0;OWNED-TITLE\x07host\x1b]52;c;aGk=\x1b\\ \x1b[2J\u{9b}31m\
                    gone \u{202e}txt.exe\tok\x1b[1mbold\x1b[0m";
        assert_eq!(printable(said), "curl: (6) host 31mgone txt.exe okbold");
        // An escape left open ends with its line, and the next is kept.
        assert_eq!(printable("a\x1b]0;title\nnext"), "a\nnext");
        assert_eq!(printable("a\x1b"), "a");
        assert_eq!(printable("plain, ünïcode"), "plain, ünïcode");
        // Nor what is drawn as nothing: a soft hyphen, a line separator, a
        // Hangul filler, a tag.
        assert_eq!(
            printable("a\u{ad}b\u{2028}c\u{3164}d\u{e0041}e\u{206a}f"),
            "abcdef"
        );
    }

    #[test]
    fn long_waits_read_in_minutes() {
        assert_eq!(seconds(Duration::from_secs(65)), "1m 05s");
        assert_eq!(seconds(Duration::from_secs(9)), "9s");
    }
}
