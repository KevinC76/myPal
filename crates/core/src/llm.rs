//! Pull a JSON object out of a model reply: small local models wrap it in prose, code fences or
//! leftover `<think>` tags.
use serde_json::Value;

/// The reply without reasoning tags or code fences.
pub fn clean(reply: &str) -> &str {
    let s = match reply.rfind("</think>") {
        Some(i) => &reply[i + "</think>".len()..],
        None => reply,
    };
    s.trim().trim_start_matches("```json").trim_start_matches("```").trim_end_matches("```").trim()
}

/// A list from `{"<key>": [...]}`, or, when the model ignored the format, one item per line.
pub fn list(reply: &str, key: &str) -> Vec<String> {
    let items: Vec<String> = match extract_json(reply) {
        Some(v) => v[key].as_array().into_iter().flatten().filter_map(|s| s.as_str().map(str::to_string)).collect(),
        None => clean(reply).lines().map(str::to_string).collect(),
    };
    items
        .iter()
        .map(|l| l.trim().trim_start_matches(|c: char| c.is_ascii_digit() || "-*•.) ".contains(c)).trim_matches('"').trim().to_string())
        .filter(|l| !l.is_empty())
        .collect()
}

pub fn extract_json(reply: &str) -> Option<Value> {
    let s = clean(reply);
    let start = s.find('{')?;
    let end = s.rfind('}')?;
    serde_json::from_str(s.get(start..=end)?).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_from_noise() {
        let r = "<think>\nhmm\n</think>\n\nSure:\n```json\n{\"a\": [1, {\"b\": 2}]}\n```\nDone.";
        assert_eq!(extract_json(r).unwrap()["a"][1]["b"], 2);
        assert!(extract_json("no json here").is_none());
        assert!(extract_json("{broken").is_none());
        assert_eq!(list("</think>\n1. send\n- dispatch\n", "x"), ["send", "dispatch"]);
        assert_eq!(list(r#"{"x":["a"," b "]}"#, "x"), ["a", "b"]);
        assert_eq!(clean("</think>\n\nLast night."), "Last night.");
    }
}
