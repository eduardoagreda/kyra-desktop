//! What an approval shows of a call's arguments.

use rmcp::model::JsonObject;
use serde_json::Value;

/// What a secret's value is replaced with.
pub const MASK: &str = "••••";

/// How many characters of the arguments an approval shows.
pub const PREVIEW_CHARS: usize = 600;

/// The arguments as pretty JSON, every secret replaced by `"••••"`, cut at
/// `max` characters with `…`.
///
/// A string equal to a secret becomes the mask; a secret inside a longer
/// string or a key is masked there too, and the finished text is masked once
/// more so a secret never shows in any form.
pub fn preview(arguments: &JsonObject, secrets: &[String], max: usize) -> String {
    let mut secrets: Vec<&str> = secrets
        .iter()
        .map(String::as_str)
        .filter(|s| !s.is_empty())
        .collect();
    // A longer secret first, so one holding another is masked whole.
    secrets.sort_by_key(|s| std::cmp::Reverse(s.len()));
    let masked = Value::Object(mask_object(arguments, &secrets));
    let mut text = serde_json::to_string_pretty(&masked).unwrap_or_default();
    for secret in &secrets {
        text = text.replace(secret, MASK);
    }
    match text.char_indices().nth(max) {
        Some((at, _)) => format!("{}…", &text[..at]),
        None => text,
    }
}

fn mask_text(text: &str, secrets: &[&str]) -> String {
    secrets
        .iter()
        .fold(text.to_string(), |t, secret| t.replace(secret, MASK))
}

fn mask_object(object: &JsonObject, secrets: &[&str]) -> JsonObject {
    object
        .iter()
        .map(|(k, v)| (mask_text(k, secrets), mask_value(v, secrets)))
        .collect()
}

fn mask_value(value: &Value, secrets: &[&str]) -> Value {
    match value {
        Value::String(s) => Value::String(mask_text(s, secrets)),
        Value::Array(items) => Value::Array(items.iter().map(|v| mask_value(v, secrets)).collect()),
        Value::Object(o) => Value::Object(mask_object(o, secrets)),
        other => other.clone(),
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
