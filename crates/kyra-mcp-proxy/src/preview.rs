//! Masking secrets: in what an approval shows of a call's arguments, and in
//! what a tool answers.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::ops::Range;

use aho_corasick::AhoCorasick;

use rmcp::model::{CallToolResult, ErrorData, JsonObject, Tool};
use serde_json::Value;

use crate::host::{Field, FieldKind};

/// What a secret's value is replaced with.
pub const MASK: &str = "••••";

/// How many characters an argument's content may have before its
/// [`Field`] arrives folded.
pub const FOLD_CHARS: usize = 600;

/// What each field counts against [`APPROVAL_BYTES`] beside its own
/// [`Field::bytes`]: its kind, sizes and marks travel with it too, so many
/// tiny arguments take far more than their names and values.
pub const FIELD_BYTES: usize = 96;

/// The most bytes the fields of a call may take for the person to be asked
/// about it: all their [`Field::bytes`] added, and [`FIELD_BYTES`] more for
/// each. A call over it is refused: nobody can allow what cannot be shown
/// whole.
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

/// Replaces secrets with [`MASK`]: an approval's fields, a tool's result and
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

/// The arguments of a call as the fields an approval carries, one for each,
/// in the order the map iterates, every secret masked.
///
/// Everything is masked before anything is measured, so what is counted is
/// what a host would show.
pub(crate) fn fields(arguments: &JsonObject, secrets: &[String]) -> Vec<Field> {
    let masker = Masker::new(secrets);
    let mut digits = String::new();
    // The names given out so far, so two that mask alike both stay.
    let mut names = serde_json::Map::new();
    let mut last = HashMap::new();
    let mut fields = Vec::with_capacity(arguments.len());
    for (key, value) in arguments {
        // Masked as an object of one entry, so its name is masked the way
        // every key inside a value is.
        let mut one = Value::Object(JsonObject::from_iter([(key.clone(), value.clone())]));
        masker.mask_value(&mut one, &mut digits);
        mask_as_written(&masker, &mut one);
        // Masking leaves an object an object. Were that ever to change, the
        // call fails here: an argument must never go missing from what the
        // person is shown.
        let Value::Object(one) = one else {
            unreachable!("masking an object left something else")
        };
        for (name, hidden) in one {
            let name = free_key(&names, &mut last, name);
            names.insert(name.clone(), Value::Null);
            let masked = name != *key || hidden != *value;
            fields.push(Field::of(name, hidden, masked));
        }
    }
    fields
}

impl Field {
    /// What a host is told about one masked argument.
    fn of(name: String, value: Value, masked: bool) -> Self {
        let written = |v: &Value| serde_json::to_string(v).unwrap_or_default();
        let text = written(&value);
        // The characters of the content: what folding is decided by.
        let characters = match &value {
            Value::String(s) => s.chars().count(),
            _ => text.chars().count(),
        };
        let (kind, size) = match &value {
            Value::String(_) => (FieldKind::Text, characters),
            Value::Number(_) => (FieldKind::Number, characters),
            Value::Bool(_) => (FieldKind::Flag, characters),
            Value::Null => (FieldKind::Nothing, characters),
            Value::Array(items) => (FieldKind::List, items.len()),
            Value::Object(entries) => (FieldKind::Group, entries.len()),
        };
        let bytes = written(&Value::String(name.clone())).len() + text.len();
        Self {
            name,
            value,
            kind,
            size,
            bytes,
            masked,
            folded: characters > FOLD_CHARS,
        }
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

    fn built(args: Value, secrets: &[&str]) -> Vec<Field> {
        let secrets: Vec<String> = secrets.iter().map(|s| s.to_string()).collect();
        fields(&object(args), &secrets)
    }

    /// The masked arguments, as the object the fields make.
    fn values(args: Value, secrets: &[&str]) -> Value {
        let fields = built(args, secrets);
        Value::Object(fields.into_iter().map(|f| (f.name, f.value)).collect())
    }

    #[test]
    fn a_field_per_argument_with_its_name_and_whole_value() {
        let long = "é".repeat(5000);
        let args = json!({"to": "a", "body": long, "more": {"list": [1, "two", null]}});
        let got: Vec<(String, Value)> = built(args.clone(), &[])
            .into_iter()
            .map(|f| (f.name, f.value))
            .collect();
        let sent: Vec<(String, Value)> = object(args).into_iter().collect();
        assert_eq!(got, sent);
        assert!(built(json!({}), &[]).is_empty());
    }

    #[test]
    fn each_field_says_its_kind_and_size() {
        let cases = [
            (json!("ééé"), FieldKind::Text, 3),
            (json!(-12.5), FieldKind::Number, 5),
            (json!(true), FieldKind::Flag, 4),
            (json!(null), FieldKind::Nothing, 4),
            (json!([1, [2, 3], "four"]), FieldKind::List, 3),
            (json!({"a": {"b": 1, "c": 2}, "d": 3}), FieldKind::Group, 2),
        ];
        for (value, kind, size) in cases {
            let field = &built(json!({ "k": value.clone() }), &[])[0];
            assert_eq!((field.kind, field.size), (kind, size), "{value}");
        }
    }

    #[test]
    fn the_kind_and_size_are_of_the_masked_value() {
        let fields = built(json!({"n": 4242, "t": true}), &["4242", "true"]);
        for field in fields {
            assert_eq!(field.value, json!(MASK));
            assert_eq!(
                (field.kind, field.size),
                (FieldKind::Text, 4),
                "{}",
                field.name
            );
            assert!(field.masked);
        }
    }

    #[test]
    fn bytes_are_the_name_and_the_value_written_as_compact_json() {
        // `"é\n"` is 6 bytes and `"a\"b"` is 6; `"l"` is 3 and `[1,2]` is 5.
        let fields = built(json!({"é\n": "a\"b", "l": [1, 2]}), &[]);
        let got: Vec<(&str, usize)> = fields.iter().map(|f| (f.name.as_str(), f.bytes)).collect();
        assert_eq!(got, [("l", 8), ("é\n", 12)]);
        // Measured after masking: `"k"` and `"••••"`, whose dots take 3 bytes.
        let secret = "s".repeat(200);
        assert_eq!(built(json!({ "k": secret }), &[&secret])[0].bytes, 3 + 14);
    }

    #[test]
    fn a_field_says_masked_only_where_masking_changed_it() {
        let args = json!({
            "dots": "•••• written by the agent",
            "name s3cret": 1,
            "nested": {"list": ["plain", "Bearer s3cret"]},
            "plain": {"a": [1, true, null]},
            "under": {"s3cret": 1},
        });
        let got: Vec<(String, bool)> = built(args, &["s3cret"])
            .into_iter()
            .map(|f| (f.name, f.masked))
            .collect();
        let expected = [
            ("dots", false),
            ("name ••••", true),
            ("nested", true),
            ("plain", false),
            ("under", true),
        ];
        assert_eq!(got, expected.map(|(n, m)| (n.to_string(), m)));
    }

    #[test]
    fn a_field_is_folded_over_600_characters() {
        // Characters, not bytes: "é" takes two. A list and an object count
        // their compact JSON: `["…"]` adds 4 and `{"a":"…"}` adds 8.
        let e = |n: usize| "é".repeat(n);
        for (at_the_limit, over) in [
            (json!(e(600)), json!(e(601))),
            (json!([e(596)]), json!([e(597)])),
            (json!({"a": e(592)}), json!({"a": e(593)})),
        ] {
            assert!(!built(json!({ "k": at_the_limit }), &[])[0].folded);
            assert!(built(json!({ "k": over }), &[])[0].folded);
        }
        // What is counted is what is shown: the masked value.
        let secret = "s".repeat(700);
        assert!(!built(json!({ "k": secret }), &[&secret])[0].folded);
    }

    #[test]
    fn a_string_equal_to_a_secret_is_masked_wherever_it_is() {
        let args = json!({"a": "s3cret", "b": [{"c": "s3cret"}], "d": "ok"});
        assert_eq!(
            values(args, &["s3cret"]),
            json!({"a": MASK, "b": [{"c": MASK}], "d": "ok"})
        );
    }

    #[test]
    fn a_secret_inside_a_string_a_key_or_a_number_is_masked() {
        let args = json!({"x": "Bearer 4242", "4242": 1, "n": 4242, "q": "a\"b"});
        assert_eq!(
            values(args, &["4242", "a\"b"]),
            json!({"x": "Bearer ••••", "••••": 1, "n": MASK, "q": MASK})
        );
    }

    #[test]
    fn a_secret_holding_another_is_masked_whole() {
        assert_eq!(
            values(json!({"k": "abcdef"}), &["abc", "abcdef"]),
            json!({"k": MASK})
        );
    }

    #[test]
    fn a_very_short_secret_is_masked_wherever_it_occurs() {
        assert_eq!(
            values(json!({"x": "ab", "y": "abc", "ab": 1}), &["ab"]),
            json!({"x": MASK, "y": "••••c", "••••": 1})
        );
        assert_eq!(
            values(json!({"n": 12, "m": 3120}), &["12"]),
            json!({"n": MASK, "m": "3••••0"})
        );
    }

    #[test]
    fn an_empty_secret_masks_nothing() {
        let field = &built(json!({"k": "v"}), &[""])[0];
        assert_eq!((&field.value, field.masked), (&json!("v"), false));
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

    #[test]
    fn a_secret_far_into_a_value_is_masked() {
        let body = format!("{}s3cr3t-value tail", "x".repeat(5000));
        let field = &built(json!({ "body": body }), &["s3cr3t-value"])[0];
        let body = field.value.as_str().unwrap();
        assert!(!body.contains("s3cr3t-value"), "{body}");
        assert!(body.ends_with("x•••• tail"), "{body}");
        assert!(field.masked);
    }

    #[test]
    fn many_keys_that_mask_alike_are_numbered_in_order() {
        let secrets: Vec<String> = (0..50).map(|n| format!("secret-number-{n:02}")).collect();
        let args: JsonObject = secrets.iter().map(|s| (s.clone(), json!(1))).collect();
        let names: Vec<String> = fields(&args, &secrets)
            .into_iter()
            .map(|f| f.name)
            .collect();
        let mut expected = vec![MASK.to_string()];
        expected.extend((2..=50).map(|n| format!("{MASK} ({n})")));
        assert_eq!(names, expected);
    }

    #[test]
    fn keys_that_mask_alike_inside_a_value_are_numbered_too() {
        let secrets = ["secret-number-01", "secret-number-02"];
        let args = json!({"headers": {
            "secret-number-01": 1,
            "secret-number-02": 2,
            MASK: 3,
            "plain": 4,
        }});
        let one = format!("{MASK} (2)");
        let two = format!("{MASK} (3)");
        // The key the agent wrote as the mask itself is kept as one more.
        let inside = &values(args, &secrets)["headers"];
        let mut kept: Vec<(String, Value)> = inside
            .as_object()
            .unwrap()
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        kept.sort_by_key(|(_, v)| v.as_i64());
        let names: Vec<&str> = kept.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(kept.len(), 4);
        assert_eq!(names[3], "plain");
        let mut masks = names[..3].to_vec();
        masks.sort();
        assert_eq!(masks, [MASK, one.as_str(), two.as_str()]);
    }
}
