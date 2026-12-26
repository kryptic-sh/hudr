//! Lossy payload parsing: JSON bytes to a [`HudInput`], repairing undecodable
//! text and dropping only the fields that cannot be read.

use std::borrow::Cow;
use std::collections::BTreeMap;

use serde::Deserialize;
use serde::de::{
    Error as _,
    IgnoredAny,
};
use serde_json::value::RawValue;
use serde_json::{
    Map,
    Value,
};

use super::{
    HudInput,
    RawSubagentCounts,
    RawSubagents,
};
use crate::format::sanitize_text;

/// Parse `bytes` (already trimmed) into a [`HudInput`], dropping every field
/// it cannot read instead of failing the whole payload. Returns the dotted
/// paths of the dropped fields.
///
/// A well-formed payload parses in one strict pass. Only a failed one is
/// repaired: undecodable text becomes U+FFFD first ([`repair_text`]), then each
/// top-level field is checked alone as raw JSON text, and only a field that
/// cannot be read is parsed into a [`serde_json::Value`] to find and drop the
/// bad fields inside it. Fields that read fine, unknown ones included, are
/// never built into a `Value`, so their nesting depth cannot fail the repair.
pub(super) fn parse_payload(bytes: &[u8]) -> Result<(HudInput, Vec<String>), serde_json::Error> {
    if bytes.is_empty() {
        return Ok((HudInput::default(), Vec::new()));
    }
    // Returned for any failure below: it is about the payload as sent, which a
    // later error may not be.
    let strict_err = match read_input(bytes) {
        Ok(raw) => return Ok((raw, Vec::new())),
        Err(err) => err,
    };
    let repaired = repair_text(bytes);
    let bytes = match &repaired {
        Some(repaired) => match read_input(repaired) {
            Ok(raw) => return Ok((raw, Vec::new())),
            Err(_) => repaired.as_slice(),
        },
        None => bytes,
    };
    // Malformed JSON, or a root that is not an object, has no field to drop.
    let Ok(root) = serde_json::from_slice::<BTreeMap<String, Box<RawValue>>>(bytes) else {
        return Err(strict_err);
    };
    let (kept, dropped) = keep_readable_fields(&root)?;
    // Nothing to drop means the strict pass failed on something the repair
    // cannot see, such as a repeated field (the map keeps only the last).
    if dropped.is_empty() {
        return Err(strict_err);
    }
    let raw = serde_json::from_str(&kept).map_err(|_| strict_err)?;
    Ok((raw, dropped))
}

/// `json` as a [`HudInput`], refusing an object in `subagents` that has fields
/// but neither count: one entry outside its list, say, or a map of them. It
/// would read as counts nobody sent, with nothing to report.
fn read_input(json: &[u8]) -> Result<HudInput, serde_json::Error> {
    #[derive(Deserialize)]
    struct SubagentKeys {
        subagents: BTreeMap<String, IgnoredAny>,
    }

    let input: HudInput = serde_json::from_slice(json)?;
    let no_count = RawSubagents::Counts(RawSubagentCounts::default());
    if input.subagents.as_ref() == Some(&no_count) {
        // Without a count, tell an absent or `null` one from another object.
        let SubagentKeys { subagents: keys } = serde_json::from_slice(json)?;
        if !keys.is_empty() && !keys.contains_key("running") && !keys.contains_key("total") {
            return Err(serde_json::Error::custom(
                "`subagents` is an object without `running` or `total`",
            ));
        }
    }
    Ok(input)
}

/// The JSON object of what can be read of `root`, and the dotted paths of the
/// fields dropped from it.
fn keep_readable_fields(
    root: &BTreeMap<String, Box<RawValue>>,
) -> Result<(String, Vec<String>), serde_json::Error> {
    let mut dropped = Vec::new();
    let mut kept = String::from("{");
    for (key, raw) in root {
        let key_json = serde_json::to_string(key)?;
        let alone = |text: &str| format!("{{{key_json}:{text}}}");
        let readable = |text: &str| read_input(alone(text).as_bytes()).is_ok();
        let text = if readable(raw.get()) {
            raw.get().to_owned()
        } else {
            // As in `drop_unreadable_fields`: search inside only where the
            // field's type is an object.
            let key_text = sanitize_text(key);
            match serde_json::from_str::<Value>(raw.get()) {
                Ok(Value::Object(mut obj)) if readable("{}") => {
                    let wrap = |v: Value| Value::Object(Map::from_iter([(key.clone(), v)]));
                    let dropped_before = dropped.len();
                    drop_unreadable_fields(&mut obj, &key_text, &wrap, &mut dropped);
                    let text = Value::Object(obj).to_string();
                    // No field in it is at fault, so the object itself is.
                    if dropped.len() == dropped_before && !readable(&text) {
                        dropped.push(key_text.into_owned());
                        continue;
                    }
                    text
                }
                _ => {
                    dropped.push(key_text.into_owned());
                    continue;
                }
            }
        };
        if kept.len() > 1 {
            kept.push(',');
        }
        kept.push_str(&key_json);
        kept.push(':');
        kept.push_str(&text);
    }
    kept.push('}');
    Ok((kept, dropped))
}

/// `bytes` with text serde_json refuses to decode replaced by U+FFFD, or
/// `None` when there is none: invalid UTF-8 (a title cut inside a multi-byte
/// character, say), then lone surrogate escapes ([`replace_lone_surrogates`]).
/// Invalid UTF-8 never forms a quote or backslash, so replacing it cannot
/// change where strings start or end.
fn repair_text(bytes: &[u8]) -> Option<Vec<u8>> {
    let valid = match String::from_utf8_lossy(bytes) {
        Cow::Borrowed(_) => None,
        Cow::Owned(fixed) => Some(fixed.into_bytes()),
    };
    match &valid {
        Some(fixed) => replace_lone_surrogates(fixed).or(valid),
        None => replace_lone_surrogates(bytes),
    }
}

/// `bytes` with every lone UTF-16 surrogate escape inside a JSON string (a
/// `\ud800` with no `\udc00`-range escape right after it, or the reverse)
/// replaced by `\ufffd`, the same length; `None` when there is none.
/// [`serde_json`] rejects lone surrogates in strings it decodes, which a
/// harness can send by cutting a title between the two halves of a pair.
/// Malformed escapes are left for the parser to report.
fn replace_lone_surrogates(bytes: &[u8]) -> Option<Vec<u8>> {
    const ESCAPE_BYTES: usize = 6;
    let mut out: Option<Vec<u8>> = None;
    let mut replace = |at: usize| {
        out.get_or_insert_with(|| bytes.to_vec())[at..at + ESCAPE_BYTES]
            .copy_from_slice(b"\\ufffd");
    };
    let mut in_string = false;
    // Start of a leading-surrogate escape still waiting for its trailing one.
    let mut pending: Option<usize> = None;
    let mut i = 0;
    while i < bytes.len() {
        let unit = (in_string && bytes[i] == b'\\' && bytes.get(i + 1) == Some(&b'u'))
            .then(|| bytes.get(i + 2..i + ESCAPE_BYTES))
            .flatten()
            .filter(|hex| hex.iter().all(u8::is_ascii_hexdigit))
            .and_then(|hex| u16::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok());
        let paired = pending.is_some() && unit.is_some_and(|u| (0xDC00..=0xDFFF).contains(&u));
        if let Some(at) = pending.take()
            && !paired
        {
            replace(at);
        }
        if let Some(unit) = unit {
            match unit {
                0xD800..=0xDBFF => pending = Some(i),
                0xDC00..=0xDFFF if !paired => replace(i),
                _ => {}
            }
            i += ESCAPE_BYTES;
            continue;
        }
        match bytes[i] {
            b'"' => in_string = !in_string,
            // Any other escape: skip its escaped byte, which may be a quote.
            b'\\' if in_string => i += 1,
            _ => {}
        }
        i += 1;
    }
    if let Some(at) = pending {
        replace(at);
    }
    out
}

/// Remove from `obj` each field that [`HudInput`] cannot read, recording its
/// path (prefixed by `path`) in `dropped`. A bad field whose type is an object
/// loses only the bad fields inside it; any other bad field, an array
/// included, is dropped whole.
///
/// `wrap` rebuilds a whole payload around a value at `obj`'s depth, so each
/// field is checked alone: field types do not depend on their siblings.
fn drop_unreadable_fields(
    obj: &mut Map<String, Value>,
    path: &str,
    wrap: &dyn Fn(Value) -> Value,
    dropped: &mut Vec<String>,
) {
    let keys: Vec<String> = obj.keys().cloned().collect();
    for key in keys {
        let alone = |v: Value| wrap(Value::Object(Map::from_iter([(key.clone(), v)])));
        let readable = |v: &Value| HudInput::deserialize(alone(v.clone())).is_ok();
        if readable(&obj[&key]) {
            continue;
        }
        let key_text = sanitize_text(&key);
        let field_path = if path.is_empty() {
            key_text.into_owned()
        } else {
            format!("{path}.{key_text}")
        };
        // Search inside only where the field's type is an object, which an
        // empty one satisfies; anything else (`{}` where a string or array
        // belongs) cannot be repaired, so the search stops at the schema's
        // depth however deep the payload nests.
        match obj.get_mut(&key) {
            Some(Value::Object(child)) if readable(&Value::Object(Map::new())) => {
                drop_unreadable_fields(child, &field_path, &alone, dropped);
            }
            _ => {
                obj.remove(&key);
                dropped.push(field_path);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::{
        HarnessKind,
        HudState,
        IngestOptions,
        ingest_bytes,
        ingest_bytes_reporting,
    };

    #[test]
    fn empty_json_and_malformed_json_behave_cleanly() {
        let empty = ingest_bytes(b"{}", &IngestOptions::default()).unwrap();
        assert_eq!(empty.harness, HarnessKind::Generic);
        assert_eq!(empty.model_name, None);

        let blank = ingest_bytes(b"  \n ", &IngestOptions::default()).unwrap();
        assert_eq!(blank.harness, HarnessKind::Generic);

        assert!(ingest_bytes(b"{not json", &IngestOptions::default()).is_err());
    }

    #[test]
    fn fields_of_the_wrong_type_drop_alone_and_are_reported() {
        let ingest = |json: &[u8]| ingest_bytes_reporting(json, &IngestOptions::default()).unwrap();

        // A well-formed payload drops nothing.
        let (_, dropped) = ingest(br#"{"model": {"display_name": "Gem"}}"#);
        assert!(dropped.is_empty());

        // A bad top-level field goes; the rest of the payload stays.
        let (state, dropped) =
            ingest(br#"{"model": {"display_name": "Gem"}, "terminal_width": "wide"}"#);
        assert_eq!(state.model_name.as_deref(), Some("Gem"));
        assert_eq!(state.terminal_width, None);
        assert_eq!(dropped, ["terminal_width"]);

        // Inside an object only the bad field goes: the 5h window keeps its
        // usage and loses its reset time, and the 7d window is untouched.
        let (state, dropped) = ingest(
            br#"{
                "session_id": "s-1",
                "rate_limits": {
                    "five_hour": { "used_percentage": 15.0, "reset_in_seconds": -5 },
                    "seven_day": { "used_percentage": 3, "reset_in_seconds": 60 }
                }
            }"#,
        );
        assert_eq!(dropped, ["rate_limits.five_hour.reset_in_seconds"]);
        let labels: Vec<_> = state.quotas.iter().map(|q| q.label).collect();
        assert_eq!(labels, [Some("5h"), Some("7d")]);
        assert!((state.quotas[0].remaining_fraction - 0.85).abs() < 1e-9);
        assert_eq!(state.quotas[0].reset_in_seconds, None);
        assert_eq!(state.quotas[1].reset_in_seconds, Some(60));

        // An object that holds no counts is dropped whole, and reported once
        // rather than with the fields inside it.
        let (state, dropped) =
            ingest(br#"{"subagents": {"a": {"status": 5}}, "model": {"display_name": "Gem"}}"#);
        assert_eq!(dropped, ["subagents"]);
        assert_eq!(state.subagents, None);
        assert_eq!(state.model_name.as_deref(), Some("Gem"));

        // An array is all or nothing: one bad entry drops every subagent.
        let (state, dropped) = ingest(br#"{"subagents": [{"status": "running"}, {"status": 5}]}"#);
        assert_eq!(dropped, ["subagents"]);
        assert_eq!(state.subagents, None);

        // A bad entry in Antigravity's quota map loses only its reset time.
        let (state, dropped) = ingest(
            br#"{"product": "antigravity", "quota": {
                "gemini-5h": { "remaining_fraction": 0.5, "reset_in_seconds": -1 },
                "gemini-weekly": { "remaining_fraction": 0.9, "reset_in_seconds": 60 }
            }}"#,
        );
        assert_eq!(dropped, ["quota.gemini-5h.reset_in_seconds"]);
        assert_eq!(state.quotas.len(), 2);
        assert_eq!(state.quotas[0].reset_in_seconds, None);
        assert_eq!(state.quotas[1].reset_in_seconds, Some(60));

        // Inside an untagged object only the bad field goes, so the model
        // name falls back to the id.
        let (state, dropped) = ingest(br#"{"model": {"display_name": 5, "id": "gem-x"}}"#);
        assert_eq!(dropped, ["model.display_name"]);
        assert_eq!(state.model_name.as_deref(), Some("gem-x"));

        // Payload keys reach the warning with terminal controls stripped.
        let (_, dropped) =
            ingest(br#"{"quota": {"g\u001b]52;c;x\u0007": {"reset_in_seconds": -1}}}"#);
        assert_eq!(dropped, ["quota.g]52;c;x.reset_in_seconds"]);
    }

    #[test]
    fn subagent_counts_keep_what_reads_and_report_the_rest() {
        let ingest = |subagents: &str| {
            let json = format!(r#"{{"model": "gem", "subagents": {subagents}}}"#);
            let (state, dropped) =
                ingest_bytes_reporting(json.as_bytes(), &IngestOptions::default()).unwrap();
            assert_eq!(state.model_name.as_deref(), Some("gem"), "{subagents}");
            let counts = state.subagents.map(|counts| (counts.running, counts.total));
            (counts, dropped)
        };

        // Nothing here is of the wrong type. Without `running` there is nothing
        // to show, and contradicting counts stay as sent.
        for (subagents, counts) in [
            (r#"{"running": 1, "total": 2}"#, Some((1, Some(2)))),
            (r#"{"running": 0, "total": 0}"#, Some((0, Some(0)))),
            (r#"{"running": 3, "total": 2}"#, Some((3, Some(2)))),
            (r#"{"running": 3}"#, Some((3, None))),
            (r#"{"running": 3, "total": null}"#, Some((3, None))),
            (r#"{"total": 2}"#, None),
            (r#"{"running": null}"#, None),
            (r#"{"total": null}"#, None),
            (r#"{"running": null, "total": null}"#, None),
            ("{}", None),
            ("null", None),
            // Unknown fields are skipped, as everywhere in a payload.
            (r#"{"running": 1, "idle": "x"}"#, Some((1, None))),
            (r#"{"running": 1, "status": "running"}"#, Some((1, None))),
        ] {
            assert_eq!(ingest(subagents), (counts, Vec::new()), "{subagents}");
        }

        // A count that is not a whole number from zero up goes alone.
        for bad in [
            "-1",
            "1.5",
            "1.0",
            "18446744073709551616",
            "1e30",
            r#""2""#,
            "true",
            "[1]",
        ] {
            assert_eq!(
                ingest(&format!(r#"{{"running": {bad}, "total": 2, "idle": 1}}"#)),
                (None, vec!["subagents.running".to_string()]),
                "{bad}"
            );
            assert_eq!(
                ingest(&format!(r#"{{"running": 1, "total": {bad}}}"#)),
                (Some((1, None)), vec!["subagents.total".to_string()]),
                "{bad}"
            );
        }
        let (counts, dropped) = ingest(r#"{"running": "x", "total": "y", "idle": 1}"#);
        assert_eq!(counts, None);
        assert_eq!(dropped, ["subagents.running", "subagents.total"]);

        // Neither a list nor counts: a lone entry, a map of entries, misspelled
        // counts and a bare number go whole.
        for other in [
            r#"{"status": "running"}"#,
            r#"{"a": {"status": "running"}, "b": {"status": "idle"}}"#,
            r#"{"runing": 1}"#,
            r#"{"a": 1, "a": 2}"#,
            "2",
        ] {
            assert_eq!(
                ingest(other),
                (None, vec!["subagents".to_string()]),
                "{other}"
            );
        }
    }

    #[test]
    fn what_a_subagent_list_skips_over_does_not_have_to_decode() {
        // Past serde_json's recursion limit, a lone surrogate and a number out
        // of range, each in a field that hudr does not read.
        let deep = format!("{}1{}", "[".repeat(300), "]".repeat(300));
        for skipped in [deep.as_str(), r#""x\ud83d""#, "1e999"] {
            let json = format!(r#"{{"subagents": [{{"status": "running", "extra": {skipped}}}]}}"#);
            let input: HudInput = serde_json::from_str(&json).unwrap();
            let (state, dropped) =
                ingest_bytes_reporting(json.as_bytes(), &IngestOptions::default()).unwrap();
            assert!(dropped.is_empty());
            assert_eq!(state.subagents.unwrap().running, 1);
            assert_eq!(
                state,
                HudState::from_input(&input, &IngestOptions::default())
            );
        }
    }

    #[test]
    fn a_repeated_field_fails_the_payload_unless_another_field_is_dropped() {
        let json = br#"{"cwd": "/a", "cwd": "/b"}"#;
        assert!(ingest_bytes(json, &IngestOptions::default()).is_err());

        let json = br#"{"cwd": "/a", "cwd": "/b", "terminal_width": "wide"}"#;
        let (state, dropped) = ingest_bytes_reporting(json, &IngestOptions::default()).unwrap();
        assert_eq!(state.cwd.as_deref(), Some("/b"));
        assert_eq!(dropped, ["terminal_width"]);
    }

    #[test]
    fn replace_lone_surrogates_rewrites_only_unpaired_escapes_in_strings() {
        let fix = |json: &str| {
            replace_lone_surrogates(json.as_bytes()).map(|b| String::from_utf8(b).unwrap())
        };
        // A lone leading or trailing half becomes U+FFFD, in either case.
        assert_eq!(
            fix(r#"{"t":"a\ud800b"}"#).as_deref(),
            Some(r#"{"t":"a\ufffdb"}"#)
        );
        assert_eq!(
            fix(r#"{"t":"\uDE00"}"#).as_deref(),
            Some(r#"{"t":"\ufffd"}"#)
        );
        assert_eq!(
            fix(r#"{"t":"x\ud83d"}"#).as_deref(),
            Some(r#"{"t":"x\ufffd"}"#)
        );
        // A leading half followed by a whole pair loses only itself.
        assert_eq!(
            fix(r#"{"t":"\ud800\ud83d\ude00"}"#).as_deref(),
            Some(r#"{"t":"\ufffd\ud83d\ude00"}"#)
        );
        // After an escaped quote the string goes on.
        assert_eq!(
            fix(r#"{"t":"a\"\ud800"}"#).as_deref(),
            Some(r#"{"t":"a\"\ufffd"}"#)
        );
        // Whole pairs, an escaped backslash before `u` (literal text), and
        // payloads without escapes are left alone.
        assert_eq!(fix(r#"{"t":"\ud83d\ude00"}"#), None);
        assert_eq!(fix(r#"{"t":"\\ud800"}"#), None);
        assert_eq!(fix(r#"{"t":"plain"}"#), None);
    }

    #[test]
    fn a_title_cut_inside_a_surrogate_pair_reads_as_a_replacement_character() {
        let json = br#"{"conversation_title": "Fix the bug \ud83d", "model": "gem"}"#;
        let (state, dropped) = ingest_bytes_reporting(json, &IngestOptions::default()).unwrap();
        assert!(dropped.is_empty());
        assert_eq!(state.session_name.as_deref(), Some("Fix the bug \u{FFFD}"));
        assert_eq!(state.model_name.as_deref(), Some("gem"));
    }

    #[test]
    fn repaired_text_and_dropped_fields_combine() {
        let ingest = |json: &[u8]| ingest_bytes_reporting(json, &IngestOptions::default());

        // The drop pass reads the repaired text, so the title survives.
        let (state, dropped) =
            ingest(br#"{"conversation_title": "x\ud83d", "terminal_width": "wide"}"#).unwrap();
        assert_eq!(dropped, ["terminal_width"]);
        assert_eq!(state.session_name.as_deref(), Some("x\u{FFFD}"));

        // So does the path, next to an object that holds no counts.
        let (state, dropped) = ingest(br#"{"cwd": "/b\ud800", "subagents": {"a": 1}}"#).unwrap();
        assert_eq!(dropped, ["subagents"]);
        assert_eq!(state.cwd.as_deref(), Some("/b\u{FFFD}"));
        assert_eq!(state.subagents, None);

        // Field names are decoded strictly too, unknown ones included.
        let (state, dropped) = ingest(br#"{"k\udc00": 1, "model": "gem"}"#).unwrap();
        assert!(dropped.is_empty());
        assert_eq!(state.model_name.as_deref(), Some("gem"));
    }

    #[test]
    fn a_title_cut_inside_a_utf8_character_reads_as_a_replacement_character() {
        // "é" is 0xC3 0xA9; the title ends after its first byte.
        let mut json = br#"{"model": "gem", "conversation_title": "caf"#.to_vec();
        json.extend_from_slice(b"\xC3\"}");
        let (state, dropped) = ingest_bytes_reporting(&json, &IngestOptions::default()).unwrap();
        assert!(dropped.is_empty());
        assert_eq!(state.session_name.as_deref(), Some("caf\u{FFFD}"));

        // Next to a wrong-typed field, in an unknown field.
        let mut json = br#"{"terminal_width": "wide", "extra": "caf"#.to_vec();
        json.extend_from_slice(b"\xC3\", \"model\": \"gem\"}");
        let (state, dropped) = ingest_bytes_reporting(&json, &IngestOptions::default()).unwrap();
        assert_eq!(dropped, ["terminal_width"]);
        assert_eq!(state.model_name.as_deref(), Some("gem"));
    }

    #[test]
    fn deep_unknown_fields_do_not_stop_a_wrong_typed_field_being_dropped() {
        // Past serde_json::Value's recursion limit, which the repair never
        // builds for fields that read fine.
        let deep = format!("{}1{}", "[".repeat(300), "]".repeat(300));
        let json = format!(r#"{{"terminal_width": "wide", "extra": {deep}, "model": "gem"}}"#);
        let (state, dropped) =
            ingest_bytes_reporting(json.as_bytes(), &IngestOptions::default()).unwrap();
        assert_eq!(dropped, ["terminal_width"]);
        assert_eq!(state.model_name.as_deref(), Some("gem"));

        // A bad field whose own value nests that deep is dropped whole.
        let json = format!(
            r#"{{"workspace": {{"current_dir": 5, "x": {deep}}}, "cwd": "/a", "model": "gem"}}"#
        );
        let (state, dropped) =
            ingest_bytes_reporting(json.as_bytes(), &IngestOptions::default()).unwrap();
        assert_eq!(dropped, ["workspace"]);
        assert_eq!(state.cwd.as_deref(), Some("/a"));
        assert_eq!(state.model_name.as_deref(), Some("gem"));
    }
}
