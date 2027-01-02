use chromiumoxide::cdp::browser_protocol::input::{DispatchKeyEventParams, DispatchKeyEventType};
use chromiumoxide::keys::{KeyDefinition, get_key_definition};
use chromiumoxide::page::Page;

pub(crate) struct Chord {
    held: Vec<(i64, &'static KeyDefinition)>,
    key: &'static KeyDefinition,
}

const ALT: i64 = 1;
const CONTROL: i64 = 2;
const META: i64 = 4;
const SHIFT: i64 = 8;

fn modifier(name: &str) -> Option<(i64, &'static KeyDefinition)> {
    let (bit, key) = match name {
        "Alt" => (ALT, "Alt"),
        "Control" | "Ctrl" => (CONTROL, "Control"),
        "Meta" | "Cmd" | "Command" => (META, "Meta"),
        "Shift" => (SHIFT, "Shift"),
        _ => return None,
    };
    Some((bit, get_key_definition(key)?))
}

impl Chord {
    pub(crate) fn of(words: &str) -> Result<Self, String> {
        let unknown = |part: &str| {
            format!(
                "there is no key {part}: name one as in Enter or ArrowRight, with Shift, Control, \
                 Alt or Meta before it as in Shift+ArrowRight"
            )
        };
        let (before, last) = match words.strip_suffix('+') {
            Some(before) => (before.strip_suffix('+'), "+"),
            None => match words.rsplit_once('+') {
                Some((before, last)) => (Some(before), last),
                None => (None, words),
            },
        };
        let held = before
            .into_iter()
            .flat_map(|b| b.split('+'))
            .map(|m| modifier(m).ok_or_else(|| unknown(m)))
            .collect::<Result<Vec<_>, _>>()?;
        let shifted = held.iter().any(|(bit, _)| *bit == SHIFT);
        let one_letter = last.len() == 1 && last.is_ascii();
        let name = if shifted && one_letter {
            last.to_ascii_uppercase()
        } else {
            last.to_owned()
        };
        let key = get_key_definition(&name).ok_or_else(|| unknown(last))?;
        Ok(Self { held, key })
    }

    fn text(&self) -> Option<&'static str> {
        if self.held.iter().any(|(bit, _)| *bit != SHIFT) {
            return None;
        }
        self.key
            .text
            .or((self.key.key.len() == 1).then_some(self.key.key))
    }
}

pub(crate) async fn press(page: &Page, chord: &Chord) -> Result<(), String> {
    let mut down = 0;
    for (bit, key) in &chord.held {
        down |= bit;
        send(page, key, DispatchKeyEventType::RawKeyDown, down, None).await?;
    }
    let text = chord.text();
    let kind = match text {
        Some(_) => DispatchKeyEventType::KeyDown,
        None => DispatchKeyEventType::RawKeyDown,
    };
    send(page, chord.key, kind, down, text).await?;
    send(page, chord.key, DispatchKeyEventType::KeyUp, down, None).await?;
    for (bit, key) in chord.held.iter().rev() {
        down &= !bit;
        send(page, key, DispatchKeyEventType::KeyUp, down, None).await?;
    }
    Ok(())
}

async fn send(
    page: &Page,
    key: &KeyDefinition,
    kind: DispatchKeyEventType,
    modifiers: i64,
    text: Option<&str>,
) -> Result<(), String> {
    let mut event = DispatchKeyEventParams::builder()
        .r#type(kind)
        .key(key.key)
        .code(key.code)
        .windows_virtual_key_code(key.key_code)
        .native_virtual_key_code(key.key_code)
        .modifiers(modifiers);
    if let Some(text) = text {
        event = event.text(text);
    }
    page.execute(event.build()?)
        .await
        .map(|_| ())
        .map_err(|e| e.to_string())
}
