//! Sentence splitting and offsets. Offsets exposed to callers are UTF-16 code units, because the
//! macOS Accessibility API addresses text ranges in UTF-16.

/// Sentences of `text` as (byte offset, sentence), trimmed, empty ones dropped.
pub fn sentences(text: &str) -> Vec<(usize, &str)> {
    let mut out = Vec::new();
    let mut start = 0;
    fn push<'a>(text: &'a str, a: usize, b: usize, out: &mut Vec<(usize, &'a str)>) {
        let raw = &text[a..b];
        let lead = raw.len() - raw.trim_start().len();
        let s = raw.trim();
        if !s.is_empty() {
            out.push((a + lead, s));
        }
    }
    let mut it = text.char_indices().peekable();
    while let Some((i, c)) = it.next() {
        let end = i + c.len_utf8();
        let boundary = match c {
            '\n' | '。' | '！' | '？' => true,
            '.' | '!' | '?' => it.peek().map_or(true, |(_, n)| n.is_whitespace()),
            _ => false,
        };
        if boundary {
            push(text, start, end, &mut out);
            start = end;
        }
    }
    push(text, start, text.len(), &mut out);
    out
}

pub fn utf16_len(s: &str) -> usize {
    s.encode_utf16().count()
}

/// Byte offset -> UTF-16 offset.
pub fn utf16_at(text: &str, byte: usize) -> usize {
    utf16_len(&text[..byte])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_sentences() {
        let t = "She go home. Version 1.5 is out!\nSaya pergi  ke pasar";
        let s: Vec<_> = sentences(t).into_iter().map(|(_, s)| s).collect();
        assert_eq!(s, ["She go home.", "Version 1.5 is out!", "Saya pergi  ke pasar"]);
        let (off, first) = sentences("  Hi there.")[0];
        assert_eq!((off, first), (2, "Hi there."));
    }

    #[test]
    fn utf16_offsets() {
        let t = "é😀 go";
        let b = t.find("go").unwrap();
        assert_eq!(utf16_at(t, b), 4); // é = 1, 😀 = 2, space = 1
    }
}
