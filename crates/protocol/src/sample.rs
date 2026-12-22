//! Display-only accounting for a single model response. Never store prompts,
//! arguments, credentials or provider-specific bodies in the transcript.
use serde_json::{Value, json};
use std::collections::BTreeMap;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Sample {
    pub provider: String,
    pub model: String,
    pub effort: String,
    pub kind: String,
    pub ms: u64,
    pub decode_ms: u64,
    pub input: Option<u64>,
    pub output: Option<u64>,
    pub cached: Option<u64>,
    pub reasoning: Option<u64>,
    pub parts: BTreeMap<String, u64>,
    pub tools: Vec<String>,
    pub worker: Option<u64>,
    pub parent: Option<u64>,
    pub role: String,
    pub depth: u64,
}

impl Sample {
    pub fn value(&self) -> Value {
        let mut v = json!({"provider":self.provider,"model":self.model,"effort":self.effort,
        "kind":self.kind,"ms":self.ms,"decode_ms":self.decode_ms,
        "parts":self.parts,"tools":self.tools,"depth":self.depth,"role":self.role});
        for (key, n) in [
            ("input", self.input),
            ("output", self.output),
            ("cached", self.cached),
            ("reasoning", self.reasoning),
            ("worker", self.worker),
            ("parent", self.parent),
        ] {
            if let Some(n) = n {
                v[key] = n.into();
            }
        }
        v
    }
    pub fn read(v: &Value) -> Option<Self> {
        let kind = v["kind"].as_str()?;
        if !matches!(kind, "chat" | "review" | "approval" | "compaction" | "warming") {
            return None;
        }
        let input = v["input"].as_u64();
        let output = v["output"].as_u64();
        Some(Self {
            provider: v["provider"].as_str()?.into(),
            model: v["model"].as_str()?.into(),
            effort: v["effort"].as_str().unwrap_or_default().into(),
            kind: kind.into(),
            ms: v["ms"].as_u64()?,
            decode_ms: v["decode_ms"].as_u64()?,
            input,
            output,
            cached: v["cached"].as_u64().zip(input).map(|(n, i)| n.min(i)),
            reasoning: v["reasoning"].as_u64().zip(output).map(|(n, o)| n.min(o)),
            parts: counts(&v["parts"]),
            tools: v["tools"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|t| t.as_str().map(String::from))
                .collect(),
            worker: v["worker"].as_u64(),
            parent: v["parent"].as_u64(),
            role: v["role"].as_str().unwrap_or_default().into(),
            depth: v["depth"].as_u64().unwrap_or_default(),
        })
    }
    pub fn history(v: &Value) -> Vec<Self> {
        v.as_array().into_iter().flatten().filter_map(Self::read).collect()
    }
}
pub(crate) fn counts(v: &Value) -> BTreeMap<String, u64> {
    v.as_object()
        .into_iter()
        .flatten()
        .filter_map(|(k, n)| Some((k.clone(), n.as_u64().filter(|n| *n > 0)?)))
        .collect()
}

#[cfg(test)]
mod tests {
    use crate::{decode_query, encode_query};
    #[test]
    fn replay_usage_and_keep_old_model_lists_readable() {
        for raw in [
            r#"{"models":["abc"]}"#,
            r#"{"models":["abc"],"windows":{"abc":524288}}"#,
            r#"{"chat":{"id":"c","title":"t","cwd":"d","items":[{"assistant":{"text":"ok","worked_ms":3200,"samples":[{"provider":"p","model":"abc","kind":"chat","input":888,"cached":700,"ms":440,"decode_ms":220,"tools":["terminal"],"worker":3,"parent":2,"role":"dev","depth":2}]}}]}}"#,
        ] {
            let query = decode_query(raw).unwrap();
            let encoded = encode_query(&query);
            assert_eq!(decode_query(&encoded).unwrap(), query);
            if raw.contains("samples") {
                assert!(encoded.contains(r#""cached":700"#));
            }
            if raw.contains("windows") {
                assert!(encoded.contains("524288"));
            }
        }
    }
}
