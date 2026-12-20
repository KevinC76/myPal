//! F1 check: find mistakes in the text the user just wrote.
use crate::{chiron::RowExt, config::CATEGORIES, llm::extract_json, text, Pal};
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

/// One mistake found in the checked text. `offset`/`length` are UTF-16 units into that text.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Span {
    pub offset: usize,
    pub length: usize,
    pub original: String,
    pub correction: String,
    pub category: String,
    pub explanation: String,
    pub language: String,
    /// The sentence containing the mistake (what gets stored, never the whole document).
    pub sentence: String,
    /// UTF-16 offset of `original` inside `sentence` (0 in queue entries written before it existed).
    #[serde(default)]
    pub at: usize,
}

pub(crate) const SYSTEM: &str = r#"You are a careful proofreader for any language. List every real mistake: spelling, grammar (tense, agreement, articles, plurals), word_choice, punctuation, style. Each mistake is the SHORTEST exact substring of the text that is wrong, plus its replacement. Never return a whole sentence. Never flag correct text. Never translate: corrections stay in the text's own language.
Reply with JSON only.
Example text: "He have two cat and he dont like they."
Example reply: {"language":"en","mistakes":[{"original":"have","correction":"has","category":"grammar","explanation":"Third person singular takes 'has'."},{"original":"cat","correction":"cats","category":"grammar","explanation":"Plural after 'two'."},{"original":"dont","correction":"doesn't","category":"grammar","explanation":"Third person singular takes 'doesn't'."},{"original":"they","correction":"them","category":"grammar","explanation":"Object pronoun after a verb."}]}
Example text: "Saya pergi kepasar karna ibu bilang dimana tokonya."
Example reply: {"language":"id","mistakes":[{"original":"kepasar","correction":"ke pasar","category":"spelling","explanation":"Kata depan 'ke' ditulis terpisah."},{"original":"karna","correction":"karena","category":"spelling","explanation":"Ejaan baku adalah 'karena'."},{"original":"dimana","correction":"di mana","category":"spelling","explanation":"Kata depan 'di' ditulis terpisah."}]}
If there are no mistakes reply {"language":"<code>","mistakes":[]}."#;

/// Longest span the agent will underline, in words: longer "mistakes" are rewrites (anti-goal).
const MAX_WORDS: usize = 6;

/// Shrink (original, correction) to the words that actually differ, keeping one neighbour word
/// for pure insertions/deletions. Returns (byte offset inside original, original part, correction part).
pub fn narrow<'a>(original: &'a str, correction: &str) -> (usize, &'a str, String) {
    let ow: Vec<(usize, &str)> = original.split_whitespace().map(|w| (w.as_ptr() as usize - original.as_ptr() as usize, w)).collect();
    let cw: Vec<&str> = correction.split_whitespace().collect();
    let mut p = 0;
    while p < ow.len() && p < cw.len() && ow[p].1 == cw[p] {
        p += 1;
    }
    let mut q = 0;
    while q < ow.len() - p && q < cw.len() - p && ow[ow.len() - 1 - q].1 == cw[cw.len() - 1 - q] {
        q += 1;
    }
    let (mut a, mut b) = (p, ow.len() - q); // original words [a, b)
    let (mut ca, mut cb) = (p, cw.len() - q);
    if a == b || ca == cb {
        // Pure insertion or deletion: include a neighbour word on both sides of the edit.
        if a > 0 && ca > 0 { a -= 1; ca -= 1; } else if b < ow.len() && cb < cw.len() { b += 1; cb += 1; } else { return (0, original, correction.into()); }
    }
    let start = ow[a].0;
    let end = ow[b - 1].0 + ow[b - 1].1.len();
    (start, &original[start..end], cw[ca..cb].join(" "))
}


/// Every language whatlang detects, as (whatlang code, ISO 639-1 code): the languages a user can
/// pick in Settings (F7-AC12).
const ISO: [(&str, &str); 70] = [
    ("epo", "eo"), ("eng", "en"), ("rus", "ru"), ("cmn", "zh"), ("spa", "es"), ("por", "pt"), ("ita", "it"),
    ("ben", "bn"), ("fra", "fr"), ("deu", "de"), ("ukr", "uk"), ("kat", "ka"), ("ara", "ar"), ("hin", "hi"),
    ("jpn", "ja"), ("heb", "he"), ("yid", "yi"), ("pol", "pl"), ("amh", "am"), ("jav", "jv"), ("kor", "ko"),
    ("nob", "nb"), ("dan", "da"), ("swe", "sv"), ("fin", "fi"), ("tur", "tr"), ("nld", "nl"), ("hun", "hu"),
    ("ces", "cs"), ("ell", "el"), ("bul", "bg"), ("bel", "be"), ("mar", "mr"), ("kan", "kn"), ("ron", "ro"),
    ("slv", "sl"), ("hrv", "hr"), ("srp", "sr"), ("mkd", "mk"), ("lit", "lt"), ("lav", "lv"), ("est", "et"),
    ("tam", "ta"), ("vie", "vi"), ("urd", "ur"), ("tha", "th"), ("guj", "gu"), ("uzb", "uz"), ("pan", "pa"),
    ("aze", "az"), ("ind", "id"), ("tel", "te"), ("pes", "fa"), ("mal", "ml"), ("ori", "or"), ("mya", "my"),
    ("nep", "ne"), ("sin", "si"), ("khm", "km"), ("tuk", "tk"), ("aka", "ak"), ("zul", "zu"), ("sna", "sn"),
    ("afr", "af"), ("lat", "la"), ("slk", "sk"), ("cat", "ca"), ("tgl", "tl"), ("hye", "hy"), ("cym", "cy"),
];

/// ISO 639-1 codes of every language myPal can detect.
pub fn languages() -> Vec<&'static str> {
    ISO.iter().map(|(_, two)| *two).collect()
}

fn allowlist(langs: &[String]) -> Vec<whatlang::Lang> {
    langs
        .iter()
        .filter_map(|l| ISO.iter().find(|(_, two)| two == l).and_then(|(three, _)| whatlang::Lang::from_code(*three)))
        .collect()
}

/// Detection restricted to the languages the user writes in: reliable even on a short sentence.
/// None when none of them are supported by whatlang.
pub fn detect_among(s: &str, langs: &[String]) -> Option<String> {
    let allow = allowlist(langs);
    if allow.len() < 2 {
        return None;
    }
    let lang = whatlang::Detector::with_allowlist(allow).detect_lang(s)?;
    ISO.iter().find(|(three, _)| *three == lang.code()).map(|(_, two)| two.to_string())
}

/// Like [`detect_among`], but only a confident answer (whatlang's `is_reliable`).
pub fn detect_reliable(s: &str, langs: &[String]) -> Option<String> {
    let allow = allowlist(langs);
    if allow.len() < 2 {
        return None;
    }
    let info = whatlang::Detector::with_allowlist(allow).detect(s).filter(|i| i.is_reliable())?;
    ISO.iter().find(|(three, _)| *three == info.lang().code()).map(|(_, two)| two.to_string())
}

/// ISO 639-1 code from whatlang's detection.
pub fn detect_lang(s: &str) -> String {
    let code = whatlang::detect_lang(s).map(|l| l.code()).unwrap_or("eng");
    ISO.iter().find(|(three, _)| *three == code).map_or(code, |(_, two)| two).to_string()
}

impl Pal {
    /// Check `input` and return validated spans. Malformed model output yields no spans (F1-AC3).
    pub async fn check(&self, input: &str) -> Result<Vec<Span>> {
        if input.trim().is_empty() {
            return Ok(vec![]);
        }
        let hint = self.hint(input);
        let user = format!(
            "Language hint: {}. User writes in: {}.\nText:\n{input}",
            hint.as_deref().unwrap_or("detect it"),
            self.cfg.languages.join(", ")
        );
        let reply = self.llm.chat(SYSTEM, &user, 0.0).await?;
        let ignored = self.ignored_originals().await.unwrap_or_default();
        Ok(parse_spans(input, &reply, hint.as_deref().unwrap_or("en"), &self.cfg.categories, &ignored))
    }

    /// Short text fools open detection: prefer the user's own languages, else only a confident guess.
    pub(crate) fn hint(&self, input: &str) -> Option<String> {
        detect_among(input, &self.cfg.languages)
            .or_else(|| whatlang::detect(input).filter(|i| i.is_reliable()).map(|_| detect_lang(input)))
    }

    /// What the user said is not a mistake, as lowercase "original\u{1f}correction" pairs (a dismissed
    /// pair) or bare originals (every original of a suppressed pattern) (F1-AC6, F3-AC4).
    pub(crate) async fn ignored_originals(&self) -> Result<HashSet<String>> {
        let suppressed: HashSet<String> = self
            .db
            .query("SELECT id FROM patterns WHERE suppressed = 1", vec![])
            .await?
            .iter()
            .map(|r| r.s("id"))
            .collect();
        // ponytail: scans all mistakes per check; fine for one user's history, index by original if it grows.
        Ok(self
            .db
            .query("SELECT original, correction, outcome, pattern_id FROM mistakes", vec![])
            .await?
            .iter()
            .filter_map(|r| {
                if r.s("outcome") == "dismissed" {
                    Some(ignore_key(&r.s("original"), &r.s("correction")))
                } else if suppressed.contains(&r.s("pattern_id")) {
                    Some(r.s("original").to_lowercase())
                } else {
                    None
                }
            })
            .collect())
    }
}

pub fn ignore_key(original: &str, correction: &str) -> String {
    format!("{}\u{1f}{}", original.to_lowercase(), correction.to_lowercase())
}

/// `sentence` with this span's mistake fixed at its own position (falls back to the first match
/// for spans without a valid `at`).
pub fn fix_one(sentence: &str, s: &Span) -> String {
    let b = sentence.char_indices().map(|(i, _)| i).chain([sentence.len()]).find(|&i| text::utf16_at(sentence, i) == s.at);
    match b.filter(|&b| sentence[b..].starts_with(&s.original)) {
        Some(b) => format!("{}{}{}", &sentence[..b], s.correction, &sentence[b + s.original.len()..]),
        None => sentence.replacen(&s.original, &s.correction, 1),
    }
}

/// `sentence` with every span located in it fixed (for recording a whole check at once).
pub fn fix_all(sentence: &str, spans: &[Span]) -> String {
    let mut mine: Vec<&Span> = spans.iter().filter(|s| s.sentence == sentence).collect();
    mine.sort_by_key(|s| std::cmp::Reverse(s.at)); // right to left keeps earlier offsets valid
    mine.into_iter().fold(sentence.to_string(), |out, s| fix_one(&out, s))
}

/// Validate the model's reply against the real text. Pure, so it is unit-tested.
pub fn parse_spans(input: &str, reply: &str, hint: &str, enabled: &[String], ignored: &HashSet<String>) -> Vec<Span> {
    let Some(v) = extract_json(reply) else { return vec![] };
    let lang = v["language"].as_str().filter(|l| l.len() == 2).unwrap_or(hint).to_lowercase();
    let sentences = text::sentences(input);
    let mut used: Vec<(usize, usize)> = vec![];
    let mut out = vec![];
    for m in v["mistakes"].as_array().into_iter().flatten() {
        let original = m["original"].as_str().unwrap_or("").trim();
        let correction = m["correction"].as_str().unwrap_or("").trim();
        let mut category = m["category"].as_str().unwrap_or("").to_lowercase().replace(' ', "_");
        if !CATEGORIES.contains(&category.as_str()) {
            category = "grammar".into();
        }
        if original.is_empty() || original == correction || !enabled.contains(&category) {
            continue;
        }
        // Locate the first occurrence not already claimed by an earlier span.
        let mut from = 0;
        let found = loop {
            match input[from..].find(original) {
                Some(i) => {
                    let (a, b) = (from + i, from + i + original.len());
                    if used.iter().any(|&(x, y)| a < y && x < b) {
                        from = b;
                        continue;
                    }
                    break Some((a, b));
                }
                None => break None,
            }
        };
        let Some((a0, _)) = found else { continue };
        let (off, original, correction) = narrow(original, correction);
        if original.split_whitespace().count() > MAX_WORDS || original == correction {
            continue;
        }
        // Feedback is stored as the narrowed pair the user saw, so compare after narrowing.
        if ignored.contains(&original.to_lowercase()) || ignored.contains(&ignore_key(original, &correction)) {
            continue;
        }
        let (a, b) = (a0 + off, a0 + off + original.len());
        // A "mistake" across a sentence boundary cannot be stored with its sentence: drop it.
        let Some(&(s0, sentence)) = sentences.iter().rev().find(|(s, _)| *s <= a).filter(|(s, t)| b <= s + t.len()) else { continue };
        used.push((a, b));
        out.push(Span {
            offset: text::utf16_at(input, a),
            length: text::utf16_len(original),
            original: original.into(),
            correction,
            category,
            explanation: m["explanation"].as_str().unwrap_or("").trim().into(),
            language: lang.clone(),
            sentence: sentence.into(),
            at: text::utf16_at(input, a) - text::utf16_at(input, s0),
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all() -> Vec<String> {
        CATEGORIES.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn validates_spans() {
        let input = "Hello. She go to school yesterday and buyed a apple.";
        let reply = r#"</think>```json
{"language":"en","mistakes":[
 {"original":"go","correction":"went","category":"grammar","explanation":"Past tense."},
 {"original":"buyed","correction":"bought","category":"Spelling","explanation":"Irregular verb."},
 {"original":"not in text","correction":"x","category":"grammar","explanation":""},
 {"original":"a apple","correction":"an apple","category":"grammar","explanation":"Article."},
 {"original":"Hello","correction":"Hello","category":"style","explanation":"no-op"}]}```"#;
        let s = parse_spans(input, reply, "en", &all(), &HashSet::new());
        assert_eq!(s.len(), 3);
        assert_eq!((s[0].offset, s[0].length), (11, 2));
        assert_eq!(s[0].sentence, "She go to school yesterday and buyed a apple.");
        assert_eq!(s[1].category, "spelling");
        assert_eq!(&input[s[2].offset..s[2].offset + s[2].length], "a");
    }

    #[test]
    fn honours_settings_and_feedback() {
        let input = "She go home.";
        let reply = r#"{"mistakes":[{"original":"go","correction":"goes","category":"grammar"}]}"#;
        let ignored: HashSet<String> = ["go".to_string()].into();
        assert!(parse_spans(input, reply, "en", &all(), &ignored).is_empty());
        // A dismissed pair only hides that pair.
        let dismissed: HashSet<String> = [ignore_key("go", "went")].into();
        assert_eq!(parse_spans(input, reply, "en", &all(), &dismissed).len(), 1);
        let dismissed: HashSet<String> = [ignore_key("Go", "GOES")].into();
        assert!(parse_spans(input, reply, "en", &all(), &dismissed).is_empty());
        assert!(parse_spans(input, reply, "en", &["spelling".into()], &HashSet::new()).is_empty());
        assert!(parse_spans(input, "garbage", "en", &all(), &HashSet::new()).is_empty());
        assert_eq!(parse_spans(input, reply, "en", &all(), &HashSet::new())[0].language, "en");
    }

    #[test]
    fn narrows_to_changed_words() {
        assert_eq!(narrow("she go to the", "she went to the"), (4, "go", "went".into()));
        assert_eq!(narrow("buy a apple", "buy an apple"), (4, "a", "an".into()));
        assert_eq!(narrow("I like cats", "I really like cats"), (0, "I", "I really".into()));
        let long = "Kemarin saya pergi ke pasar dan membeli sayur sayuran yang segar.";
        assert_eq!(narrow(long, "Kemarin saya pergi ke pasar dan membeli sayur yang segar.").1, "sayur sayuran");
    }

    #[test]
    fn detects_among_user_languages() {
        let langs = ["en".to_string(), "id".to_string()];
        assert_eq!(detect_among("Aku tidak bisa datang karna aku sakit.", &langs).as_deref(), Some("id"));
        assert_eq!(detect_among("They was very happy.", &langs).as_deref(), Some("en"));
        assert_eq!(detect_among("Where do you live?", &langs).as_deref(), Some("en"));
    }

    #[test]
    fn every_whatlang_language_is_listed_once() {
        assert_eq!(ISO.len(), whatlang::Lang::all().len());
        for l in whatlang::Lang::all() {
            assert_eq!(ISO.iter().filter(|(three, _)| *three == l.code()).count(), 1, "{}", l.code());
        }
        let mut two: Vec<_> = languages();
        two.sort();
        two.dedup();
        assert_eq!(two.len(), ISO.len());
        let langs: Vec<String> = ["zh", "ja", "de"].map(String::from).into();
        assert_eq!(detect_among("Ich habe gestern einen Apfel gegessen.", &langs).as_deref(), Some("de"));
        assert_eq!(detect_among("我昨天去了学校。", &langs).as_deref(), Some("zh"));
        assert_eq!(detect_lang("Я вчера ходил в школу и встретил друга."), "ru");
    }

    #[test]
    fn detects_language() {
        assert_eq!(detect_lang("Saya pergi ke pasar kemarin untuk membeli sayur dan buah"), "id");
        assert_eq!(detect_lang("She went to the market yesterday to buy vegetables"), "en");
    }
}
