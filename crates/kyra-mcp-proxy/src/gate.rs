//! Which tools a client may see, and how tool names are built.

use std::collections::{BTreeMap, BTreeSet};

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use rmcp::model::Tool;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

/// Whether a connector may show its tools to a client.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Mode {
    #[serde(rename = "read-only")]
    ReadOnly,
    #[serde(rename = "read-and-send")]
    ReadAndSend,
}

/// Lowercase letters, digits and `-`, 1 to 32 characters.
pub fn is_connector_name(s: &str) -> bool {
    (1..=32).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// `<connector>__<tool>`, or `None` when the connector is not a valid
/// connector name, the name is longer than `limit` or the tool name has
/// characters outside `[A-Za-z0-9_-]`. Never truncates.
pub fn qualified(connector: &str, tool: &str, limit: usize) -> Option<String> {
    let clean = is_connector_name(connector)
        && !tool.is_empty()
        && tool
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
    let name = format!("{connector}__{tool}");
    (clean && name.len() <= limit).then_some(name)
}

/// Splits a qualified name at its first `__`.
pub fn split(qualified: &str) -> Option<(&str, &str)> {
    qualified.split_once("__")
}

/// Stands for what a person was shown of `tool`: its description, input
/// schema and annotations, whatever the order of their keys. Of a stored tool,
/// whose secrets are masked, so a secret's value is no part of it.
pub fn fingerprint(tool: &Tool) -> String {
    let parts = serde_json::json!([tool.description, tool.input_schema, tool.annotations]);
    let mut text = String::new();
    canonical(&parts, &mut text);
    STANDARD.encode(Sha256::digest(text.as_bytes()))
}

/// The parts of `tool` a person is shown, under its name: what a
/// [`fingerprint`] stands for and nothing else.
pub(crate) fn version(tool: &Tool) -> Tool {
    let mut version = Tool::new(tool.name.clone(), "", tool.input_schema.clone());
    version.description = tool.description.clone();
    version.annotations = tool.annotations.clone();
    version
}

/// `value` written as JSON with the keys of every object in order.
fn canonical(value: &Value, out: &mut String) {
    match value {
        Value::Object(object) => {
            let mut keys: Vec<_> = object.keys().collect();
            keys.sort();
            out.push('{');
            for key in keys {
                out.push_str(&Value::from(key.as_str()).to_string());
                out.push(':');
                canonical(&object[key], out);
                out.push(',');
            }
            out.push('}');
        }
        Value::Array(items) => {
            out.push('[');
            for item in items {
                canonical(item, out);
                out.push(',');
            }
            out.push(']');
        }
        other => out.push_str(&other.to_string()),
    }
}

pub fn declared_read_only(tool: &Tool) -> bool {
    tool.annotations
        .as_ref()
        .is_some_and(|a| a.read_only_hint == Some(true))
}

pub fn declared_destructive(tool: &Tool) -> bool {
    tool.annotations
        .as_ref()
        .is_some_and(|a| a.destructive_hint == Some(true))
}

/// The person accepted `tool` as `fingerprint` says it is now, and it is not
/// declared destructive: destructive wins over every other claim. What its
/// server says of it never counts by itself.
pub fn reads(tool: &Tool, fingerprint: &str, accepted: Option<&BTreeMap<String, String>>) -> bool {
    !declared_destructive(tool)
        && accepted
            .and_then(|a| a.get(tool.name.as_ref()))
            .is_some_and(|was| was == fingerprint)
}

/// In read-only mode, a tool the person once accepted, whether or not it is
/// still what was accepted: one that is not stays offered and asks. A mark
/// with no accepted tool behind it counts for one that is not destructive.
pub fn offered(
    tool: &Tool,
    mode: Mode,
    marks: &BTreeSet<String>,
    accepted: Option<&BTreeMap<String, String>>,
) -> bool {
    let name = tool.name.as_ref();
    match mode {
        Mode::ReadOnly => {
            accepted.is_some_and(|a| a.contains_key(name))
                || marks.contains(name) && !declared_destructive(tool)
        }
        Mode::ReadAndSend => true,
    }
}

/// The name a connector's tool is listed under, or `None` when the listing
/// leaves it out: its mode does not offer it, or its qualified name is not
/// valid or longer than `limit`. Listing and calling both ask this.
pub fn listed_name(
    connector: &str,
    tool: &Tool,
    mode: Mode,
    marks: &BTreeSet<String>,
    accepted: Option<&BTreeMap<String, String>>,
    limit: usize,
) -> Option<String> {
    if !offered(tool, mode, marks, accepted) {
        return None;
    }
    qualified(connector, &tool.name, limit)
}

/// A person can accept any tool as read only but one its server declares
/// destructive.
pub fn can_mark(tool: &Tool) -> bool {
    !declared_destructive(tool)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rmcp::model::ToolAnnotations;
    use std::sync::Arc;

    fn tool(name: &'static str, ann: Option<ToolAnnotations>) -> Tool {
        let t = Tool::new(name, "", Arc::new(serde_json::Map::new()));
        match ann {
            Some(a) => t.with_annotations(a),
            None => t,
        }
    }

    fn marks(names: &[&str]) -> BTreeSet<String> {
        names.iter().map(|s| s.to_string()).collect()
    }

    /// `tools` accepted as they are.
    fn accepted(tools: &[&Tool]) -> BTreeMap<String, String> {
        let entry = |t: &&Tool| (t.name.to_string(), fingerprint(t));
        tools.iter().map(entry).collect()
    }

    #[test]
    fn connector_names_are_lowercase_digits_and_dashes() {
        assert!(is_connector_name("github"));
        assert!(is_connector_name("my-db2"));
        assert!(!is_connector_name(""));
        assert!(!is_connector_name("GitHub"));
        assert!(!is_connector_name("a_b"));
        assert!(!is_connector_name("a b"));
        assert!(!is_connector_name(&"a".repeat(33)));
        assert!(is_connector_name(&"a".repeat(32)));
    }

    #[test]
    fn a_qualified_name_joins_with_two_underscores_and_respects_the_limit() {
        assert_eq!(
            qualified("github", "create_issue", 48),
            Some("github__create_issue".to_string())
        );
        // "github__" is 8 characters, so 40 more fit exactly and 41 do not.
        assert!(qualified("github", &"t".repeat(40), 48).is_some());
        assert_eq!(qualified("github", &"t".repeat(41), 48), None);
        assert_eq!(qualified("db", "drop table", 48), None);
    }

    #[test]
    fn split_takes_the_first_double_underscore() {
        assert_eq!(split("db__run__fast"), Some(("db", "run__fast")));
        assert_eq!(split("run_fast"), None);
    }

    #[test]
    fn read_only_mode_offers_accepted_and_marked_tools_only() {
        let read = tool("read", Some(ToolAnnotations::new().read_only(true)));
        let query = tool("query", None);
        let drop = tool("drop", Some(ToolAnnotations::new().destructive(true)));
        let m = marks(&["query", "drop"]);
        let a = accepted(&[&query]);
        assert!(!offered(&read, Mode::ReadOnly, &m, Some(&a)));
        assert!(offered(
            &read,
            Mode::ReadOnly,
            &m,
            Some(&accepted(&[&read]))
        ));
        assert!(offered(&query, Mode::ReadOnly, &m, Some(&a)));
        assert!(!offered(&drop, Mode::ReadOnly, &m, Some(&a)));
        for t in [&read, &query, &drop] {
            assert!(offered(t, Mode::ReadAndSend, &m, None));
        }
    }

    #[test]
    fn destructive_wins_over_read_only_even_when_marked() {
        let both = tool(
            "both",
            Some(ToolAnnotations::new().read_only(true).destructive(true)),
        );
        let m = marks(&["both"]);
        let a = accepted(&[&both]);
        assert!(!reads(&both, &fingerprint(&both), Some(&a)));
        assert!(!offered(&both, Mode::ReadOnly, &m, None));
        assert!(!offered(&both, Mode::ReadOnly, &marks(&[]), None));
        assert!(offered(&both, Mode::ReadAndSend, &m, None));
        assert!(!can_mark(&both));
    }

    #[test]
    fn a_tool_never_accepted_is_hidden_in_read_only_mode() {
        let read = tool("read", Some(ToolAnnotations::new().read_only(true)));
        assert!(!reads(&read, &fingerprint(&read), None));
        assert!(!offered(&read, Mode::ReadOnly, &marks(&[]), None));
    }

    #[test]
    fn a_qualified_name_needs_a_valid_connector_name() {
        assert_eq!(qualified("", "read", 48), None);
        assert_eq!(qualified("GitHub", "read", 48), None);
        assert_eq!(qualified("a_b", "read", 48), None);
        assert_eq!(qualified(&"a".repeat(33), "read", 100), None);
        assert!(qualified("github", "read", 48).is_some());
    }

    #[test]
    fn a_tool_can_be_marked_unless_it_is_destructive() {
        let read = tool("read", Some(ToolAnnotations::new().read_only(true)));
        let query = tool("query", None);
        let drop = tool("drop", Some(ToolAnnotations::new().destructive(true)));
        assert!(can_mark(&query));
        assert!(can_mark(&read));
        assert!(!can_mark(&drop));
    }

    #[test]
    fn a_listed_name_needs_the_mode_to_offer_it_and_a_valid_short_name() {
        let read = tool("read", Some(ToolAnnotations::new().read_only(true)));
        let query = tool("query", None);
        let (m, a) = (marks(&[]), accepted(&[&read]));
        let name =
            |connector, tool, mode, limit| listed_name(connector, tool, mode, &m, Some(&a), limit);
        assert_eq!(
            name("db", &read, Mode::ReadOnly, 48).as_deref(),
            Some("db__read")
        );
        assert_eq!(name("db", &query, Mode::ReadOnly, 48), None);
        assert_eq!(name("db", &read, Mode::ReadOnly, 7), None);
        assert_eq!(name("DB", &read, Mode::ReadAndSend, 48), None);
    }

    #[test]
    fn a_fingerprint_is_the_same_whatever_the_order_of_the_keys() {
        let of = |schema: &str| {
            let schema = serde_json::from_str(schema).unwrap();
            fingerprint(&Tool::new("query", "asks", Arc::new(schema)))
        };
        let one = of(r#"{"type":"object","properties":{"a":{"type":"string","title":"A"}}}"#);
        let other = of(r#"{"properties":{"a":{"title":"A","type":"string"}},"type":"object"}"#);
        assert_eq!(one, other);
        assert!(!one.is_empty());
    }

    #[test]
    fn a_fingerprint_changes_with_each_part_a_person_is_shown() {
        let base = Tool::new("query", "asks", Arc::new(serde_json::Map::new()));
        let mut described = base.clone();
        described.description = Some("writes".into());
        let mut schema = serde_json::Map::new();
        schema.insert("type".into(), "object".into());
        let mut shaped = base.clone();
        shaped.input_schema = Arc::new(schema);
        let annotated = base
            .clone()
            .with_annotations(ToolAnnotations::new().read_only(true));
        for changed in [described, shaped, annotated] {
            assert_ne!(fingerprint(&changed), fingerprint(&base), "{changed:?}");
        }
        let mut titled = base.clone();
        titled.title = Some("Query".into());
        assert_eq!(fingerprint(&titled), fingerprint(&base));
    }

    #[test]
    fn modes_use_their_kebab_case_names() {
        assert_eq!(
            serde_json::to_string(&Mode::ReadOnly).unwrap(),
            "\"read-only\""
        );
        assert_eq!(
            serde_json::from_str::<Mode>("\"read-and-send\"").unwrap(),
            Mode::ReadAndSend
        );
    }
}
