//! Masking secrets: in what an approval shows of a call's arguments, and in
//! what a tool answers.

use std::ops::Range;

use rmcp::model::{CallToolResult, ErrorData, JsonObject, Tool};
use serde_json::Value;

/// What a secret's value is replaced with.
pub const MASK: &str = "••••";

/// How many characters of the arguments an approval shows.
pub const PREVIEW_CHARS: usize = 600;

/// The fewest characters of a secret that is masked in a tool's result, and
/// of a single value of an address's query that is masked anywhere: a shorter
/// one would mask ordinary text.
pub(crate) const MIN_CHARS: usize = 8;

/// Replaces secrets with [`MASK`]: the approval preview, a tool's result and
/// a server's errors all mask through it. Every secret it is given is masked
/// wherever it occurs, however short: a short one may mask more than it
/// needs to, never less. Which short ones it is given is the caller's choice.
pub(crate) struct Masker {
    /// Where occurrences overlap, all of them become one mask, so one
    /// secret holding another is masked whole.
    secrets: Vec<String>,
}

impl Masker {
    pub(crate) fn new(secrets: &[String]) -> Self {
        let secrets = secrets.iter().filter(|s| !s.is_empty()).cloned().collect();
        Self { secrets }
    }

    /// For a tool's result: the secrets of [`MIN_CHARS`] or more.
    pub(crate) fn for_results(secrets: &[String]) -> Self {
        let mut masker = Self::new(secrets);
        masker.secrets.retain(|s| s.chars().count() >= MIN_CHARS);
        masker
    }

    /// `error` with every secret masked, in its message and in its data.
    pub(crate) fn error(&self, mut error: ErrorData) -> ErrorData {
        error.message = self.text(&error.message).into();
        error.data = error.data.map(|data| self.value(&data));
        error
    }

    /// `result` with every secret masked; the very same one when it holds
    /// none. Fails when what is left is not a result any more.
    pub(crate) fn result(
        &self,
        result: CallToolResult,
    ) -> Result<CallToolResult, serde_json::Error> {
        if self.secrets.is_empty() {
            return Ok(result);
        }
        // Walked as JSON, so no field a result has or gains is passed over.
        let mut json = serde_json::to_value(&result)?;
        if !self.protocol(&mut json) {
            return Ok(result);
        }
        serde_json::from_value(json)
    }

    /// `tool` with every secret masked in all it is described by, its name
    /// included: a name with [`MASK`] in it is one no client may be given.
    /// Fails when what is left is not a tool any more.
    pub(crate) fn tool(&self, tool: &Tool) -> Result<Tool, serde_json::Error> {
        let mut json = serde_json::to_value(tool)?;
        // The keys of the tool and of its annotations are the protocol's;
        // those of schemas and `_meta` are the server's and are masked too.
        for (key, value) in json.as_object_mut().into_iter().flatten() {
            match value {
                Value::Object(annotations) if key == "annotations" => {
                    for value in annotations.values_mut() {
                        *value = self.value(value);
                    }
                }
                _ => *value = self.value(value),
            }
        }
        serde_json::from_value(json)
    }

    /// Masks the strings of a result's own structure, leaving its keys, its
    /// fixed words and its base64. Returns whether anything changed.
    fn protocol(&self, value: &mut Value) -> bool {
        match value {
            Value::String(s) if !(s.starts_with("data:") && s.contains(";base64,")) => {
                let hits = self.hits(s);
                if !hits.is_empty() {
                    *s = masked(s, &hits);
                }
                !hits.is_empty()
            }
            Value::Array(items) => items
                .iter_mut()
                .fold(false, |changed, item| self.protocol(item) | changed),
            Value::Object(object) => object.iter_mut().fold(false, |changed, (key, value)| {
                changed
                    | match key.as_str() {
                        // Words of the protocol, and base64: a mask inside
                        // would break them.
                        "type" | "resultType" | "audience" | "data" | "blob" => false,
                        // The server's own: keys and every value.
                        "structuredContent" | "_meta" => {
                            let masked = self.value(value);
                            let differs = masked != *value;
                            *value = masked;
                            differs
                        }
                        _ => self.protocol(value),
                    }
            }),
            _ => false,
        }
    }

    /// The longest secret, in bytes.
    pub(crate) fn longest(&self) -> usize {
        self.secrets.iter().map(String::len).max().unwrap_or(0)
    }

    /// Where secrets occur in `text`, overlapping occurrences merged, in order.
    pub(crate) fn hits(&self, text: &str) -> Vec<Range<usize>> {
        let mut hits: Vec<Range<usize>> = Vec::new();
        for secret in &self.secrets {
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

    /// `text` with every secret masked.
    pub(crate) fn text(&self, text: &str) -> String {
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
            // A number holding a secret becomes text, so it can be masked.
            Value::Number(n) if !self.hits(&n.to_string()).is_empty() => {
                Value::String(self.text(&n.to_string()))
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
/// more so a secret never shows in any form, however short it is.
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
    fn a_very_short_secret_is_masked_wherever_it_occurs() {
        let secrets = ["ab".to_string()];
        let args = object(json!({"x": "ab", "y": "abc", "ab": 1}));
        let text = preview(&args, &secrets, 600);
        assert!(!text.contains("ab"), "{text}");
        assert!(text.contains(r#""x": "••••""#), "{text}");
        assert!(text.contains(r#""y": "••••c""#), "{text}");
        let text = preview(
            &object(json!({"n": 12, "m": 3120})),
            &["12".to_string()],
            600,
        );
        assert!(text.contains(r#""n": "••••""#), "{text}");
        assert!(text.contains(r#""m": "3••••0""#), "{text}");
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
