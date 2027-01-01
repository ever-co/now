// SPDX-License-Identifier: Apache-2.0
//! The event schemas, read from `contracts/events/`, and a validator for the part of JSON Schema
//! 2020-12 they are written in (spec 033 FR-004, SC-001).
//!
//! # Why a subset, and why it refuses the rest
//!
//! The published schemas are judged by `ajv` in `contracts/events/validate-events.cjs`, which is the
//! validator an integrator would use. The Rust tests need to judge something `ajv` never sees: the
//! rows the product actually wrote, on real Postgres, in the transaction that wrote them. Pulling a
//! full JSON Schema implementation into the workspace for that is a dependency for a test; the
//! schemas use a dozen keywords, so this implements those and **refuses every other keyword by
//! name**. A schema that started using `oneOf` would fail here loudly rather than be half-checked,
//! and the catalogue test also runs every named fixture through this and requires the verdict its
//! file name states — the verdicts `ajv` is held to — so the two validators cannot quietly disagree
//! about what the fixtures prove.
//!
//! # Strict mode
//!
//! The published schemas are OPEN: within a version, fields may be added (FR-002), so a consumer's
//! validator must accept a field it does not know yet. Our own rows are held to more: in strict mode
//! a field the schema does not declare is an error, so a payload cannot grow a field — an e-mail,
//! say — without the schema, and therefore the documentation, saying so first.
//!
//! # Conditions
//!
//! `if` / `then` / `else` state a rule between fields the enclosing schema already declares — a
//! refund's sale fields are `null` exactly when its `slot_id` is (spec 033). Their
//! subschemas are applied OPEN whatever the mode: they constrain values, they declare nothing, and
//! strict mode's undeclared-field check belongs to the schema that does. An `if` that uses a keyword
//! this validator does not implement still reports it, rather than quietly choosing `else`.

use std::path::{Path, PathBuf};

use serde_json::Value;

/// `contracts/events/`, from this crate's own location.
#[must_use]
pub fn dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../contracts/events")
}

/// The published schema of `event_type` at `version`.
///
/// # Errors
/// A sentence naming the file, when it is missing or not JSON.
pub fn load(event_type: &str, version: u32) -> Result<Value, String> {
    let path = dir().join(format!("{event_type}.v{version}.schema.json"));
    let text =
        std::fs::read_to_string(&path).map_err(|error| format!("{}: {error}", path.display()))?;
    serde_json::from_str(&text).map_err(|error| format!("{}: {error}", path.display()))
}

/// Every problem `instance` has against `schema`; empty when it validates.
#[must_use]
pub fn validate(schema: &Value, instance: &Value, strict: bool) -> Vec<String> {
    let mut problems = Vec::new();
    check(schema, schema, instance, "", strict, &mut problems);
    problems
}

/// Keywords that describe and never constrain.
const ANNOTATIONS: &[&str] = &[
    "$schema",
    "$id",
    "$defs",
    "$comment",
    "title",
    "description",
    "examples",
    "deprecated",
];

fn check(
    root: &Value,
    node: &Value,
    instance: &Value,
    at: &str,
    strict: bool,
    problems: &mut Vec<String>,
) {
    let Some(keywords) = node.as_object() else {
        if node == &Value::Bool(false) {
            problems.push(format!("{at}: nothing is allowed here"));
        }
        return;
    };
    for (keyword, value) in keywords {
        if ANNOTATIONS.contains(&keyword.as_str()) {
            continue;
        }
        match keyword.as_str() {
            "$ref" => match resolve(root, value) {
                Some(target) => check(root, target, instance, at, strict, problems),
                None => problems.push(format!("{at}: unresolvable $ref {value}")),
            },
            "type" => check_type(value, instance, at, problems),
            "enum" => {
                let allowed = value.as_array().map(Vec::as_slice).unwrap_or_default();
                if !allowed.contains(instance) {
                    problems.push(format!("{at}: {instance} is not one of {value}"));
                }
            }
            "const" => {
                if value != instance {
                    problems.push(format!("{at}: {instance} is not {value}"));
                }
            }
            "properties" | "minimum" | "maximum" | "minLength" | "maxLength" | "format"
            | "minItems" | "uniqueItems" => {
                check_value(root, keyword, value, instance, at, strict, problems);
            }
            "if" => check_condition(root, keywords, value, instance, at, problems),
            "then" | "else" => {
                if !keywords.contains_key("if") {
                    problems.push(format!("{at}: `{keyword}` without an `if`"));
                }
            }
            "required" => {
                if let Some(object) = instance.as_object() {
                    for name in value.as_array().map(Vec::as_slice).unwrap_or_default() {
                        let name = name.as_str().unwrap_or_default();
                        if !object.contains_key(name) {
                            problems.push(format!("{at}: missing required field `{name}`"));
                        }
                    }
                }
            }
            "additionalProperties" => {
                if value == &Value::Bool(false) {
                    undeclared(node, instance, at, problems);
                } else if value != &Value::Bool(true) {
                    problems.push(format!("{at}: additionalProperties other than a boolean"));
                }
            }
            "items" => {
                if let Some(items) = instance.as_array() {
                    for (index, item) in items.iter().enumerate() {
                        check(
                            root,
                            value,
                            item,
                            &format!("{at}[{index}]"),
                            strict,
                            problems,
                        );
                    }
                }
            }
            other => problems.push(format!(
                "{at}: the schema uses `{other}`, which this validator does not implement — \
                 implement it here before a schema relies on it"
            )),
        }
    }
    if strict && keywords.contains_key("properties") {
        undeclared(node, instance, at, problems);
    }
}

/// The keywords whose check reads the instance's own value.
fn check_value(
    root: &Value,
    keyword: &str,
    value: &Value,
    instance: &Value,
    at: &str,
    strict: bool,
    problems: &mut Vec<String>,
) {
    match keyword {
        "properties" => {
            if let (Some(declared), Some(object)) = (value.as_object(), instance.as_object()) {
                for (name, rule) in declared {
                    if let Some(field) = object.get(name) {
                        check(root, rule, field, &format!("{at}/{name}"), strict, problems);
                    }
                }
            }
        }
        "minimum" => {
            if let (Some(floor), Some(number)) = (value.as_f64(), instance.as_f64())
                && number < floor
            {
                problems.push(format!("{at}: {number} is below {floor}"));
            }
        }
        "maximum" => {
            if let (Some(ceiling), Some(number)) = (value.as_f64(), instance.as_f64())
                && number > ceiling
            {
                problems.push(format!("{at}: {number} is above {ceiling}"));
            }
        }
        "minLength" | "maxLength" => {
            if let (Some(bound), Some(text)) = (value.as_u64(), instance.as_str()) {
                let length = u64::try_from(text.chars().count()).unwrap_or(u64::MAX);
                let bad = if keyword == "minLength" {
                    length < bound
                } else {
                    length > bound
                };
                if bad {
                    problems.push(format!("{at}: `{text}` breaks {keyword} {bound}"));
                }
            }
        }
        "format" => {
            if let Some(text) = instance.as_str() {
                check_format(value.as_str().unwrap_or_default(), text, at, problems);
            }
        }
        "minItems" => {
            if let (Some(bound), Some(items)) = (value.as_u64(), instance.as_array()) {
                let length = u64::try_from(items.len()).unwrap_or(u64::MAX);
                if length < bound {
                    problems.push(format!("{at}: {length} items breaks minItems {bound}"));
                }
            }
        }
        "uniqueItems" => {
            if value == &Value::Bool(true)
                && let Some(items) = instance.as_array()
            {
                for (index, item) in items.iter().enumerate() {
                    if items[..index].contains(item) {
                        problems.push(format!("{at}[{index}]: {item} repeats an earlier item"));
                    }
                }
            }
        }
        _ => {}
    }
}

/// `if` / `then` / `else`: the branch the condition chooses, applied open (see the module's
/// "Conditions").
fn check_condition(
    root: &Value,
    keywords: &serde_json::Map<String, Value>,
    condition: &Value,
    instance: &Value,
    at: &str,
    problems: &mut Vec<String>,
) {
    let mut trial = Vec::new();
    check(root, condition, instance, at, false, &mut trial);
    // A condition this validator cannot read is a refusal, not a false condition.
    problems.extend(
        trial
            .iter()
            .filter(|problem| problem.contains("does not implement"))
            .cloned(),
    );
    let branch = if trial.is_empty() {
        keywords.get("then")
    } else {
        keywords.get("else")
    };
    if let Some(branch) = branch {
        check(root, branch, instance, at, false, problems);
    }
}

fn check_format(format: &str, text: &str, at: &str, problems: &mut Vec<String>) {
    let ok = match format {
        "date-time" => {
            time::OffsetDateTime::parse(text, &time::format_description::well_known::Rfc3339)
                .is_ok()
        }
        "date" => time::Date::parse(
            text,
            &time::macros::format_description!("[year]-[month]-[day]"),
        )
        .is_ok(),
        other => {
            problems.push(format!("{at}: format `{other}` is not implemented here"));
            return;
        }
    };
    if !ok {
        problems.push(format!("{at}: `{text}` is not a {format}"));
    }
}

fn undeclared(node: &Value, instance: &Value, at: &str, problems: &mut Vec<String>) {
    let declared = node.get("properties").and_then(Value::as_object);
    if let Some(object) = instance.as_object() {
        for name in object.keys() {
            if !declared.is_some_and(|declared| declared.contains_key(name)) {
                problems.push(format!(
                    "{at}: field `{name}` is not declared by the schema"
                ));
            }
        }
    }
}

fn check_type(value: &Value, instance: &Value, at: &str, problems: &mut Vec<String>) {
    let names: Vec<&str> = match value {
        Value::String(name) => vec![name.as_str()],
        Value::Array(names) => names.iter().filter_map(Value::as_str).collect(),
        _ => Vec::new(),
    };
    let matches = names.iter().any(|name| match *name {
        "null" => instance.is_null(),
        "boolean" => instance.is_boolean(),
        "string" => instance.is_string(),
        "object" => instance.is_object(),
        "array" => instance.is_array(),
        "number" => instance.is_number(),
        "integer" => instance.is_i64() || instance.is_u64(),
        _ => false,
    });
    if !matches {
        problems.push(format!("{at}: {instance} is not of type {value}"));
    }
}

/// A local reference (`#/$defs/window`), the only kind the schemas use.
fn resolve<'a>(root: &'a Value, reference: &Value) -> Option<&'a Value> {
    let pointer = reference.as_str()?.strip_prefix('#')?;
    root.pointer(pointer)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::validate;

    fn schema() -> serde_json::Value {
        json!({
            "type": "object",
            "required": ["at", "kind"],
            "properties": {
                "at": { "$ref": "#/$defs/datetime" },
                "kind": { "enum": ["human", "agent", null] },
                "n": { "type": ["integer", "null"], "minimum": 0, "maximum": 365 },
            },
            "$defs": { "datetime": { "type": "string", "format": "date-time" } },
        })
    }

    #[test]
    fn a_good_instance_passes_and_each_broken_rule_is_named() {
        let schema = schema();
        assert!(
            validate(
                &schema,
                &json!({"at": "2026-10-30T12:00:00Z", "kind": null}),
                true
            )
            .is_empty()
        );
        // The controls, one per rule: each must fail, or the pass above proves nothing.
        assert!(!validate(&schema, &json!({"kind": "human"}), true).is_empty());
        assert!(!validate(&schema, &json!({"at": "yesterday", "kind": "human"}), true).is_empty());
        assert!(
            !validate(
                &schema,
                &json!({"at": "2026-10-30T12:00:00Z", "kind": "robot"}),
                true
            )
            .is_empty()
        );
        assert!(
            !validate(
                &schema,
                &json!({"at": "2026-10-30T12:00:00Z", "kind": "agent", "n": -1}),
                true
            )
            .is_empty()
        );
        assert!(
            !validate(
                &schema,
                &json!({"at": "2026-10-30T12:00:00Z", "kind": "agent", "n": 1.5}),
                true
            )
            .is_empty()
        );
        let days = |n: u32| json!({"at": "2026-10-30T12:00:00Z", "kind": "agent", "n": n});
        assert!(validate(&schema, &days(365), true).is_empty());
        assert!(!validate(&schema, &days(366), true).is_empty());
    }

    #[test]
    fn strict_mode_refuses_an_undeclared_field_and_open_mode_does_not() {
        let schema = schema();
        let grown =
            json!({"at": "2026-10-30T12:00:00Z", "kind": "agent", "buyer_email": "a@b.test"});
        assert!(validate(&schema, &grown, false).is_empty());
        let strict = validate(&schema, &grown, true);
        assert!(
            strict.iter().any(|problem| problem.contains("buyer_email")),
            "{strict:?}"
        );
    }

    /// The keywords the refund, listing and payout schemas use to say a
    /// list is not empty, has no repeats, and that fields are null together.
    #[test]
    fn lists_and_conditions_are_held_and_each_broken_rule_is_named() {
        let list = json!({ "type": "array", "minItems": 1, "uniqueItems": true });
        assert!(validate(&list, &json!(["floor", "paused"]), true).is_empty());
        assert!(!validate(&list, &json!([]), true).is_empty());
        assert!(!validate(&list, &json!(["floor", "floor"]), true).is_empty());

        let together = json!({
            "type": "object",
            "properties": {
                "slot_id": { "type": ["string", "null"] },
                "sale": { "type": ["string", "null"] },
            },
            "if": { "properties": { "slot_id": { "type": "null" } } },
            "then": { "properties": { "sale": { "type": "null" } } },
            "else": { "properties": { "sale": { "type": "string" } } },
        });
        // Both shapes the rule allows, in strict mode: the branches declare nothing of their own.
        assert!(validate(&together, &json!({"slot_id": null, "sale": null}), true).is_empty());
        assert!(validate(&together, &json!({"slot_id": "s", "sale": "c"}), true).is_empty());
        // The controls: either field without the other.
        assert!(!validate(&together, &json!({"slot_id": null, "sale": "c"}), true).is_empty());
        assert!(!validate(&together, &json!({"slot_id": "s", "sale": null}), true).is_empty());

        // A branch with no condition is a broken schema, and a condition it cannot read is refused
        // rather than read as false.
        assert!(!validate(&json!({ "then": {} }), &json!({}), false).is_empty());
        let unreadable = json!({ "if": { "oneOf": [{}] }, "else": {} });
        assert!(!validate(&unreadable, &json!({}), false).is_empty());
    }

    #[test]
    fn a_keyword_it_does_not_implement_is_refused_rather_than_skipped() {
        let schema = json!({ "oneOf": [{ "type": "string" }] });
        assert!(!validate(&schema, &json!("x"), false).is_empty());
    }
}
