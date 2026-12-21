//! Per-turn structured replies. Reject malformed candidates before streaming or saving them.
use crate::tools::schema;
use serde_json::{Value, json};
use waja_ai::Message;
use waja_core::{App, config};
use waja_util::{Error, Result};

tokio::task_local! {pub(super) static FORMAT: Value;}

pub(super) struct Format {
    schema: Value,
    validator: jsonschema::Validator,
    retries: u64,
    failure: String,
}
impl Format {
    pub(super) fn current(app: &App) -> Result<Option<Self>> {
        let cfg = config::load(app)?;
        let Some(v) = FORMAT
            .try_with(Clone::clone)
            .ok()
            .or_else(|| cfg.get("output_format").cloned())
        else {
            return Ok(None);
        };
        if v["type"] == "text" {
            return Ok(None);
        }
        if v["type"] != "json_schema" || v.get("schema").is_none() {
            return Err(Error::Runtime(
                "Expected a json_schema output format with schema".into(),
            ));
        }
        let retries = v
            .get("retryCount")
            .map_or(Some(2), Value::as_u64)
            .filter(|n| *n <= 10)
            .ok_or_else(|| Error::Runtime("retryCount must be an integer from 0 to 10".into()))?;
        Ok(Some(Self {
            validator: schema::configured(&v["schema"], &v)?,
            schema: v["schema"].clone(),
            retries,
            failure: String::new(),
        }))
    }

    pub(super) fn prepare(&self, schemas: &mut Vec<Value>, guidance: &mut String) {
        let direct = self.schema["type"] == "object";
        let schema = if direct {
            self.schema.clone()
        } else {
            json!({"type":"object","properties":{"value":self.schema},"required":["value"],"additionalProperties":false})
        };
        schemas.push(json!({"type":"function","function":{"name":"StructuredOutput","description":"Submit the validated final answer. Call this alone after other work is complete.","parameters":schema}}));
        guidance.push_str("\nEnd this request with one StructuredOutput call. No surrounding prose. ");
        if !direct {
            guidance.push_str("Wrap the result in the value field. ");
        }
        guidance.push_str(&self.failure);
    }

    // A repair call receives only the error path, never the rejected value.
    pub(super) fn accept(&mut self, answer: &mut Message, calls: &mut Vec<Value>) -> Result<bool> {
        let submission = calls.iter().find(|c| c["function"]["name"] == "StructuredOutput");
        if !calls.is_empty() && submission.is_none() {
            answer.remove("content");
            return Ok(true);
        }
        let candidate = if let Some(c) = submission {
            let mut data = c["function"]["arguments"].clone();
            if let Some(raw) = data.as_str() {
                data = serde_json::from_str(raw).unwrap_or(Value::Null);
            }
            if calls.len() != 1 {
                None
            } else if self.schema["type"] == "object" {
                data.is_object().then_some(data)
            } else {
                data.get("value").cloned()
            }
        } else {
            answer
                .get("content")
                .and_then(Value::as_str)
                .and_then(|t| serde_json::from_str(t).ok())
        };
        let checked = candidate
            .ok_or_else(|| Error::Runtime("Submit exactly one JSON result".into()))
            .and_then(|v| {
                schema::validate(&self.validator, &v)?;
                Ok(v)
            });
        match checked {
            Ok(v) => {
                calls.clear();
                answer.remove("tool_calls");
                answer.insert("content".into(), v.to_string().into());
                Ok(true)
            }
            Err(e) if self.retries > 0 => {
                self.retries -= 1;
                self.failure = format!("Correct the previous result. {e}");
                Ok(false)
            }
            Err(e) => Err(Error::Runtime(format!("StructuredOutputError. {e}"))),
        }
    }
}
