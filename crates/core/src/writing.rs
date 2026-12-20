//! F4 improve and F5 translate.
use crate::{check::{detect_among, detect_lang, fix_one, ignore_key, parse_spans}, goals::normalize, llm::{clean, extract_json, list}, text, Pal, Span};
use anyhow::{bail, Result};
use serde::Serialize;
use serde_json::json;
use std::collections::{HashMap, HashSet};

/// English name of an ISO 639-1 code for prompts (small models misread bare codes such as "id").
pub fn lang_name(code: &str) -> &str {
    match code {
        "ar" => "Arabic", "bn" => "Bengali", "cs" => "Czech", "da" => "Danish", "de" => "German", "el" => "Greek",
        "en" => "English", "es" => "Spanish", "fa" => "Persian", "fi" => "Finnish", "fr" => "French", "he" => "Hebrew",
        "hi" => "Hindi", "hu" => "Hungarian", "id" => "Indonesian", "it" => "Italian", "ja" => "Japanese",
        "jv" => "Javanese", "ko" => "Korean", "ms" => "Malay", "nl" => "Dutch", "no" => "Norwegian", "pl" => "Polish",
        "pt" => "Portuguese", "ro" => "Romanian", "ru" => "Russian", "sv" => "Swedish", "th" => "Thai",
        "tr" => "Turkish", "vi" => "Vietnamese", "zh" => "Chinese", "uk" => "Ukrainian", "tl" => "Filipino",
        "sw" => "Swahili", "ur" => "Urdu", "ta" => "Tamil", "su" => "Sundanese", "bg" => "Bulgarian",
        "hr" => "Croatian", "sk" => "Slovak", other => other,
    }
}

pub const TONES: [&str; 4] = ["neutral", "formal", "casual", "concise"];

/// ISO 639-1 codes the translator accepts as targets.
pub const LANGS: [&str; 40] = [
    "ar", "bg", "bn", "cs", "da", "de", "el", "en", "es", "fa", "fi", "fr", "he", "hi", "hr", "hu", "id", "it", "ja",
    "jv", "ko", "ms", "nl", "no", "pl", "pt", "ro", "ru", "sk", "su", "sv", "sw", "ta", "th", "tl", "tr", "uk", "ur",
    "vi", "zh",
];

#[derive(Debug, Serialize)]
pub struct Translation {
    pub source_lang: String,
    pub target_lang: String,
    pub formality: String,
    pub text: String,
}

impl Pal {
    /// 2–3 rewrites of a sentence, or alternatives for a single word, in a tone (F4-AC1/2).
    pub async fn improve(&self, text: &str, tone: &str) -> Result<Vec<String>> {
        if !TONES.contains(&tone) {
            crate::user_bail!("tone must be one of {}", TONES.join(", "));
        }
        let word = !text.trim().contains(char::is_whitespace);
        let task = if word {
            "Give 3 alternative words or short phrases for the given word, in the same language"
        } else {
            "Rewrite the given text 3 different ways in the same language, keeping its meaning"
        };
        let reply = self
            .llm
            .chat(
                &format!("{task}. Tone: {tone}. Reply with JSON only: {{\"rewrites\":[\"...\",\"...\",\"...\"]}}"),
                text,
                0.7,
            )
            .await?;
        let mut out = list(&reply, "rewrites");
        out.retain(|r| r != text.trim());
        if tone == "concise" && !word {
            let n = text.trim().chars().count();
            let shorter: Vec<String> = out.iter().filter(|r| r.chars().count() < n).cloned().collect();
            if !shorter.is_empty() {
                out = shorter;
            }
        }
        out.truncate(3);
        if out.is_empty() {
            bail!("the model returned no usable rewrites");
        }
        Ok(out)
    }

    /// Translate with automatic source detection and a formality setting (F5-AC1/2).
    pub async fn translate(&self, text: &str, target: &str, formality: &str) -> Result<Translation> {
        if !LANGS.contains(&target) && target != "zh" && target != "uk" {
            crate::user_bail!("unsupported target language {target}: use an ISO 639-1 code such as en, id, ja");
        }
        if !["default", "formal", "informal"].contains(&formality) {
            crate::user_bail!("formality must be default, formal or informal");
        }
        // Short text fools detection: trust whatlang only when it is confident, else the model says.
        let guess = whatlang::detect(text)
            .filter(|i| i.is_reliable())
            .map(|_| detect_lang(text))
            .or_else(|| crate::check::detect_among(text, &self.cfg.languages));
        let register = match formality {
            "formal" => "formal: polite wording and formal pronouns (e.g. Indonesian 'Anda', German 'Sie', French 'vous')",
            "informal" => "informal: casual, friendly wording and informal pronouns (e.g. Indonesian 'kamu', German 'du', French 'tu')",
            _ => "natural: what a native speaker would normally write",
        };
        let reply = self
            .llm
            .chat(
                &format!("You are a professional translator. Translate the text between <<< and >>> {} into {}. Register: {register}. Translate only that text; never translate these instructions. Reply with JSON only: {{\"source\":\"<ISO 639-1 code of the original>\",\"translation\":\"...\"}}", guess.as_deref().map(|g| format!("from {}", lang_name(g))).unwrap_or_default(), lang_name(target)),
                &format!("<<<\n{text}\n>>>"),
                0.2,
            )
            .await?;
        let parsed = extract_json(&reply);
        let source = guess
            .or_else(|| parsed.as_ref().and_then(|v| v["source"].as_str()).filter(|s| s.len() == 2).map(str::to_lowercase))
            .unwrap_or_else(|| detect_lang(text));
        let t = match parsed {
            Some(v) => v["translation"].as_str().map(|s| s.trim().to_string()),
            None => Some(clean(&reply).trim_start_matches("<<<").trim_end_matches(">>>").trim().trim_matches('"').to_string()),
        }
        .filter(|s| !s.is_empty());
        // A raw JSON object inside the text: take its translation.
        let t = t.map(|s| match extract_json(&s) {
            Some(v) if s.trim_start().starts_with('{') => v["translation"].as_str().unwrap_or(&s).trim().to_string(),
            _ => s,
        });
        let Some(mut t) = t else { bail!("the model returned no translation") };
        if degenerate(&t, text) {
            bail!("the model could not translate this into {}; try again, or use a stronger model", lang_name(target));
        }
        if target == "id" && formality != "default" {
            t = indonesian_register(&t, formality == "formal");
        }
        Ok(Translation { source_lang: source, target_lang: target.into(), formality: formality.into(), text: t })
    }

    /// Alternatives for a word or phrase inside a translation (F5-AC3).
    pub async fn alternatives(&self, phrase: &str, translation: &str, target: &str) -> Result<Vec<String>> {
        if phrase.trim().is_empty() || !translation.to_lowercase().contains(&phrase.trim().to_lowercase()) {
            crate::user_bail!("\"{phrase}\" is not part of the translation");
        }
        let reply = self
            .llm
            .chat(
                &format!("Suggest 3 different {name} words or phrases that could replace the given phrase in the sentence without changing its meaning. Every suggestion must be in {name}. Never repeat the phrase itself.\nExample: Sentence: The weather is nice today. Phrase: nice\nReply: {{\"alternatives\":[\"pleasant\",\"lovely\",\"fine\"]}}\nReply with JSON only.", name = lang_name(target)),
                &format!("Sentence: {translation}\nPhrase: {phrase}"),
                0.6,
            )
            .await?;
        let mut out = list(&reply, "alternatives");
        let max_words = phrase.split_whitespace().count() + 2;
        out.retain(|a| {
            // "new" -> "newspaper": a suggestion built on the phrase itself is not an alternative.
            !a.to_lowercase().contains(&phrase.trim().to_lowercase())
                && !["pleasant", "lovely", "fine"].contains(&a.as_str())
                && a.split_whitespace().count() <= max_words
        });
        out.dedup();
        out.truncate(3);
        Ok(out)
    }
}

const BETTER: &str = r#"You edit writing so it reads clearly and directly. Given one sentence, decide whether a clearly more effective version exists: shorter, clearer or more direct, with the same meaning, the same facts and the same language. Do not change correct wording just to change it. Never translate.
Reply with JSON only: {"better": "<the improved sentence>", "why": "<one short reason>"}, or {"better": null} when the sentence is already clear.
Example: "I am writing this email in order to let you know that the meeting has been moved to a later time."
Reply: {"better": "The meeting has been moved to a later time.", "why": "Says the point at once."}
Example: "Saya ingin memberitahukan kepada Anda semua bahwa rapat yang tadinya dijadwalkan hari ini diundur ke besok."
Reply: {"better": "Rapat hari ini diundur ke besok.", "why": "Lebih ringkas, makna sama."}
Example: "The report is ready."
Reply: {"better": null}"#;

/// A runaway generation: far longer than the source, or one word repeated many times in a row.
pub fn degenerate(out: &str, source: &str) -> bool {
    if out.chars().count() > source.chars().count() * 4 + 80 {
        return true;
    }
    let words: Vec<String> = out.split_whitespace().map(|w| w.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase()).collect();
    words.windows(6).any(|w| w.iter().all(|x| !x.is_empty() && *x == w[0]))
}

/// Whether a model's rewrite is worth showing: different words, not longer than the original by
/// more than a fifth, several words long, one line, and (when detectable) the same language.
pub fn worth_it(original: &str, better: &str, langs: &[String]) -> bool {
    let (o, b) = (original.trim(), better.trim());
    if b.is_empty() || b.contains('\n') || normalize(o) == normalize(b) || b.split_whitespace().count() < 3 {
        return false;
    }
    if b.chars().count() * 5 > o.chars().count() * 6 {
        return false;
    }
    match (detect_among(o, langs), detect_among(b, langs)) {
        (Some(x), Some(y)) => x == y,
        _ => true,
    }
}

impl Pal {
    /// A clearer, more effective version of one sentence (category "clarity"), or None when the
    /// sentence is fine or too short to bother. Spans cover the whole sentence.
    pub async fn better_sentence(&self, sentence: &str) -> Result<Option<Span>> {
        let s = sentence.trim();
        if s.split_whitespace().count() < 8 {
            return Ok(None);
        }
        let reply = self.llm.chat(BETTER, s, 0.0).await?;
        Ok(better_span(s, &extract_json(&reply).unwrap_or_default(), &self.cfg.languages))
    }
}

/// The whole-sentence "clarity" span for a `{"better": ..., "why": ...}` object, when the rewrite
/// is worth showing (`worth_it`). `s` is the trimmed sentence.
fn better_span(s: &str, v: &serde_json::Value, langs: &[String]) -> Option<Span> {
    let better = v["better"].as_str().unwrap_or("").trim();
    if !worth_it(s, better, langs) {
        return None;
    }
    Some(Span {
        offset: 0,
        length: text::utf16_len(s),
        original: s.into(),
        correction: better.into(),
        category: "clarity".into(),
        explanation: v["why"].as_str().unwrap_or("").trim().into(),
        language: detect_among(s, langs).unwrap_or_else(|| detect_lang(s)),
        sentence: s.into(),
        at: 0,
    })
}

const WORDS: &str = r#"You help a writer choose stronger words. Given a text, find words or short phrases that are correct but weak, vague or unnatural, and give one stronger word or phrase for each, with the same meaning and in the same language. Never report mistakes (spelling, grammar, punctuation): only correct wording that could be stronger. Never translate. At most 3, each the SHORTEST exact substring of the text.
Reply with JSON only: {"language":"<code>","words":[{"original":"<exact substring>","better":"<stronger word>","why":"<one short reason>"}]}, or {"words":[]} when the wording is already strong.
Example text: "The new office is very big."
Reply: {"language":"en","words":[{"original":"very big","better":"huge","why":"One strong word instead of two weak ones."}]}
Example text: "Film itu sangat bagus."
Reply: {"language":"id","words":[{"original":"sangat bagus","better":"memukau","why":"Satu kata yang lebih kuat."}]}
Example text: "The meeting starts at nine."
Reply: {"words":[]}"#;

/// Most better-word suggestions shown in one sentence (F1-AC12).
pub const MAX_WORD_SUGGESTIONS: usize = 3;

/// Letters and digits only, lowercased: a case or punctuation change is not a better word.
fn letters(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

/// Validate a better-words reply against the real text (category "word"). Located like mistakes
/// (`parse_spans`); drops no-ops, ranges overlapping a mistake, repeats of a mistake's fix, and
/// keeps at most [`MAX_WORD_SUGGESTIONS`] per sentence. `mistakes` are spans into the same `input`.
pub fn word_spans(input: &str, reply: &str, hint: &str, ignored: &HashSet<String>, mistakes: &[Span]) -> Vec<Span> {
    let Some(v) = extract_json(reply) else { return vec![] };
    let words: Vec<_> = v["words"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|w| json!({"original": w["original"], "correction": w["better"], "category": "word_choice", "explanation": w["why"]}))
        .collect();
    let mapped = json!({"language": v["language"], "mistakes": words}).to_string();
    let fixes: HashSet<String> = mistakes.iter().map(|m| ignore_key(&m.original, &m.correction)).collect();
    let mut per_sentence: HashMap<String, usize> = HashMap::new();
    parse_spans(input, &mapped, hint, &["word_choice".into()], ignored)
        .into_iter()
        .filter(|s| letters(&s.original) != letters(&s.correction) && !fixes.contains(&ignore_key(&s.original, &s.correction)))
        .filter(|s| !mistakes.iter().any(|m| m.offset < s.offset + s.length && s.offset < m.offset + m.length))
        .filter(|s| {
            let n = per_sentence.entry(s.sentence.clone()).or_default();
            *n += 1;
            *n <= MAX_WORD_SUGGESTIONS
        })
        .map(|s| Span { category: "word".into(), ..s })
        .collect()
}

/// The better word keeps the sentence's language: the sentence with it in, and the word itself
/// when confidently detected, are in the same language as the sentence (when detectable).
/// shortcut: a single foreign word is rarely detectable, so it can pass; add a word list if it shows up.
pub fn same_language(s: &Span, langs: &[String]) -> bool {
    let Some(lang) = detect_among(&s.sentence, langs) else { return true };
    let word = crate::check::detect_reliable(&s.correction, langs);
    detect_among(&fix_one(&s.sentence, s), langs).is_none_or(|l| l == lang) && word.is_none_or(|l| l == lang)
}

impl Pal {
    /// Stronger words for correct but weak ones in `text` (F1-AC12). `mistakes` are the check's
    /// spans for the same text: a better word never overlaps one. Empty text sends no request.
    pub async fn better_words(&self, text: &str, mistakes: &[Span]) -> Result<Vec<Span>> {
        if text.trim().is_empty() {
            return Ok(vec![]);
        }
        let hint = self.hint(text);
        let user = format!("Language hint: {}.\nText:\n{text}", hint.as_deref().unwrap_or("detect it"));
        let reply = self.llm.chat(WORDS, &user, 0.0).await?;
        let ignored = self.ignored_originals().await.unwrap_or_default();
        let mut out = word_spans(text, &reply, hint.as_deref().unwrap_or("en"), &ignored, mistakes);
        out.retain(|s| same_language(s, &self.cfg.languages));
        Ok(out)
    }
}

/// What one combined call returns for a sentence: the mistakes, and the optional suggestions
/// (category "word" and "clarity") that are not mistakes.
#[derive(Debug, Default)]
pub struct Review {
    pub mistakes: Vec<Span>,
    pub more: Vec<Span>,
}

const WORDS_ADDON: &str = r#"
In the same JSON object also add "words": at most 3 words or short phrases that are correct but weak, vague or unnatural, each {"original":"<the SHORTEST exact substring>","better":"<one stronger word or phrase, same meaning, same language>","why":"<one short reason>"}. Never put a mistake there. Use [] when the wording is already strong."#;

const BETTER_ADDON: &str = r#"
Also add "better": {"better":"<the whole sentence rewritten clearly shorter, clearer or more direct, with the same meaning, the same facts and the same language>","why":"<one short reason>"}, or null when the sentence is already clear. Do not change correct wording just to change it."#;

/// The check prompt, plus only the sections the user wants: fewer tokens per request.
pub fn review_system(words: bool, better: bool) -> String {
    let mut s = crate::check::SYSTEM.to_string();
    if words {
        s.push_str(WORDS_ADDON);
    }
    if better {
        s.push_str(BETTER_ADDON);
    }
    s
}

/// Validate a combined reply against the real sentence. Pure. A section that is absent, malformed
/// or not asked for yields nothing; the mistakes never depend on the other sections.
#[allow(clippy::too_many_arguments)]
pub fn parse_review(input: &str, reply: &str, hint: &str, enabled: &[String], ignored: &HashSet<String>, langs: &[String], words: bool, better: bool) -> Review {
    let mistakes = parse_spans(input, reply, hint, enabled, ignored);
    let mut more = vec![];
    if let Some(v) = extract_json(reply) {
        if words {
            let mut w = word_spans(input, reply, hint, ignored, &mistakes);
            w.retain(|s| same_language(s, langs));
            more.extend(w);
        }
        if better {
            more.extend(better_span(input.trim(), &v["better"], langs));
        }
    }
    Review { mistakes, more }
}

impl Pal {
    /// Mistakes plus better words and a clearer sentence in ONE request (a sentence of fewer than
    /// 8 words gets no clearer-sentence section, as in `better_sentence`).
    pub async fn review(&self, sentence: &str, words: bool, better: bool) -> Result<Review> {
        let s = sentence.trim();
        if s.is_empty() {
            return Ok(Review::default());
        }
        let better = better && s.split_whitespace().count() >= 8;
        let hint = self.hint(sentence);
        let user = format!(
            "Language hint: {}. User writes in: {}.\nText:\n{sentence}",
            hint.as_deref().unwrap_or("detect it"),
            self.cfg.languages.join(", ")
        );
        let reply = self.llm.chat(&review_system(words, better), &user, 0.0).await?;
        let ignored = self.ignored_originals().await.unwrap_or_default();
        Ok(parse_review(sentence, &reply, hint.as_deref().unwrap_or("en"), &self.cfg.categories, &ignored, &self.cfg.languages, words, better))
    }
}

/// ponytail: small models ignore the register instruction, so Indonesian (where it is a pronoun
/// switch) is enforced by rule: formal uses "Anda", informal "kamu". Other languages rely on the
/// prompt; add a rule here when a language needs it (German Sie/du also changes verbs).
pub fn indonesian_register(text: &str, formal: bool) -> String {
    const NOT_POSSESSIVE: [&str; 9] = ["ilmu", "jamu", "temu", "bertemu", "ketemu", "ramu", "kamu", "jemu", "tamu"];
    let mut out = String::with_capacity(text.len() + 8);
    let mut word = String::new();
    let flush = |w: &mut String, out: &mut String| {
        let lower = w.to_lowercase();
        let cap = w.chars().next().is_some_and(char::is_uppercase);
        let rep = if formal {
            match lower.as_str() {
                "kamu" | "kau" | "engkau" | "dikau" => Some("Anda".to_string()),
                l if l.len() > 4 && l.ends_with("mu") && !NOT_POSSESSIVE.contains(&l) => {
                    Some(format!("{} Anda", &w[..w.len() - 2]))
                }
                _ => None,
            }
        } else {
            (lower == "anda").then(|| if cap { "Kamu".to_string() } else { "kamu".to_string() })
        };
        out.push_str(rep.as_deref().unwrap_or(w));
        w.clear();
    };
    for c in text.chars() {
        if c.is_alphabetic() {
            word.push(c);
        } else {
            flush(&mut word, &mut out);
            out.push(c);
        }
    }
    flush(&mut word, &mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::indonesian_register as r;

    const REVIEW_INPUT: &str = "The new office is very big and she go there every single day of the week.";
    const REVIEW_REPLY: &str = r#"{"language":"en",
 "mistakes":[{"original":"go","correction":"goes","category":"grammar","explanation":"Third person."}],
 "words":[{"original":"very big","better":"huge","why":"One strong word."}],
 "better":{"better":"The new office is huge and she goes there daily.","why":"Shorter."}}"#;

    fn review(reply: &str, words: bool, better: bool) -> super::Review {
        let enabled: Vec<String> = crate::config::CATEGORIES.iter().map(|s| s.to_string()).collect();
        let langs = vec!["en".to_string(), "id".to_string()];
        super::parse_review(REVIEW_INPUT, reply, "en", &enabled, &Default::default(), &langs, words, better)
    }

    #[test]
    fn review_reply_gives_mistakes_words_and_better() {
        let r = review(REVIEW_REPLY, true, true);
        assert_eq!(r.mistakes.len(), 1);
        assert_eq!(r.mistakes[0].category, "grammar");
        let cats: Vec<&str> = r.more.iter().map(|s| s.category.as_str()).collect();
        assert_eq!(cats, ["word", "clarity"]);
    }

    #[test]
    fn review_ignores_sections_not_asked_for() {
        let r = review(REVIEW_REPLY, false, false);
        assert_eq!(r.mistakes.len(), 1);
        assert!(r.more.is_empty());
        let only_words: Vec<String> = review(REVIEW_REPLY, true, false).more.into_iter().map(|s| s.category).collect();
        assert_eq!(only_words, ["word"]);
    }

    #[test]
    fn review_survives_a_missing_section() {
        let r = review(r#"{"language":"en","mistakes":[{"original":"go","correction":"goes","category":"grammar"}]}"#, true, true);
        assert_eq!(r.mistakes.len(), 1);
        assert!(r.more.is_empty());
    }

    #[test]
    fn review_of_non_json_is_empty() {
        let r = review("sorry, I cannot", true, true);
        assert!(r.mistakes.is_empty() && r.more.is_empty());
    }

    #[test]
    fn review_system_carries_only_wanted_sections() {
        assert_eq!(super::review_system(false, false), crate::check::SYSTEM);
        let w = super::review_system(true, false);
        assert!(w.contains("\"words\"") && !w.contains("clearly shorter"));
        let b = super::review_system(false, true);
        assert!(b.contains("clearly shorter") && !b.contains("\"words\""));
    }

    #[test]
    fn runaway_translation() {
        assert!(super::degenerate(&format!("Habari {}", "kaka ".repeat(1000)), "Good morning, how are you today?"));
        assert!(super::degenerate("kaka kaka kaka kaka kaka kaka", "Hi"));
        assert!(!super::degenerate("Asante sana.", "Thank you very much."));
        assert!(!super::degenerate("Selamat pagi, apa kabar hari ini?", "Good morning, how are you today?"));
    }

    #[test]
    fn rewrite_filter() {
        let langs = ["en".to_string(), "id".to_string()];
        let o = "I am writing this email in order to let you know that the meeting has moved.";
        assert!(super::worth_it(o, "The meeting has moved to a later time.", &langs));
        assert!(!super::worth_it(o, o, &langs));
        assert!(!super::worth_it(o, "  i am writing this email in order to let you know that the meeting has moved ", &langs));
        assert!(!super::worth_it(o, "", &langs));
        assert!(!super::worth_it("The cat sat.", "The small grey cat sat down quietly on the soft mat.", &langs));
        assert!(!super::worth_it(o, "Saya menulis email ini untuk memberi tahu bahwa rapat sudah dipindahkan.", &langs));
    }

    fn mistakes(t: &str, reply: &str) -> Vec<crate::Span> {
        crate::check::parse_spans(t, reply, "en", &crate::config::Config::default().categories, &Default::default())
    }

    #[test]
    fn word_spans_maps_and_caps() {
        let t = "The new office is very big and very nice and very old and very far.";
        let reply = r#"{"language":"en","words":[
          {"original":"very big","better":"huge","why":"One strong word."},
          {"original":"very nice","better":"lovely","why":"x"},
          {"original":"very old","better":"ancient","why":"x"},
          {"original":"very far","better":"remote","why":"x"}]}"#;
        let w = super::word_spans(t, reply, "en", &Default::default(), &[]);
        assert_eq!(w.len(), super::MAX_WORD_SUGGESTIONS);
        assert_eq!((w[0].original.as_str(), w[0].correction.as_str(), w[0].category.as_str()), ("very big", "huge", "word"));
        assert_eq!(w[0].explanation, "One strong word.");
        assert_eq!((w[0].offset, w[0].length), (18, 8));
    }

    #[test]
    fn word_spans_skip_mistake_overlap() {
        let t = "She go to a very big office.";
        let m = mistakes(t, r#"{"mistakes":[{"original":"go","correction":"goes","category":"grammar","explanation":""},{"original":"very","correction":"really","category":"style","explanation":""}]}"#);
        let reply = r#"{"words":[{"original":"very big","better":"huge","why":"x"},{"original":"office","better":"workplace","why":"x"}]}"#;
        let w = super::word_spans(t, reply, "en", &Default::default(), &m);
        assert_eq!(w.iter().map(|s| s.original.as_str()).collect::<Vec<_>>(), ["office"]);
    }

    #[test]
    fn word_spans_skip_duplicates_of_a_mistake() {
        let t = "She go home and she go out.";
        let m = mistakes(t, r#"{"mistakes":[{"original":"go","correction":"goes","category":"grammar","explanation":""}]}"#);
        let reply = r#"{"words":[{"original":"she go out","better":"she goes out","why":"x"}]}"#;
        assert!(super::word_spans(t, reply, "en", &Default::default(), &m).is_empty());
    }

    #[test]
    fn word_spans_drop_no_ops() {
        let t = "The report is very good.";
        let reply = r#"{"words":[{"original":"very good","better":"Very Good","why":"x"},{"original":"report","better":"report.","why":"x"},{"original":"not here","better":"x","why":"x"}]}"#;
        assert!(super::word_spans(t, reply, "en", &Default::default(), &[]).is_empty());
        let dismissed = [crate::check::ignore_key("very good", "excellent")].into();
        assert!(super::word_spans(t, r#"{"words":[{"original":"very good","better":"excellent","why":"x"}]}"#, "en", &dismissed, &[]).is_empty());
        assert!(super::word_spans(t, "garbage", "en", &Default::default(), &[]).is_empty());
    }

    #[test]
    fn word_keeps_the_language() {
        let langs = ["en".to_string(), "id".to_string()];
        let t = "The film we watched last night was very good.";
        let w = |better: &str| super::word_spans(t, &format!(r#"{{"words":[{{"original":"very good","better":"{better}","why":"x"}}]}}"#), "en", &Default::default(), &[]).remove(0);
        assert!(super::same_language(&w("excellent"), &langs));
        assert!(!super::same_language(&w("sangat bagus sekali"), &langs));
    }

    #[test]
    fn indonesian_register_rule() {
        assert_eq!(r("Kamu tinggal di mana?", true), "Anda tinggal di mana?");
        assert_eq!(r("Bisa kau kirim laporan?", true), "Bisa Anda kirim laporan?");
        assert_eq!(r("Terima kasih atas bantuanmu.", true), "Terima kasih atas bantuan Anda.");
        assert_eq!(r("Saya bertemu tamu dengan ilmu.", true), "Saya bertemu tamu dengan ilmu.");
        assert_eq!(r("Anda tinggal di mana?", false), "Kamu tinggal di mana?");
    }
}
