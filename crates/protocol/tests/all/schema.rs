//! A checker for the few JSON Schema keywords `protocol/waja.schema.json` may use.

use serde_json::Value;
use std::path::PathBuf;

/// Keywords that check a value.
const CHECKING: &[&str] = &[
    "$ref",
    "type",
    "properties",
    "required",
    "enum",
    "const",
    "items",
    "oneOf",
    "minProperties",
];
/// Keywords that only describe, or hold definitions.
const PASSIVE: &[&str] = &["$defs", "$schema", "description"];

pub fn protocol_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../protocol")
}

pub fn load() -> Value {
    let text = std::fs::read_to_string(protocol_dir().join("waja.schema.json")).expect("read schema");
    serde_json::from_str(&text).expect("schema is JSON")
}

/// Check `value` against the definition `part` of `schema`.
pub fn check(schema: &Value, part: &str, value: &Value) -> Result<(), String> {
    let def = schema
        .get("$defs")
        .and_then(|d| d.get(part))
        .ok_or_else(|| format!("no definition {part}"))?;
    check_at(schema, def, value, part)
}

fn check_at(root: &Value, sub: &Value, value: &Value, at: &str) -> Result<(), String> {
    let sub = sub
        .as_object()
        .ok_or_else(|| format!("{at}: a schema must be an object"))?;
    for (key, arg) in sub {
        match key.as_str() {
            "$ref" => {
                let name = arg
                    .as_str()
                    .and_then(|r| r.strip_prefix("#/$defs/"))
                    .ok_or_else(|| format!("{at}: $ref must be #/$defs/<name>"))?;
                let def = root
                    .get("$defs")
                    .and_then(|d| d.get(name))
                    .ok_or_else(|| format!("{at}: no definition {name}"))?;
                check_at(root, def, value, name)?;
            }
            "type" => {
                let want = arg.as_str().ok_or_else(|| format!("{at}: type must be a string"))?;
                let ok = match want {
                    "object" => value.is_object(),
                    "array" => value.is_array(),
                    "string" => value.is_string(),
                    "boolean" => value.is_boolean(),
                    "number" => value.is_number(),
                    "integer" => value.is_i64() || value.is_u64(),
                    other => panic!("{at}: the checker does not know the type {other}"),
                };
                if !ok {
                    return Err(format!("{at}: expected {want}, got {value}"));
                }
            }
            "properties" => {
                // Only an object has properties; `type` says whether it must be one.
                if let Some(object) = value.as_object() {
                    let props = arg
                        .as_object()
                        .ok_or_else(|| format!("{at}: properties must be an object"))?;
                    for (name, inner) in props {
                        if let Some(v) = object.get(name) {
                            check_at(root, inner, v, &format!("{at}.{name}"))?;
                        }
                    }
                }
            }
            "required" => {
                if let Some(object) = value.as_object() {
                    let names = arg
                        .as_array()
                        .ok_or_else(|| format!("{at}: required must be an array"))?;
                    for name in names {
                        let name = name.as_str().expect("required holds strings");
                        if !object.contains_key(name) {
                            return Err(format!("{at}: missing {name}"));
                        }
                    }
                }
            }
            "enum" => {
                let options = arg.as_array().ok_or_else(|| format!("{at}: enum must be an array"))?;
                if !options.contains(value) {
                    return Err(format!("{at}: {value} is not one of {arg}"));
                }
            }
            "const" => {
                if arg != value {
                    return Err(format!("{at}: {value} is not {arg}"));
                }
            }
            "items" => {
                if let Some(list) = value.as_array() {
                    for (i, v) in list.iter().enumerate() {
                        check_at(root, arg, v, &format!("{at}[{i}]"))?;
                    }
                }
            }
            "oneOf" => {
                let options = arg.as_array().ok_or_else(|| format!("{at}: oneOf must be an array"))?;
                let passed = options.iter().filter(|o| check_at(root, o, value, at).is_ok()).count();
                if passed != 1 {
                    return Err(format!("{at}: {passed} of the oneOf options match {value}, want 1"));
                }
            }
            "minProperties" => {
                if let Some(object) = value.as_object() {
                    let n = arg.as_u64().expect("minProperties is a number") as usize;
                    if object.len() < n {
                        return Err(format!("{at}: fewer than {n} properties"));
                    }
                }
            }
            k if PASSIVE.contains(&k) => {}
            other => panic!("{at}: the checker does not know the keyword {other}"),
        }
    }
    Ok(())
}

/// Every keyword used anywhere in `sub`, a schema, as (path, keyword).
fn keywords(sub: &Value, at: &str, out: &mut Vec<(String, String)>) {
    let Some(object) = sub.as_object() else { return };
    for (key, arg) in object {
        out.push((at.to_string(), key.clone()));
        let here = format!("{at}/{key}");
        match key.as_str() {
            "$defs" | "properties" => {
                for (name, inner) in arg.as_object().into_iter().flatten() {
                    keywords(inner, &format!("{here}/{name}"), out);
                }
            }
            "items" => keywords(arg, &here, out),
            "oneOf" => {
                for (i, inner) in arg.as_array().into_iter().flatten().enumerate() {
                    keywords(inner, &format!("{here}/{i}"), out);
                }
            }
            _ => {}
        }
    }
}

#[test]
fn the_checker_refuses_what_the_schema_refuses() {
    let schema = load();
    let bad_to = [
        r#"{"answer":{"id":1}}"#,
        r#"{"answer":{"id":1,"allow":"forever"}}"#,
        r#"{"message":{"id":"1","text":"x"}}"#,
        r#"{"hologram":{}}"#,
        r#"{}"#,
        r#"[]"#,
    ];
    for line in bad_to {
        let value: Value = serde_json::from_str(line).unwrap();
        assert!(check(&schema, "to_waja", &value).is_err(), "to_waja accepted {line}");
    }
    let bad_from = [
        r#"{"step":{"id":"1","state":"ok"}}"#,
        r#"{"step":{"id":1,"state":"sideways"}}"#,
        r#"{"turn":{}}"#,
        r#"{"ask":{"id":1,"tool":"terminal","args":[],"cwd":"/","reason":"change"}}"#,
        r#"{"done":3}"#,
        r#"{"done":{},"bad":{"text":"two kinds"}}"#,
        r#"{}"#,
    ];
    for line in bad_from {
        let value: Value = serde_json::from_str(line).unwrap();
        assert!(
            check(&schema, "from_waja", &value).is_err(),
            "from_waja accepted {line}"
        );
    }
    let good: Value = serde_json::from_str(r#"{"answer":{"id":1,"allow":"no","future":true},"x":1}"#).unwrap();
    assert_eq!(check(&schema, "to_waja", &good), Ok(()));
}

#[test]
#[should_panic(expected = "does not know the keyword")]
fn the_checker_fails_loudly_on_an_unknown_keyword() {
    let schema: Value = serde_json::json!({"$defs": {"x": {"pattern": "a"}}});
    let _ = check(&schema, "x", &serde_json::json!("a"));
}

#[test]
fn the_schema_uses_only_keywords_the_checker_knows() {
    let schema = load();
    let mut used = Vec::new();
    keywords(&schema, "", &mut used);
    assert!(used.len() > 50, "the walk found too little: {}", used.len());
    for (at, key) in &used {
        assert!(
            CHECKING.contains(&key.as_str()) || PASSIVE.contains(&key.as_str()),
            "{at}: unknown keyword {key}"
        );
        assert_ne!(key, "additionalProperties", "{at}: a receiver must skip new fields");
    }
}
