use x100_core::harness::HarnessKind;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Chrome {
    ClaudeCode,
    Codex,
}

const PROMPT_ROWS: usize = 8;
const HINT_ROWS: usize = 4;

impl Chrome {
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

    pub fn rows<S: AsRef<str>>(self, screen: &[S]) -> usize {
        let rows: Vec<&str> = screen.iter().map(|r| r.as_ref().trim_end()).collect();
        let top = match self {
            Chrome::ClaudeCode => claude_code(&rows),
            Chrome::Codex => codex(&rows),
        };
        top.map_or(0, |top| rows.len() - top)
    }
}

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

fn is_rule(row: &str) -> bool {
    row.chars().count() >= 8 && row.chars().all(|c| c == '─')
}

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
