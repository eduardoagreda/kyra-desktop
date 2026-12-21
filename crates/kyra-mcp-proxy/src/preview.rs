//! What an approval shows of a call's arguments.

use std::ops::Range;

use rmcp::model::JsonObject;
use serde_json::Value;

/// What a secret's value is replaced with.
pub const MASK: &str = "••••";

/// How many characters of the arguments an approval shows.
pub const PREVIEW_CHARS: usize = 600;

/// A secret shorter than this is too likely to occur by chance inside other
/// text, so it is masked only where it is a whole value or line.
const SHORTEST_SUBSTRING_SECRET: usize = 4;

/// Replaces secrets with [`MASK`]: the approval preview and a local
/// server's error output both mask through it.
pub(crate) struct Masker {
    /// Masked wherever they occur; where occurrences overlap, all of them
    /// become one mask, so one secret holding another is masked whole.
    long: Vec<String>,
    /// Masked only where they are the whole text.
    short: Vec<String>,
}

impl Masker {
    pub(crate) fn new(secrets: &[String]) -> Self {
        let (long, short) = secrets
            .iter()
            .filter(|s| !s.is_empty())
            .cloned()
            .partition(|s| s.chars().count() >= SHORTEST_SUBSTRING_SECRET);
        Self { long, short }
    }

    /// The longest secret masked inside other text, in bytes.
    pub(crate) fn longest(&self) -> usize {
        self.long.iter().map(String::len).max().unwrap_or(0)
    }

    /// Where secrets occur in `text`, overlapping occurrences merged, in order.
    pub(crate) fn hits(&self, text: &str) -> Vec<Range<usize>> {
        let mut hits: Vec<Range<usize>> = Vec::new();
        for secret in &self.long {
            let mut from = 0;
            while let Some(at) = text[from..].find(secret.as_str()) {
                let start = from + at;
                hits.push(start..start + secret.len());
                // The next search starts one character on, so overlapping
                // occurrences of the same secret are found too.
                from = start + text[start..].chars().next().map_or(1, char::len_utf8);
            }
        }
        hits.sort_by_key(|r| r.start);
        let mut merged: Vec<Range<usize>> = Vec::new();
        for hit in hits {
            match merged.last_mut() {
                Some(last) if hit.start <= last.end => last.end = last.end.max(hit.end),
                _ => merged.push(hit),
            }
        }
        merged
    }

    /// Whether `text` is all of a very short secret.
    fn is_short_secret(&self, text: &str) -> bool {
        self.short.iter().any(|s| s == text)
    }

    /// `text` with every secret masked.
    pub(crate) fn text(&self, text: &str) -> String {
        if self.is_short_secret(text) {
            return MASK.to_string();
        }
        masked(text, &self.hits(text))
    }

    fn object(&self, object: &JsonObject) -> JsonObject {
        object
            .iter()
            .map(|(k, v)| (self.text(k), self.value(v)))
            .collect()
    }

    fn value(&self, value: &Value) -> Value {
        match value {
            Value::String(s) => Value::String(self.text(s)),
            Value::Array(items) => Value::Array(items.iter().map(|v| self.value(v)).collect()),
            Value::Object(o) => Value::Object(self.object(o)),
            Value::Number(n) if self.is_short_secret(&n.to_string()) => {
                Value::String(MASK.to_string())
            }
            other => other.clone(),
        }
    }
}

/// `text` with each of `hits` (in order, not overlapping) replaced by [`MASK`].
pub(crate) fn masked(text: &str, hits: &[Range<usize>]) -> String {
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    for hit in hits {
        out.push_str(&text[at..hit.start]);
        out.push_str(MASK);
        at = hit.end;
    }
    out.push_str(&text[at..]);
    out
}

/// The arguments as pretty JSON, every secret replaced by `"••••"`, cut at
/// `max` characters with `…`.
///
/// A string equal to a secret becomes the mask; a secret inside a longer
/// string or a key is masked there too, and the finished text is masked once
/// more so a secret never shows in any form. A very short secret is masked
/// only where it is a whole value.
pub fn preview(arguments: &JsonObject, secrets: &[String], max: usize) -> String {
    let masker = Masker::new(secrets);
    let masked = Value::Object(masker.object(arguments));
    let text = masker.text(&serde_json::to_string_pretty(&masked).unwrap_or_default());
    match text.char_indices().nth(max) {
        Some((at, _)) => format!("{}…", &text[..at]),
        None => text,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn object(v: Value) -> JsonObject {
        v.as_object().unwrap().clone()
    }

    #[test]
    fn the_preview_is_pretty_json() {
        let args = object(json!({"k": "v"}));
        assert_eq!(preview(&args, &[], 600), "{\n  \"k\": \"v\"\n}");
    }

    #[test]
    fn a_string_equal_to_a_secret_is_masked_wherever_it_is() {
        let args = object(json!({"a": "s3cret", "b": [{"c": "s3cret"}], "d": "ok"}));
        let text = preview(&args, &["s3cret".to_string()], 600);
        assert!(!text.contains("s3cret"), "{text}");
        assert_eq!(text.matches("\"••••\"").count(), 2, "{text}");
        assert!(text.contains("\"ok\""));
    }

    #[test]
    fn a_secret_inside_a_string_a_key_or_a_number_is_masked() {
        let secrets = ["4242".to_string(), "a\"b".to_string()];
        let args = object(json!({"x": "Bearer 4242", "4242": 1, "n": 4242, "q": "a\"b"}));
        let text = preview(&args, &secrets, 600);
        assert!(!text.contains("4242"), "{text}");
        assert!(!text.contains("a\\\"b"), "{text}");
    }

    #[test]
    fn a_secret_holding_another_is_masked_whole() {
        let secrets = ["abc".to_string(), "abcdef".to_string()];
        let text = preview(&object(json!({"k": "abcdef"})), &secrets, 600);
        assert!(text.contains("\"k\": \"••••\""), "{text}");
    }

    #[test]
    fn a_very_short_secret_is_masked_only_where_it_is_the_whole_value() {
        let secrets = ["ab".to_string()];
        let args = object(json!({"x": "ab", "y": "abc", "label": 12, "n": 7}));
        let text = preview(&args, &secrets, 600);
        assert!(text.contains(r#""x": "••••""#), "{text}");
        assert!(text.contains(r#""y": "abc""#), "{text}");
        assert!(text.contains(r#""label": 12"#), "{text}");
        let text = preview(&object(json!({"n": 12})), &["12".to_string()], 600);
        assert!(text.contains(r#""n": "••••""#), "{text}");
    }

    #[test]
    fn an_empty_secret_masks_nothing() {
        let text = preview(&object(json!({"k": "v"})), &[String::new()], 600);
        assert!(text.contains("\"v\""), "{text}");
    }

    #[test]
    fn a_long_preview_is_cut_at_max_characters() {
        let args = object(json!({"k": "é".repeat(1000)}));
        let text = preview(&args, &[], 600);
        assert_eq!(text.chars().count(), 601);
        assert!(text.ends_with('…'));
        let short = preview(&object(json!({"k": "v"})), &[], 14);
        assert!(!short.ends_with('…'), "{short}");
    }
}
