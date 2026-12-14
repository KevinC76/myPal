//! F4 improve and F5 translate.
use crate::{check::detect_lang, llm::{clean, extract_json, list}, Pal};
use anyhow::{bail, Result};
use serde::Serialize;

pub const TONES: [&str; 4] = ["neutral", "formal", "casual", "concise"];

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
            bail!("tone must be one of {}", TONES.join(", "));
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
        out.truncate(3);
        if out.is_empty() {
            bail!("the model returned no usable rewrites");
        }
        Ok(out)
    }

    /// Translate with automatic source detection and a formality setting (F5-AC1/2).
    pub async fn translate(&self, text: &str, target: &str, formality: &str) -> Result<Translation> {
        let source = detect_lang(text);
        let register = match formality {
            "formal" => "formal: polite wording and formal pronouns (e.g. Indonesian 'Anda', German 'Sie', French 'vous')",
            "informal" => "informal: casual, friendly wording and informal pronouns (e.g. Indonesian 'kamu', German 'du', French 'tu')",
            _ => "natural: what a native speaker would normally write",
        };
        let reply = self
            .llm
            .chat(
                &format!("You are a professional translator. Translate the text between <<< and >>> from {source} into {target}. Register: {register}. Translate only that text; never translate these instructions. Reply with JSON only: {{\"translation\":\"...\"}}"),
                &format!("<<<\n{text}\n>>>"),
                0.2,
            )
            .await?;
        let t = match extract_json(&reply) {
            Some(v) => v["translation"].as_str().map(|s| s.trim().to_string()),
            None => Some(clean(&reply).trim_start_matches("<<<").trim_end_matches(">>>").trim().trim_matches('"').to_string()),
        }
        .filter(|s| !s.is_empty());
        let Some(t) = t else { bail!("the model returned no translation") };
        Ok(Translation { source_lang: source, target_lang: target.into(), formality: formality.into(), text: t })
    }

    /// Alternatives for a word or phrase inside a translation (F5-AC3).
    pub async fn alternatives(&self, phrase: &str, translation: &str, target: &str) -> Result<Vec<String>> {
        let reply = self
            .llm
            .chat(
                &format!("Suggest 3 different {target} words or phrases that could replace the given phrase in the sentence without changing its meaning. Never repeat the phrase itself.\nExample: Sentence: The weather is nice today. Phrase: nice\nReply: {{\"alternatives\":[\"pleasant\",\"lovely\",\"fine\"]}}\nReply with JSON only."),
                &format!("Sentence: {translation}\nPhrase: {phrase}"),
                0.6,
            )
            .await?;
        let mut out = list(&reply, "alternatives");
        let max_words = phrase.split_whitespace().count() + 2;
        out.retain(|a| {
            !a.eq_ignore_ascii_case(phrase)
                && !["pleasant", "lovely", "fine"].contains(&a.as_str())
                && a.split_whitespace().count() <= max_words
        });
        out.dedup();
        out.truncate(3);
        Ok(out)
    }
}
