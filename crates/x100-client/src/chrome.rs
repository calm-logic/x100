//! The rows at the bottom of a terminal driver's screen that are its program's own input box and
//! the hint lines under it. Nobody types into a driver's terminal from x100: the daemon starts
//! each turn itself. So the box, and lines such as "bypass permissions on (shift+tab to cycle)",
//! only take room from the work, and both interfaces leave them out.
//!
//! Each known program's box is matched by the shape it is drawn in, anchored at the bottom of the
//! screen, from the screen's rows as text. When the bottom does not have that shape, nothing is
//! hidden: a new version that draws its box differently shows its whole screen rather than losing
//! a line of output. Lines above the box, such as the program's "working" line, are output and
//! stay.
//!
//! Written against Claude Code 2.1.325 and Codex 0.167.1, recorded on the fake provider.

use x100_core::harness::HarnessKind;

/// A program whose box and hints are known by the shape they are drawn in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Chrome {
    /// A rule, the `❯` prompt, a rule, then a blank row and one hint line. Above the top rule,
    /// right-aligned, the effort hint ("○ low · /effort") shows at times.
    ClaudeCode,
    /// The `›` prompt between two blank rows on a shaded band, then the model's line and the
    /// key hints.
    Codex,
}

/// The most rows a box may hold below its prompt's first row: a pasted prompt can show a few.
const PROMPT_ROWS: usize = 8;
/// The most rows of hints under a box. Each program draws one or two; a narrow pane may wrap one.
const HINT_ROWS: usize = 4;

impl Chrome {
    /// The known layout of a harness's screen. `None` for a harness without a terminal or one
    /// whose layout is not known, whose whole screen is shown.
    pub fn of(kind: &HarnessKind) -> Option<Chrome> {
        match kind {
            HarnessKind::ClaudeCodeTerminal => Some(Chrome::ClaudeCode),
            HarnessKind::CodexTerminal => Some(Chrome::Codex),
            HarnessKind::ClaudeCode
            | HarnessKind::Codex
            | HarnessKind::Antigravity
            | HarnessKind::AntigravityLogin
            | HarnessKind::Custom { .. } => None,
        }
    }

    /// How many rows at the bottom of `screen` are the program's box and the hints under it, and
    /// so are not shown. Zero when the bottom of the screen is not in the program's shape.
    pub fn rows<S: AsRef<str>>(self, screen: &[S]) -> usize {
        let rows: Vec<&str> = screen.iter().map(|r| r.as_ref().trim_end()).collect();
        let top = match self {
            Chrome::ClaudeCode => claude_code(&rows),
            Chrome::Codex => codex(&rows),
        };
        top.map_or(0, |top| rows.len() - top)
    }
}

/// Where Claude Code's box begins: its effort hint, if shown, or its top rule.
fn claude_code(rows: &[&str]) -> Option<usize> {
    let bottom = rows.iter().rposition(|r| is_rule(r))?;
    if rows.len() - 1 - bottom > HINT_ROWS {
        return None;
    }
    let top = rows[..bottom].iter().rposition(|r| is_rule(r))?;
    let prompt = &rows[top + 1..bottom];
    if prompt.is_empty() || prompt.len() > 1 + PROMPT_ROWS || !prompt[0].starts_with('❯') {
        return None;
    }
    let effort = top > 0 && {
        let above = rows[top - 1];
        above.starts_with("  ") && above.trim_start().ends_with("/effort")
    };
    Some(if effort { top - 1 } else { top })
}

/// A rule across the screen: Claude Code draws its box's edges as a row of `─`.
fn is_rule(row: &str) -> bool {
    row.chars().count() >= 8 && row.chars().all(|c| c == '─')
}

/// Where Codex's box begins: the blank row above its prompt.
fn codex(rows: &[&str]) -> Option<usize> {
    let end = rows.iter().rposition(|r| !r.is_empty())?;
    let hints = rows[..=end].iter().rposition(|r| r.is_empty())?;
    if end - hints > HINT_ROWS || !rows[hints + 1..=end].iter().all(|r| r.starts_with("  ")) {
        return None;
    }
    let prompt = rows[..hints].iter().rposition(|r| r.starts_with('›'))?;
    let continued = &rows[prompt + 1..hints];
    if continued.len() > PROMPT_ROWS || !continued.iter().all(|r| r.starts_with("  ")) {
        return None;
    }
    let top = prompt.checked_sub(1)?;
    rows[top].is_empty().then_some(top)
}

#[cfg(test)]
mod tests;
