//! Property and differential tests of the pure logic: every check the agent shows, every sentence
//! memory stores and every drill grade passes through these functions. `cargo test -p mypal-core props`.
use crate::{
    check::{fix_all, narrow, parse_spans, Span},
    config::CATEGORIES,
    goals::{fixed, normalize},
    llm::{clean, extract_json, list},
    patterns::contains_word,
    text::{sentences, utf16_at, utf16_len},
    writing::{indonesian_register, word_spans, MAX_WORD_SUGGESTIONS},
};
use proptest::prelude::*;
use serde_json::{json, Value};
use std::collections::HashSet;

/// Small vocabulary so words repeat and collide (the hard cases), with multi-byte and astral chars.
const VOCAB: [&str; 14] = ["a", "an", "and", "she", "go", "went", "has", "cat", "é", "😀", "kamu", "Anda", "rumahmu", "1.5"];
const PUNCT: [&str; 6] = [" ", " ", ". ", "! ", "? ", "\n"];

fn words(s: &str) -> Vec<&str> {
    s.split_whitespace().collect()
}

fn text() -> impl Strategy<Value = String> {
    prop::collection::vec((prop::sample::select(&VOCAB[..]), prop::sample::select(&PUNCT[..])), 0..14)
        .prop_map(|v| v.into_iter().map(|(w, p)| format!("{w}{p}")).collect())
}

fn phrase() -> impl Strategy<Value = String> {
    prop::collection::vec(prop::sample::select(&VOCAB[..]), 0..6).prop_map(|v| v.join(" "))
}

fn utf16_slice(s: &str, off: usize, len: usize) -> Option<String> {
    let u: Vec<u16> = s.encode_utf16().collect();
    String::from_utf16(u.get(off..off + len)?).ok()
}

fn all() -> Vec<String> {
    CATEGORIES.iter().map(|s| s.to_string()).collect()
}

/// Reference: apply one span at its own UTF-16 position in the checked input.
fn apply_at(input: &str, s: &Span) -> String {
    let u: Vec<u16> = input.encode_utf16().collect();
    let mut out: Vec<u16> = u[..s.offset].to_vec();
    out.extend(s.correction.encode_utf16());
    out.extend(&u[s.offset + s.length..]);
    String::from_utf16(&out).unwrap()
}

/// A model reply whose mistakes are mostly real substrings of the input.
fn reply_for(input: &str, picks: &[(usize, usize, String, usize)]) -> String {
    let w = words(input);
    let mistakes: Vec<Value> = picks
        .iter()
        .map(|(i, n, corr, cat)| {
            let original = if w.is_empty() { "zzz".to_string() } else { w[i % w.len()..(i % w.len() + n).min(w.len())].join(" ") };
            json!({"original": original, "correction": corr, "category": CATEGORIES[cat % CATEGORIES.len()], "explanation": "x"})
        })
        .collect();
    json!({"language": "en", "mistakes": mistakes}).to_string()
}

/// `reply_for` in the better-words shape: `words` of `{original, better, why}`.
fn words_reply_for(input: &str, picks: &[(usize, usize, String, usize)]) -> String {
    let v: Value = serde_json::from_str(&reply_for(input, picks)).unwrap();
    let words: Vec<Value> = v["mistakes"].as_array().unwrap().iter().map(|m| json!({"original": m["original"], "better": m["correction"], "why": "x"})).collect();
    json!({"language": "en", "words": words}).to_string()
}

fn json_obj() -> impl Strategy<Value = Value> {
    let leaf = prop_oneof![
        Just(Value::Null),
        any::<bool>().prop_map(Value::from),
        any::<i32>().prop_map(Value::from),
        "[a-z é😀]{0,8}".prop_map(Value::from),
    ];
    let v = leaf.prop_recursive(3, 24, 4, |inner| {
        prop_oneof![
            prop::collection::vec(inner.clone(), 0..4).prop_map(Value::from),
            prop::collection::btree_map("[a-z]{1,4}", inner, 0..4).prop_map(|m| Value::Object(m.into_iter().collect())),
        ]
    });
    prop::collection::btree_map("[a-z]{1,4}", v, 0..4).prop_map(|m| Value::Object(m.into_iter().collect()))
}

proptest! {
    // 512 cases per property by default; PROPTEST_CASES=20000 for a long run.
    #![proptest_config(ProptestConfig { cases: std::env::var("PROPTEST_CASES").ok().and_then(|v| v.parse().ok()).unwrap_or(512), ..ProptestConfig::default() })]

    // ---- text: sentence splitting and UTF-16 offsets (the AX API's unit) ----

    #[test]
    fn sentences_are_exact_trimmed_ordered_and_lossless(t in prop_oneof![text(), "\\PC*"]) {
        let ss = sentences(&t);
        let mut last_end = 0;
        for (off, s) in &ss {
            prop_assert!(!s.is_empty() && *s == s.trim());
            prop_assert_eq!(&t[*off..off + s.len()], *s);
            prop_assert!(*off >= last_end);
            last_end = off + s.len();
        }
        // Differential: no non-whitespace character is lost or invented.
        let a: String = t.chars().filter(|c| !c.is_whitespace()).collect();
        let b: String = ss.iter().flat_map(|(_, s)| s.chars()).filter(|c| !c.is_whitespace()).collect();
        prop_assert_eq!(a, b);
    }

    #[test]
    fn utf16_matches_reference(t in "\\PC*") {
        prop_assert_eq!(utf16_len(&t), t.chars().map(char::len_utf16).sum::<usize>());
        for (b, _) in t.char_indices().chain([(t.len(), ' ')]) {
            let u = utf16_at(&t, b);
            prop_assert_eq!(utf16_slice(&t, 0, u).unwrap(), &t[..b]);
        }
    }

    // ---- llm: tolerant JSON extraction from model replies ----

    #[test]
    fn extract_json_finds_the_object_in_noise(v in json_obj(), pre in "[a-zA-Z .,:\n]{0,30}", post in "[a-zA-Z .,:\n`]{0,30}", fence in any::<bool>()) {
        let body = serde_json::to_string(&v).unwrap();
        let reply = if fence { format!("<think>{{x}}</think>{pre}```json\n{body}\n```{post}") } else { format!("{pre}{body}{post}") };
        // Differential against serde_json on the bare object.
        prop_assert_eq!(extract_json(&reply), Some(serde_json::from_str::<Value>(&body).unwrap()));
    }

    #[test]
    fn llm_parsers_never_panic(s in "\\PC*") {
        let _ = extract_json(&s);
        let _ = clean(&s);
        for item in list(&s, "x") {
            prop_assert!(!item.is_empty() && item == item.trim());
        }
    }

    // ---- check: span narrowing and validation ----

    #[test]
    fn narrow_reproduces_the_correction(o in phrase(), c in phrase()) {
        let (off, part, repl) = narrow(&o, &c);
        prop_assert!(o[off..].starts_with(part));
        let mut rebuilt = words(&o[..off]);
        rebuilt.extend(words(&repl));
        rebuilt.extend(words(&o[off + part.len()..]));
        prop_assert_eq!(rebuilt, words(&c));
        prop_assert!(words(part).len() <= words(&o).len().max(1));
    }

    #[test]
    fn parse_spans_only_returns_valid_spans(
        input in text(),
        picks in prop::collection::vec((0usize..20, 1usize..9, phrase(), 0usize..10), 0..6),
        enabled in prop::sample::subsequence(CATEGORIES.to_vec(), 0..=CATEGORIES.len()),
    ) {
        let enabled: Vec<String> = enabled.into_iter().map(String::from).collect();
        let spans = parse_spans(&input, &reply_for(&input, &picks), "en", &enabled, &HashSet::new());
        let mut taken: Vec<(usize, usize)> = vec![];
        for s in &spans {
            prop_assert_eq!(utf16_slice(&input, s.offset, s.length), Some(s.original.clone()));
            prop_assert!(s.original != s.correction && !s.original.is_empty());
            prop_assert!(words(&s.original).len() <= 6);
            prop_assert!(enabled.contains(&s.category));
            prop_assert!(input.contains(&s.sentence) && s.sentence.contains(&s.original));
            prop_assert!(taken.iter().all(|&(a, b)| s.offset + s.length <= a || b <= s.offset), "overlap");
            taken.push((s.offset, s.offset + s.length));
        }
    }

    #[test]
    fn parse_spans_never_panics(input in "\\PC*", reply in prop_oneof!["\\PC*", json_obj().prop_map(|v| v.to_string())]) {
        let _ = parse_spans(&input, &reply, "en", &all(), &HashSet::new());
    }

    /// Differential: the stored corrected sentence (fix_all) equals applying each span at its own
    /// position, not at the first look-alike substring.
    #[test]
    fn fix_all_matches_positional_fix(
        input in text(),
        picks in prop::collection::vec((0usize..20, 1usize..3, phrase(), 0usize..10), 1..4),
    ) {
        let spans = parse_spans(&input, &reply_for(&input, &picks), "en", &all(), &HashSet::new());
        for s in spans.iter() {
            let one: Vec<Span> = vec![s.clone()];
            let fixed_input = apply_at(&input, s);
            let fixed_sentence = fix_all(&s.sentence, &one);
            let ok = fixed_input.contains(&fixed_sentence);
            prop_assert!(ok, "{:?} -> {:?} not in {:?}", s, fixed_sentence, fixed_input);
        }
    }

    #[test]
    fn dismissed_pairs_are_case_insensitive(input in text(), picks in prop::collection::vec((0usize..20, 1usize..3, phrase(), 0usize..10), 1..4)) {
        let reply = reply_for(&input, &picks);
        let spans = parse_spans(&input, &reply, "en", &all(), &HashSet::new());
        let ignored: HashSet<String> = spans.iter().map(|s| crate::check::ignore_key(&s.original.to_uppercase(), &s.correction.to_uppercase())).collect();
        for s in parse_spans(&input, &reply, "en", &all(), &ignored) {
            prop_assert!(!spans.iter().any(|d| d.original == s.original && d.correction == s.correction));
        }
    }

    // ---- writing: better words (F1-AC12) ----

    #[test]
    fn word_spans_valid(
        input in text(),
        picks in prop::collection::vec((0usize..20, 1usize..4, phrase(), 0usize..10), 0..8),
        mistake_picks in prop::collection::vec((0usize..20, 1usize..3, phrase(), 0usize..10), 0..3),
    ) {
        let mistakes = parse_spans(&input, &reply_for(&input, &mistake_picks), "en", &all(), &HashSet::new());
        let spans = word_spans(&input, &words_reply_for(&input, &picks), "en", &HashSet::new(), &mistakes);
        let mut per_sentence: std::collections::HashMap<&str, usize> = Default::default();
        for s in &spans {
            prop_assert_eq!(utf16_slice(&input, s.offset, s.length), Some(s.original.clone()));
            prop_assert_eq!(s.category.as_str(), "word");
            prop_assert!(s.original.to_lowercase() != s.correction.to_lowercase());
            prop_assert!(input.contains(&s.sentence) && s.sentence.contains(&s.original));
            prop_assert!(mistakes.iter().all(|m| s.offset + s.length <= m.offset || m.offset + m.length <= s.offset), "overlaps a mistake");
            *per_sentence.entry(s.sentence.as_str()).or_default() += 1;
        }
        prop_assert!(per_sentence.values().all(|&n| n <= MAX_WORD_SUGGESTIONS));
    }

    #[test]
    fn word_spans_never_panics(input in "\\PC*", reply in prop_oneof!["\\PC*", json_obj().prop_map(|v| v.to_string())]) {
        let _ = word_spans(&input, &reply, "en", &HashSet::new(), &[]);
    }

    // ---- goals: drill grading ----

    #[test]
    fn normalize_is_idempotent_and_ignores_spacing(s in "[a-zA-Z .!?]{0,30}") {
        let n = normalize(&s);
        prop_assert_eq!(normalize(&n), n.clone());
        prop_assert_eq!(normalize(&format!("  {} ", s.to_uppercase())), n);
    }

    #[test]
    fn fixed_grades_like_the_definition(pre in phrase(), post in phrase(), o in "[bfijlpqvxyz]{2,6}", c in "[bfijlpqvxyz]{2,6}") {
        // Letters outside VOCAB, so pre/post never contain the original or the correction.
        prop_assume!(o != c);
        let (good, shout, bad, both) = (format!("{pre} {c} {post}."), format!("{pre} {} {post}", c.to_uppercase()), format!("{pre} {o} {post}."), format!("{pre} {o} {c} {post}."));
        prop_assert!(fixed(&good, &o, &c));
        prop_assert!(fixed(&shout, &o, &c));
        prop_assert!(!fixed(&bad, &o, &c));
        prop_assert!(!fixed(&both, &o, &c));
    }

    // ---- patterns: whole-word match, differential vs a split reference ----

    #[test]
    fn contains_word_matches_reference(t in prop_oneof![text(), "\\PC{0,20}"], w in prop::sample::select(&["a", "an", "go", "cat", "é", "kamu", "Anda"][..])) {
        let reference = t.to_lowercase().split(|c: char| !c.is_alphanumeric()).any(|x| x == w.to_lowercase());
        prop_assert_eq!(contains_word(&t, w), reference);
    }

    // ---- writing: Indonesian register rule ----

    #[test]
    fn register_is_idempotent_and_keeps_punctuation(t in prop_oneof![text(), "\\PC{0,30}"], formal in any::<bool>()) {
        let once = indonesian_register(&t, formal);
        prop_assert_eq!(indonesian_register(&once, formal), once.clone());
        let non_alpha = |s: &str| s.chars().filter(|c| !c.is_alphabetic() && *c != ' ').collect::<String>();
        prop_assert_eq!(non_alpha(&once), non_alpha(&t));
        let bad: &[&str] = if formal { &["kamu", "kau", "engkau"] } else { &["anda"] };
        prop_assert!(!once.to_lowercase().split(|c: char| !c.is_alphabetic()).any(|w| bad.contains(&w)));
    }
}
