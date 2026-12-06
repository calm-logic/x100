use sha2::{Digest, Sha256};

pub(crate) fn split(text: &str) -> (Vec<(&str, &str)>, &str) {
    let Some(rest) = text.strip_prefix("---\n") else {
        return (Vec::new(), text);
    };
    let (head, body) = match rest.find("\n---\n") {
        Some(i) => (&rest[..i], &rest[i + 5..]),
        None => match rest.strip_suffix("\n---") {
            Some(head) => (head, ""),
            None => return (Vec::new(), text),
        },
    };
    let fields = head
        .lines()
        .filter_map(|l| l.split_once(':'))
        .map(|(k, v)| (k.trim(), v.trim()))
        .collect();
    (fields, body)
}

pub(crate) fn field<'a>(fields: &[(&'a str, &'a str)], key: &str) -> Option<&'a str> {
    fields.iter().find(|(k, _)| *k == key).map(|(_, v)| *v)
}

fn unquote(v: &str) -> &str {
    let v = v.trim();
    for q in ['"', '\''] {
        if let Some(inner) = v.strip_prefix(q).and_then(|v| v.strip_suffix(q)) {
            return inner;
        }
    }
    v
}

pub(crate) struct SkillMeta {
    pub name: String,
    pub description: String,
    pub version: u32,
}

pub(crate) fn skill_meta(text: &str) -> SkillMeta {
    let (fields, _) = split(text);
    SkillMeta {
        name: field(&fields, "name").map(unquote).unwrap_or("").to_owned(),
        description: field(&fields, "description")
            .map(unquote)
            .unwrap_or("")
            .to_owned(),
        version: field(&fields, "version")
            .and_then(|v| v.parse().ok())
            .unwrap_or(0),
    }
}

pub(crate) fn with_version(text: &str, version: u32) -> String {
    let line = format!("version: {version}");
    let Some(rest) = text.strip_prefix("---\n") else {
        return text.to_owned();
    };
    let end = rest.find("\n---").unwrap_or(rest.len());
    let (head, tail) = rest.split_at(end);
    let mut done = false;
    let mut lines: Vec<String> = head
        .lines()
        .map(|l| {
            if l.split_once(':')
                .is_some_and(|(k, _)| k.trim() == "version")
            {
                done = true;
                line.clone()
            } else {
                l.to_owned()
            }
        })
        .collect();
    if !done {
        lines.push(line);
    }
    format!("---\n{}{tail}", lines.join("\n"))
}

pub(crate) fn skill_name_ok(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name.split('-').all(|w| {
            !w.is_empty()
                && w.chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        })
}

pub(crate) fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(digest.len() * 2);
    for b in digest {
        use std::fmt::Write as _;
        let _ = write!(hex, "{b:02x}");
    }
    hex
}
