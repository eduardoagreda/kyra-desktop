//! Masking secrets: in what an approval shows of a call's arguments, and in
//! what a tool answers.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::ops::Range;

use aho_corasick::AhoCorasick;

use rmcp::model::{CallToolResult, ErrorData, JsonObject, Tool};
use serde_json::Value;

/// What a secret's value is replaced with.
pub const MASK: &str = "••••";

/// How many characters of the arguments an approval's short text shows.
pub const PREVIEW_CHARS: usize = 600;

/// The most bytes the arguments of a call may take, masked and written as the
/// indented JSON an approval shows, for the person to be asked about it. A
/// call over it is refused: nobody can allow what cannot be shown whole.
pub const APPROVAL_BYTES: usize = 64 * 1024;

/// The fewest characters of a secret that is masked in a tool's result, and
/// of a single value of an address's query that is masked anywhere: a shorter
/// one would mask ordinary text.
pub(crate) const MIN_CHARS: usize = 8;

/// The fewest characters of one line of a multi-line secret that is masked on
/// its own: a key's lines are long, a shorter line is ordinary text.
const MIN_LINE_CHARS: usize = 16;

/// What of `secret` a server may say back alone: all of it, without the blanks
/// around it, and each long line of one that has several, since a server may
/// quote a line or end the lines otherwise. The `-----BEGIN` and `-----END`
/// lines of a key say nothing of it.
fn said_alone(secret: &str) -> Vec<&str> {
    let trimmed = secret.trim();
    let mut said = vec![secret, trimmed];
    if trimmed.contains('\n') {
        said.extend(
            trimmed
                .lines()
                .map(str::trim)
                .filter(|l| l.chars().count() >= MIN_LINE_CHARS && !l.starts_with("-----")),
        );
    }
    said
}

/// `text` as a JSON string writes it, without its quotes, in the ways common
/// serializers do: `/` as it is or as `\/`, characters beyond ASCII as they
/// are or as `\u` escapes in either case, and `<`, `>` and `&` as they are or
/// escaped, as Go does.
fn as_json(text: &str) -> Vec<String> {
    let written = serde_json::to_string(text).unwrap_or_default();
    let plain = written
        .get(1..written.len().saturating_sub(1))
        .unwrap_or("");
    let mut forms = vec![plain.to_string()];
    let ways: [fn(&str) -> String; 2] = [
        |form| form.replace('/', "\\/"),
        |form| {
            form.replace('<', "\\u003c")
                .replace('>', "\\u003e")
                .replace('&', "\\u0026")
        },
    ];
    for way in ways {
        let more: Vec<_> = forms.iter().map(|f| way(f)).collect();
        forms.extend(more);
    }
    let escaped: Vec<_> = forms
        .iter()
        .flat_map(|form| {
            [
                beyond_ascii(form, |unit| format!("\\u{unit:04x}")),
                beyond_ascii(form, |unit| format!("\\u{unit:04X}")),
            ]
        })
        .collect();
    forms.extend(escaped);
    forms
}

/// `text` with each character beyond ASCII written by `escape`, one UTF-16
/// unit at a time.
fn beyond_ascii(text: &str, escape: impl Fn(u16) -> String) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if c.is_ascii() {
            out.push(c);
        } else {
            out.extend(c.encode_utf16(&mut [0; 2]).iter().map(|&unit| escape(unit)));
        }
    }
    out
}

/// Where the base64 of a `data:` address starts, if all after its `;base64,`
/// really is base64: what comes before is text like any other.
fn base64_start(text: &str) -> Option<usize> {
    let (head, data) = text.strip_prefix("data:")?.split_once(',')?;
    if !head.ends_with(";base64") || head.contains(char::is_whitespace) {
        return None;
    }
    let body = data.trim_end_matches('=');
    let base64 = data.len() % 4 == 0
        && data.len() - body.len() <= 2
        && body
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'+' || b == b'/');
    base64.then(|| text.len() - data.len())
}

/// Replaces secrets with [`MASK`]: the approval preview, a tool's result and
/// a server's errors all mask through it. Every secret it is given is masked
/// wherever it occurs, however short: a short one may mask more than it
/// needs to, never less. Which short ones it is given is the caller's choice.
pub(crate) struct Masker {
    /// Where occurrences overlap, all of them become one mask, so one
    /// secret holding another is masked whole.
    secrets: Vec<String>,
    /// Finds all of them in one pass, however many there are. None without
    /// secrets.
    finder: Option<AhoCorasick>,
    /// How many texts have been searched.
    #[cfg(test)]
    searches: std::sync::atomic::AtomicUsize,
}

impl Masker {
    pub(crate) fn new(secrets: &[String]) -> Self {
        Self::of(secrets, 1)
    }

    /// For a tool's result: the secrets of [`MIN_CHARS`] or more.
    pub(crate) fn for_results(secrets: &[String]) -> Self {
        Self::of(secrets, MIN_CHARS)
    }

    /// Masks every form of each secret, of those of `min` characters or more.
    /// The minimum is measured on what is said, before any escaping.
    fn of(secrets: &[String], min: usize) -> Self {
        let mut forms: Vec<String> = secrets
            .iter()
            .flat_map(|secret| said_alone(secret))
            .filter(|said| !said.is_empty() && said.chars().count() >= min)
            .flat_map(|said| {
                let mut forms = as_json(said);
                forms.push(said.to_string());
                forms
            })
            .collect();
        // Most secrets are written one way only, and searched for once.
        forms.sort_unstable();
        forms.dedup();
        // Building fails only past billions of states: no stored secret gets
        // near, and nothing may go out unsearched.
        let finder = (!forms.is_empty())
            .then(|| AhoCorasick::new(&forms).expect("the secrets are too long to search for"));
        Self {
            secrets: forms,
            finder,
            #[cfg(test)]
            searches: Default::default(),
        }
    }

    /// `error` with every secret masked, in its message and in its data.
    pub(crate) fn error(&self, mut error: ErrorData) -> ErrorData {
        error.message = self.text(&error.message).into();
        if let Some(data) = &mut error.data {
            self.mask_value(data, &mut String::new());
        }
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
        if !self.protocol(&mut json, &mut String::new()) {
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
        let digits = &mut String::new();
        for (key, value) in json.as_object_mut().into_iter().flatten() {
            match value {
                Value::Object(annotations) if key == "annotations" => {
                    for value in annotations.values_mut() {
                        self.mask_value(value, digits);
                    }
                }
                _ => {
                    self.mask_value(value, digits);
                }
            }
        }
        serde_json::from_value(json)
    }

    /// Masks the strings of a result's own structure, leaving its keys, its
    /// fixed words and its base64. Returns whether anything changed.
    fn protocol(&self, value: &mut Value, digits: &mut String) -> bool {
        match value {
            Value::String(s) => {
                let mut hits = self.hits(s);
                if !hits.is_empty() {
                    if let Some(data) = base64_start(s) {
                        hits.retain(|hit| hit.start < data);
                    }
                }
                if !hits.is_empty() {
                    *s = masked(s, &hits);
                }
                !hits.is_empty()
            }
            Value::Array(items) => items
                .iter_mut()
                .fold(false, |changed, item| self.protocol(item, digits) | changed),
            Value::Object(object) => object.iter_mut().fold(false, |changed, (key, value)| {
                changed
                    | match key.as_str() {
                        // Words of the protocol, and base64: a mask inside
                        // would break them.
                        "type" | "resultType" | "audience" | "data" | "blob" => false,
                        // The server's own: keys and every value.
                        "structuredContent" | "_meta" => self.mask_value(value, digits),
                        _ => self.protocol(value, digits),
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
        let Some(finder) = &self.finder else {
            return Vec::new();
        };
        #[cfg(test)]
        self.searches
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        // Every occurrence of every secret, overlapping ones included. None
        // found, nothing is allocated.
        let mut hits: Vec<Range<usize>> = finder
            .find_overlapping_iter(text)
            .map(|found| found.range())
            .collect();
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

    /// Masks every key and value of `value` where it is, and returns whether
    /// anything changed. `digits` is room to write numbers in.
    fn mask_value(&self, value: &mut Value, digits: &mut String) -> bool {
        match value {
            Value::String(s) => {
                let hits = self.hits(s);
                if !hits.is_empty() {
                    *s = masked(s, &hits);
                }
                !hits.is_empty()
            }
            Value::Array(items) => items.iter_mut().fold(false, |changed, item| {
                self.mask_value(item, digits) | changed
            }),
            // An object is made anew only when a key of it changes.
            Value::Object(object) if object.keys().any(|k| !self.hits(k).is_empty()) => {
                let mut anew = serde_json::Map::new();
                let mut last = HashMap::new();
                for (key, mut value) in std::mem::take(object) {
                    self.mask_value(&mut value, digits);
                    anew.insert(free_key(&anew, &mut last, self.text(&key)), value);
                }
                *object = anew;
                true
            }
            Value::Object(object) => object.values_mut().fold(false, |changed, value| {
                self.mask_value(value, digits) | changed
            }),
            // A number holding a secret becomes text, so it can be masked.
            Value::Number(n) => {
                digits.clear();
                // Writing to a String does not fail.
                let _ = write!(digits, "{n}");
                let hits = self.hits(digits);
                if !hits.is_empty() {
                    *value = Value::String(masked(digits, &hits));
                }
                !hits.is_empty()
            }
            _ => false,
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
    let (_, text) = masked_whole(&Masker::new(secrets), arguments);
    cut(&text, max).0
}

/// What an approval shows of a call's arguments, every secret masked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shown {
    /// The start of the arguments as indented JSON, cut with `…`.
    pub preview: String,
    /// All the arguments.
    pub arguments: JsonObject,
    /// How many characters of that text `preview` leaves out.
    pub left_out: usize,
}

/// The arguments for an approval: all of them as fields, and the first
/// `max_chars` characters of their text. Fails with the bytes that text takes
/// when they are more than `max_bytes`.
///
/// Everything is masked before anything is cut or measured, so no secret is
/// cut in two and what is counted is what a host would show.
pub fn shown(
    arguments: &JsonObject,
    secrets: &[String],
    max_chars: usize,
    max_bytes: usize,
) -> Result<Shown, usize> {
    let masker = Masker::new(secrets);
    let (fields, text) = masked_whole(&masker, arguments);
    if text.len() > max_bytes {
        return Err(text.len());
    }
    Ok(finished(&masker, fields, &text, max_chars))
}

/// [`shown`] with no limit in bytes.
pub(crate) fn shown_whole(arguments: &JsonObject, secrets: &[String], max_chars: usize) -> Shown {
    let masker = Masker::new(secrets);
    let (fields, text) = masked_whole(&masker, arguments);
    finished(&masker, fields, &text, max_chars)
}

/// The arguments with every secret masked, and their text as indented JSON.
fn masked_whole(masker: &Masker, arguments: &JsonObject) -> (Value, String) {
    let mut fields = Value::Object(arguments.clone());
    masker.mask_value(&mut fields, &mut String::new());
    let text = masker.text(&serde_json::to_string_pretty(&fields).unwrap_or_default());
    (fields, text)
}

/// What is shown of masked `fields` whose text is `text`.
fn finished(masker: &Masker, mut fields: Value, text: &str, max_chars: usize) -> Shown {
    // The fields hide what the text hides.
    mask_as_written(masker, &mut fields);
    let (preview, left_out) = cut(text, max_chars);
    let arguments = match fields {
        Value::Object(fields) => fields,
        // Masking leaves an object an object.
        _ => JsonObject::new(),
    };
    Shown {
        preview,
        arguments,
        left_out,
    }
}

/// Masks in `value` what is a secret only once written as JSON: a string
/// with a character JSON escapes, or a word such as `true`.
fn mask_as_written(masker: &Masker, value: &mut Value) {
    match value {
        Value::Array(items) => items
            .iter_mut()
            .for_each(|item| mask_as_written(masker, item)),
        Value::Object(object) => {
            let mut anew = serde_json::Map::new();
            let mut last = HashMap::new();
            for (key, mut value) in std::mem::take(object) {
                mask_as_written(masker, &mut value);
                let key = match as_written(masker, &Value::String(key.clone())) {
                    Some(Value::String(masked)) => masked,
                    _ => key,
                };
                anew.insert(free_key(&anew, &mut last, key), value);
            }
            *object = anew;
        }
        leaf => {
            if let Some(hidden) = as_written(masker, leaf) {
                *leaf = hidden;
            }
        }
    }
}

/// `leaf` as a string masked the way its JSON text is, when that text holds
/// a secret. What is left that is not a JSON string becomes the mask alone.
fn as_written(masker: &Masker, leaf: &Value) -> Option<Value> {
    let text = serde_json::to_string(leaf).ok()?;
    let hits = masker.hits(&text);
    if hits.is_empty() {
        return None;
    }
    let hidden = match serde_json::from_str(&masked(&text, &hits)) {
        Ok(Value::String(hidden)) => hidden,
        _ => MASK.to_string(),
    };
    Some(Value::String(hidden))
}

/// The first `max` characters of `text` with `…` when there are more, and how
/// many characters are left out. A cut that would fall inside a mask is made
/// before it, so a mask shows whole or not at all.
fn cut(text: &str, max: usize) -> (String, usize) {
    let Some((mut at, _)) = text.char_indices().nth(max) else {
        return (text.to_string(), 0);
    };
    let dot = MASK.chars().next().unwrap_or('•');
    if text[at..].starts_with(dot) {
        at = text[..at].trim_end_matches(dot).len();
    }
    let left_out = text[at..].chars().count();
    (format!("{}…", &text[..at]), left_out)
}

/// `key`, or `key (2)`, `key (3)` and so on: the first that `taken` does not
/// hold, so two keys that mask to the same text both stay.
///
/// `last` remembers the last number given to each key, so many keys that
/// mask alike are not each counted from 2.
fn free_key(
    taken: &serde_json::Map<String, Value>,
    last: &mut HashMap<String, usize>,
    key: String,
) -> String {
    if !taken.contains_key(&key) {
        return key;
    }
    let n = last.entry(key.clone()).or_insert(1);
    loop {
        *n += 1;
        let numbered = format!("{key} ({n})");
        if !taken.contains_key(&numbered) {
            return numbered;
        }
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

    #[test]
    fn each_text_is_searched_once_however_many_forms_a_secret_has() {
        let pem: String = (0..20)
            .map(|i| format!("{i:02}abcdefghij/klmnopqrstuvwxyz<é>\n"))
            .collect();
        let masker = Masker::for_results(&[pem]);
        assert!(masker.secrets.len() > 100);
        let mut result = CallToolResult::success(vec![]);
        let rows: Vec<Value> = (0..50).map(|i| json!({"id": i, "v": "a row"})).collect();
        result.structured_content = Some(json!({ "rows": rows }));
        masker.result(result).unwrap();
        // The key "rows", then in each row two keys, a number and a string;
        // and nothing else of an empty result is text.
        let searches = masker.searches.load(std::sync::atomic::Ordering::Relaxed);
        assert_eq!(searches, 1 + 50 * 4);
    }

    /// The plain way: every form searched for on its own, from every place.
    fn plain_text(forms: &[String], text: &str) -> String {
        let mut hidden = vec![false; text.len()];
        for (at, _) in text.char_indices() {
            for form in forms {
                if text[at..].starts_with(form.as_str()) {
                    hidden[at..at + form.len()].fill(true);
                }
            }
        }
        let mut out = String::new();
        // Occurrences that overlap or touch are one mask.
        let mut inside = false;
        for (at, c) in text.char_indices() {
            if !hidden[at] {
                out.push(c);
            } else if !inside {
                out.push_str(MASK);
            }
            inside = hidden[at];
        }
        out
    }

    fn plain_value(forms: &[String], value: &Value) -> Value {
        match value {
            Value::String(s) => Value::String(plain_text(forms, s)),
            Value::Array(a) => a.iter().map(|v| plain_value(forms, v)).collect(),
            Value::Object(o) => {
                // Keys that mask alike are numbered from the second, in order.
                let mut masked = serde_json::Map::new();
                for (k, v) in o {
                    let key = plain_text(forms, k);
                    let mut numbered = key.clone();
                    let mut n = 1;
                    while masked.contains_key(&numbered) {
                        n += 1;
                        numbered = format!("{key} ({n})");
                    }
                    masked.insert(numbered, plain_value(forms, v));
                }
                Value::Object(masked)
            }
            Value::Number(n) if plain_text(forms, &n.to_string()) != n.to_string() => {
                Value::String(plain_text(forms, &n.to_string()))
            }
            other => other.clone(),
        }
    }

    #[test]
    fn masking_is_the_same_as_searching_for_each_form_on_its_own() {
        // A fixed sequence, so a failure repeats.
        let mut seed = 0x2545_f491_4f6c_dd1d_u64;
        let mut below = move |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % n as u64) as usize
        };
        let letters = [
            "a", "a", "b", "1", "/", "\"", "\\", "\n", " ", "é", "<", "•",
        ];
        for _ in 0..3000 {
            let mut word = |most: usize| -> String {
                let length = below(most);
                (0..length).map(|_| letters[below(letters.len())]).collect()
            };
            // Short ones, so they overlap and hold one another.
            let secrets = [word(4), word(6), word(30)];
            let masker = Masker::new(&secrets);
            let forms = &masker.secrets;
            let said = format!("{}{}{}{}", word(8), secrets[1], secrets[0], word(8));
            assert_eq!(masker.text(&said), plain_text(forms, &said), "{secrets:?}");
            let mut value =
                json!({ said.clone(): [said, word(9), 1111, 2.5], "a": word(5), "b": {"1": 1} });
            let expected = plain_value(forms, &value);
            let before = value.clone();
            let changed = masker.mask_value(&mut value, &mut String::new());
            assert_eq!(value, expected, "{secrets:?}");
            // A secret that is a mask changes nothing and says it did.
            assert!(changed || value == before, "{secrets:?}");
        }
    }

    /// The whole text of `args` as an approval writes it, nothing masked.
    fn whole(args: &JsonObject) -> String {
        serde_json::to_string_pretty(args).unwrap()
    }

    #[test]
    fn a_long_argument_is_carried_whole_up_to_the_limit() {
        let long = "é".repeat(5000);
        let args = object(json!({"body": long, "to": "someone"}));
        let shown = shown(&args, &[], PREVIEW_CHARS, APPROVAL_BYTES).unwrap();
        assert_eq!(shown.arguments, args);
        assert_eq!(shown.preview.chars().count(), PREVIEW_CHARS + 1);
        assert!(shown.preview.ends_with('…'));
    }

    #[test]
    fn what_is_left_out_is_counted_exactly() {
        let args = object(json!({"body": "é".repeat(5000)}));
        let shown_long = shown(&args, &[], PREVIEW_CHARS, APPROVAL_BYTES).unwrap();
        assert_eq!(
            shown_long.left_out,
            whole(&args).chars().count() - PREVIEW_CHARS
        );
        let short = object(json!({"k": "v"}));
        let shown_short = shown(&short, &[], PREVIEW_CHARS, APPROVAL_BYTES).unwrap();
        assert_eq!(shown_short.left_out, 0);
        assert_eq!(shown_short.preview, whole(&short));
    }

    #[test]
    fn a_secret_past_the_old_cut_is_still_masked() {
        let secrets = ["s3cr3t-value".to_string()];
        let body = format!("{}s3cr3t-value tail", "x".repeat(5000));
        let args = object(json!({"body": body}));
        let shown = shown(&args, &secrets, PREVIEW_CHARS, APPROVAL_BYTES).unwrap();
        let body = shown.arguments["body"].as_str().unwrap();
        assert!(!body.contains("s3cr3t-value"), "{body}");
        assert!(body.ends_with("x•••• tail"), "{body}");
        assert!(!shown.preview.contains("s3cr3t"));
    }

    #[test]
    fn a_secret_across_the_limit_is_never_half_shown() {
        let secrets = ["s3cr3t-value".to_string()];
        // `{\n  "k": "` is 10 characters: the mask takes 598 to 601.
        let args = object(json!({"k": format!("{}s3cr3t-value tail", "x".repeat(588))}));
        let shown = shown(&args, &secrets, 600, APPROVAL_BYTES).unwrap();
        assert!(!shown.preview.contains('•'), "{}", shown.preview);
        assert!(shown.preview.ends_with("x…"), "{}", shown.preview);
        // What the mask took is counted as left out, whole.
        let text = whole(&shown.arguments);
        assert_eq!(shown.left_out, text.chars().count() - 598);
    }

    #[test]
    fn two_keys_that_mask_alike_are_both_kept() {
        let secrets = ["aaa".to_string(), "bbb".to_string()];
        let args = object(json!({"aaa": 1, "bbb": 2, "c": {"aaa": 3, "bbb": 4, "••••": 5}}));
        let shown = shown(&args, &secrets, PREVIEW_CHARS, APPROVAL_BYTES).unwrap();
        assert_eq!(
            Value::Object(shown.arguments),
            json!({
                "••••": 1,
                "•••• (2)": 2,
                "c": {"••••": 3, "•••• (2)": 4, "•••• (3)": 5},
            })
        );
    }

    #[test]
    fn arguments_over_the_ceiling_are_not_shown_and_say_their_size() {
        let args = object(json!({"k": "x".repeat(100)}));
        let bytes = whole(&args).len();
        assert_eq!(
            shown(&args, &[], PREVIEW_CHARS, bytes - 1).unwrap_err(),
            bytes
        );
        assert!(shown(&args, &[], PREVIEW_CHARS, bytes).is_ok());
    }

    #[test]
    fn the_ceiling_is_measured_after_masking() {
        let secret = "s".repeat(200);
        let args = object(json!({"k": secret}));
        // Whole it is 213 bytes; masked, `{\n  "k": "••••"\n}` is 25.
        assert_eq!(shown(&args, &[secret], PREVIEW_CHARS, 24).unwrap_err(), 25);
    }
    #[test]
    fn the_fields_hide_what_the_text_hides() {
        // A secret that shows only once the arguments are written as JSON:
        // an escaped newline, and the word a boolean is written with.
        let secrets = [r"-----KEY\nabcdefgh\n-----".to_string(), "true".to_string()];
        let args = json!({"k": "-----KEY\nabcdefgh\n-----", "on": true, "n": 7});
        let Value::Object(args) = args else {
            unreachable!()
        };
        let shown = shown(&args, &secrets, PREVIEW_CHARS, APPROVAL_BYTES).unwrap();
        assert!(!shown.preview.contains("abcdefgh"), "{}", shown.preview);
        assert_eq!(
            Value::Object(shown.arguments),
            json!({"k": MASK, "on": MASK, "n": 7})
        );
    }
    #[test]
    fn many_keys_that_mask_alike_are_numbered_in_order() {
        let secrets: Vec<String> = (0..50).map(|n| format!("secret-number-{n:02}")).collect();
        let args: JsonObject = secrets.iter().map(|s| (s.clone(), json!(1))).collect();
        let shown = shown(&args, &secrets, PREVIEW_CHARS, APPROVAL_BYTES).unwrap();
        let mut expected = vec![MASK.to_string()];
        expected.extend((2..=50).map(|n| format!("{MASK} ({n})")));
        let mut keys: Vec<String> = shown.arguments.keys().cloned().collect();
        keys.sort();
        expected.sort();
        assert_eq!(keys, expected);
    }

    #[test]
    fn dots_the_agent_wrote_at_the_limit_only_move_the_cut_back() {
        // Not a mask, but nothing tells them apart: the cut goes before them.
        let args = object(json!({"a": format!("{}{}", "x".repeat(580), "•".repeat(40))}));
        let text = whole(&args);
        let shown = shown(&args, &[], PREVIEW_CHARS, APPROVAL_BYTES).unwrap();
        assert!(shown.preview.ends_with("x…"), "{}", shown.preview);
        let kept = shown.preview.chars().count() - 1;
        assert!(kept < PREVIEW_CHARS);
        assert_eq!(shown.left_out, text.chars().count() - kept);
    }

    #[test]
    fn masks_near_the_limit_show_whole_or_not_at_all() {
        let secrets = ["first-secret".to_string(), "second-secret".to_string()];
        for pad in 570..600 {
            // Two masks a space apart, then two that touch and are one mask.
            let value = format!(
                "{}first-secret second-secret first-secretsecond-secret tail",
                "x".repeat(pad)
            );
            let args = object(json!({ "a": value }));
            let shown = shown(&args, &secrets, PREVIEW_CHARS, APPROVAL_BYTES).unwrap();
            let dots = shown.preview.chars().filter(|c| *c == '•').count();
            assert_eq!(dots % MASK.chars().count(), 0, "{pad}: {}", shown.preview);
            assert!(!shown.preview.contains("secret"), "{pad}");
        }
    }
}
