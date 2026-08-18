//! Terminal dressing: colour, and the `status` banner.
//!
//! The colour rule matches the rest of the fleet (see
//! `mai-rusty-vault/src/setup_wizard.rs`): colour only when stdout is a TTY and
//! `NO_COLOR` is unset, with an explicit `--no-color` override on top. Under a
//! pipe, in CI, or with `NO_COLOR=1`, output is plain text that still says
//! everything the coloured output says — colour is never load-bearing.

use std::io::IsTerminal;

#[derive(Debug, Clone, Copy)]
pub struct Style {
    color: bool,
}

/// ANSI SGR codes, kept in one place so the palette can be read at a glance.
mod sgr {
    pub const RESET: &str = "\x1b[0m";
    pub const BOLD: &str = "\x1b[1m";
    pub const DIM: &str = "\x1b[2m";
    pub const RED: &str = "\x1b[31m";
    pub const GREEN: &str = "\x1b[32m";
    pub const YELLOW: &str = "\x1b[33m";
    pub const CYAN: &str = "\x1b[36m";
    /// The fleet's banner gold — bold bright-yellow. Same code as
    /// `nearly-headless-bro`'s `HelpColors::gold` and `mai-rusty-vault`'s
    /// wizard, so the CLIs read as one family rather than six strangers.
    pub const GOLD: &str = "\x1b[1;93m";
}

impl Style {
    /// `no_color_flag` comes from `--no-color`; the environment decides the
    /// rest.
    pub fn detect(no_color_flag: bool) -> Self {
        let color = !no_color_flag
            && std::env::var_os("NO_COLOR").is_none()
            && std::io::stdout().is_terminal();
        Style { color }
    }

    /// Force a setting, for tests and for callers that already know.
    pub fn plain() -> Self {
        Style { color: false }
    }

    /// Colour on regardless of terminal or environment. For tests that need to
    /// assert the escape sequences themselves; `detect` is what production
    /// uses.
    pub fn force_color() -> Self {
        Style { color: true }
    }

    pub fn enabled(&self) -> bool {
        self.color
    }

    fn paint(&self, code: &str, text: &str) -> String {
        if self.color {
            format!("{code}{text}{}", sgr::RESET)
        } else {
            text.to_string()
        }
    }

    pub fn bold(&self, text: &str) -> String {
        self.paint(sgr::BOLD, text)
    }
    pub fn dim(&self, text: &str) -> String {
        self.paint(sgr::DIM, text)
    }
    pub fn red(&self, text: &str) -> String {
        self.paint(sgr::RED, text)
    }
    pub fn green(&self, text: &str) -> String {
        self.paint(sgr::GREEN, text)
    }
    pub fn yellow(&self, text: &str) -> String {
        self.paint(sgr::YELLOW, text)
    }
    pub fn cyan(&self, text: &str) -> String {
        self.paint(sgr::CYAN, text)
    }
    pub fn gold(&self, text: &str) -> String {
        self.paint(sgr::GOLD, text)
    }

    /// The `status` banner. Width is fixed so the frame lines up regardless of
    /// terminal size, and every glyph is single-width — no ANSI-width maths
    /// needed because the frame itself is never coloured per-character.
    pub fn banner(&self, title: &str, subtitle: &str) -> String {
        const WIDTH: usize = 68;
        let top = format!("╭{}╮", "─".repeat(WIDTH - 2));
        let bottom = format!("╰{}╯", "─".repeat(WIDTH - 2));
        let mut out = String::new();
        out.push_str(&self.cyan(&top));
        out.push('\n');
        out.push_str(&self.row(WIDTH, &self.bold(title), title.chars().count()));
        out.push_str(&self.row(WIDTH, &self.dim(subtitle), subtitle.chars().count()));
        out.push_str(&self.cyan(&bottom));
        out
    }

    /// One framed row. `visible` is the printable length of `content`, which
    /// the caller knows and the string itself does not once it carries SGR
    /// escapes.
    fn row(&self, width: usize, content: &str, visible: usize) -> String {
        let inner = width - 4;
        let pad = inner.saturating_sub(visible);
        format!(
            "{} {content}{} {}\n",
            self.cyan("│"),
            " ".repeat(pad),
            self.cyan("│")
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_style_emits_no_escapes() {
        let s = Style::plain();
        assert_eq!(s.red("refused"), "refused");
        assert_eq!(s.bold("qshelf"), "qshelf");
        let banner = s.banner("qshelf 0.1.0", "vault: /x");
        assert!(!banner.contains('\x1b'), "plain banner must be escape-free");
        // Every frame line is the same visible width, so the box is square.
        let widths: Vec<usize> = banner.lines().map(|l| l.chars().count()).collect();
        assert!(
            widths.iter().all(|w| *w == widths[0]),
            "ragged banner: {widths:?}"
        );
    }

    #[test]
    fn coloured_style_wraps_and_resets() {
        let s = Style { color: true };
        assert_eq!(s.green("ok"), "\x1b[32mok\x1b[0m");
        assert!(s.banner("t", "s").contains("\x1b[0m"));
    }

    #[test]
    fn detect_honours_the_no_color_flag_even_on_a_tty() {
        // The flag alone is enough; environment and TTY state cannot re-enable
        // colour once the operator has said no.
        assert!(!Style::detect(true).enabled());
    }
}
