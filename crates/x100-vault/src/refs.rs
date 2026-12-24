use x100_core::id::CredentialRef;

const PREFIX: &[u8] = b"ref_";
pub(crate) const LEN: usize = 30;

pub(crate) trait Decide {
    fn decide(&mut self, reference: CredentialRef, out: &mut Vec<u8>) -> bool;
}

fn boundary(b: u8) -> bool {
    !b.is_ascii_alphanumeric()
}

pub(crate) fn swap_all(bytes: &[u8], decide: &mut impl Decide) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len());
    let mut copied = 0;
    let mut search = 0;
    while let Some(found) = memchr::memmem::find(&bytes[search..], PREFIX) {
        let start = search + found;
        let end = start + LEN;
        search = start + 1;
        let Some(reference) = reference_at(bytes, start, end) else {
            continue;
        };
        out.extend_from_slice(&bytes[copied..start]);
        if !decide.decide(reference, &mut out) {
            out.extend_from_slice(&bytes[start..end]);
        }
        copied = end;
        search = end;
    }
    out.extend_from_slice(&bytes[copied..]);
    out
}

fn reference_at(bytes: &[u8], start: usize, end: usize) -> Option<CredentialRef> {
    let stands_alone = start.checked_sub(1).is_none_or(|i| boundary(bytes[i]))
        && bytes.get(end).is_none_or(|b| boundary(*b));
    let text = std::str::from_utf8(bytes.get(start..end)?).ok()?;
    stands_alone.then(|| text.parse().ok()).flatten()
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    struct Table(HashMap<CredentialRef, &'static str>, Vec<CredentialRef>);

    impl Decide for Table {
        fn decide(&mut self, reference: CredentialRef, out: &mut Vec<u8>) -> bool {
            self.1.push(reference);
            match self.0.get(&reference) {
                Some(v) => {
                    out.extend_from_slice(v.as_bytes());
                    true
                }
                None => false,
            }
        }
    }

    fn table() -> (Table, String, String) {
        let known = CredentialRef::from_u128(0xabc);
        let unknown = CredentialRef::from_u128(0xdef);
        (
            Table(HashMap::from([(known, "VALUE")]), Vec::new()),
            known.to_string(),
            unknown.to_string(),
        )
    }

    #[test]
    fn known_references_are_swapped_and_others_left() {
        let (mut t, known, unknown) = table();
        let text = format!("Bearer {known}, {unknown}; x{known} {known}y");
        let out = swap_all(text.as_bytes(), &mut t);
        assert_eq!(
            String::from_utf8(out).unwrap(),
            format!("Bearer VALUE, {unknown}; x{known} {known}y")
        );
        assert_eq!(t.1.len(), 2);
    }

    #[test]
    fn a_reference_cut_short_or_beside_another_is_told_apart() {
        let (mut t, known, _) = table();
        let short = &known[..known.len() - 1];
        for (text, expected) in [
            (known.clone(), "VALUE".to_owned()),
            (short.to_owned(), short.to_owned()),
            (format!("ref_ref_{known}"), "ref_ref_VALUE".to_owned()),
            (format!("{known},{known}"), "VALUE,VALUE".to_owned()),
            (format!("ref_é{known}"), "ref_éVALUE".to_owned()),
        ] {
            let out = swap_all(text.as_bytes(), &mut t);
            assert_eq!(String::from_utf8(out).unwrap(), expected, "{text}");
        }
    }
}
