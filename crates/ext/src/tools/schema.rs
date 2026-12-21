//! Offline JSON Schema. No network or file resolver is linked into the validator.
use jsonschema::{PatternOptions, Validator};
use serde_json::Value;
use waja_util::{Error, Result};

struct Bundled(Value);

impl jsonschema::Retrieve for Bundled {
    fn retrieve(
        &self,
        uri: &jsonschema::Uri<String>,
    ) -> std::result::Result<Value, Box<dyn std::error::Error + Send + Sync>> {
        self.0
            .get(uri.as_str())
            .cloned()
            .ok_or_else(|| "Reference not bundled".into())
    }
}

pub(crate) fn compile(schema: &Value) -> Result<Validator> {
    configured(schema, &Value::Null)
}

pub(crate) fn configured(schema: &Value, options: &Value) -> Result<Validator> {
    if schema.to_string().len() > 256 * 1024 {
        return Err(Error::Runtime("JSON schema exceeds 256 KiB".into()));
    }
    let mut builder = jsonschema::options();
    // A document's own meta-schema can select a different vocabulary from
    // its parent draft. A default dialect must not override that choice.
    if let Some(version) = options.get("schemaDraft")
        && schema.get("$schema").is_none()
    {
        use jsonschema::Draft;
        builder = builder.with_draft(match version.as_str() {
            Some("4" | "draft-04") => Draft::Draft4,
            Some("6" | "draft-06") => Draft::Draft6,
            Some("7" | "draft-07") => Draft::Draft7,
            Some("2019" | "2019-09") => Draft::Draft201909,
            Some("2020" | "2020-12") => Draft::Draft202012,
            _ => return Err(Error::Runtime("Unknown schemaDraft".into())),
        });
    }
    if let Some(flag) = options.get("validateFormats") {
        builder = builder.should_validate_formats(
            flag.as_bool()
                .ok_or_else(|| Error::Runtime("Expected boolean validateFormats".into()))?,
        );
    }
    if let Some(resources) = options.get("externalSchemas") {
        if !resources.is_object() || resources.to_string().len() > 1024 * 1024 {
            return Err(Error::Runtime("Expected a map of schema URIs up to 1 MiB".into()));
        }
        builder = builder.with_retriever(Bundled(resources.clone()));
    }
    builder
        .with_pattern_options(
            PatternOptions::fancy_regex()
                .backtrack_limit(100_000)
                .size_limit(2_000_000),
        )
        .build(schema)
        .map_err(|e| {
            Error::Runtime(format!(
                "Invalid JSON schema at {}. Use bundled references.",
                e.instance_path()
            ))
        })
}

pub(crate) fn validate(rule: &Validator, value: &Value) -> Result<()> {
    // Don't include the rejected value in the diagnostic. It can contain a private tool result.
    rule.validate(value).map_err(|e| {
        Error::Runtime(format!(
            "Result violates JSON schema at {} (rule {})",
            e.instance_path(),
            e.schema_path()
        ))
    })
}

pub(super) fn check(schema: &Value, value: Option<&Value>) -> Result<()> {
    let validator = compile(schema)?;
    if let Some(value) = value {
        validate(&validator, value)?;
    }
    Ok(())
}
