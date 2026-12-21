//! Model-specific guidance is projected at request time. A saved chat can switch
//! models (including per-message overrides) without carrying the old profile.
use std::sync::LazyLock;

use regex_lite::Regex;
use serde_json::Value;
use waja_core::{App, assets, config};
use waja_util::{Error, Result};

use super::section;

fn agilis(provider: &str, model: &str) -> bool {
    provider.eq_ignore_ascii_case("litellm") && model.eq_ignore_ascii_case("agilis-1")
}

fn automatic(provider: &str, model: &str) -> Option<&'static str> {
    let id = model.to_ascii_lowercase();
    if agilis(provider, model) {
        return Some("qwen");
    }
    if id.contains("gpt-astra-latest") {
        return Some("gpt-astra-6.3");
    }
    if [
        "gpt-6.2",
        "gpt-6-2",
        "gpt-62",
        "gpt-latest",
        "gpt-sol-latest",
        "gpt-terra-latest",
    ]
    .iter()
    .any(|s| id.contains(s))
    {
        return Some("gpt-6.2");
    }
    if id.contains("gpt") {
        if !id.contains("astra") {
            return Some("gpt");
        }
        static ASTRA: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"gpt-([0-9])(?:[.-]?([0-9]+))?-astra\b").unwrap());
        let newer = ASTRA.captures(&id).is_some_and(|caps| {
            let minor = caps
                .get(2)
                .and_then(|m| m.as_str().parse::<u32>().ok())
                .unwrap_or_default();
            &caps[1] > "6" || (&caps[1] == "6" && minor >= 3)
        });
        return Some(if newer { "gpt-astra-6.3" } else { "gpt-astra" });
    }
    let short = id.rsplit('/').next().unwrap_or(&id);
    if id.contains("claude") {
        Some("anthropic")
    } else if id.contains("trinity") {
        Some("trinity")
    } else if id.contains("muse-ember") {
        Some("meta-ember")
    } else if id.contains("muse") {
        Some("meta")
    } else if id.contains("qwen") {
        Some("qwen")
    } else if id.contains("kimi") || provider == "kimi" || (provider == "moonshot" && short.starts_with("k3")) {
        Some("kimi")
    } else if id.contains("gemini") {
        Some("gemini")
    } else if matches!(provider, "ollama" | "lmstudio" | "llamacpp" | "vllm" | "local") {
        Some("local")
    } else {
        None
    }
}

pub(super) fn guidance(app: &App, provider: &str, model: &str, tools: &[Value]) -> Result<String> {
    let settings = config::load(app)?;
    let profiles = settings.get("model_profiles");
    let selected = profiles
        .and_then(|p| p.get(format!("{provider}/{model}")).or_else(|| p.get(model)))
        .and_then(Value::as_str);
    let profile = match selected {
        Some("none") => None,
        Some(name) => Some(name),
        None => automatic(provider, model),
    };
    let Some(name) = profile else { return Ok(String::new()) };
    let path = format!("models/{name}");
    let file = format!("prompts/{path}.md");
    if !assets::FILES.iter().any(|(asset, _)| *asset == file) {
        return Err(Error::Runtime(format!("Unknown model profile: {name}")));
    }

    // A custom system prompt opts out of automatic tuning. An explicit mapping
    // can opt it back in. Never replace a permission or project section.
    if selected.is_none() && config::prompt(app, "system")? != assets::SYSTEM.trim() {
        return Ok(String::new());
    }
    let mut text = config::prompt(app, &path)?;
    if name == "qwen" && agilis(provider, model) {
        text.push_str("\nFor agilis-1 (Qwen4 via LiteLLM), use native function calls with one JSON object per call. Keep reasoning private. Wait for tool results before reporting success.");
    }
    if name == "meta-ember" {
        text.push_str("\n\n");
        text.push_str(&config::prompt(app, "models/meta")?);
    }
    let has = |name: &str| tools.iter().any(|t| t["function"]["name"] == name);
    if has("terminal") {
        text.push_str(
            "\nRun independent terminal calls in distinct sessions. Check each result before dependent work.",
        );
    }
    if has("delegate") || has("delegate_many") {
        text.push_str(
            "\nDelegate scoped, independent tasks within the team budget. Check worker results before relying on them.",
        );
    }
    if has("ask_user") {
        text.push_str("\nUse ask_user for missing user decisions only. A reply never grants tool access.");
    }
    Ok(section("model_guidance", &text))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_routing_and_alias_precedence() {
        for (id, profile) in [
            ("gpt-5-codex", "gpt"),
            ("gpt-6.3-sol", "gpt"),
            ("gpt-latest", "gpt-6.2"),
            ("GPT-6.2-astra", "gpt-6.2"),
            ("gpt-62-sol", "gpt-6.2"),
            ("gpt-terra-latest", "gpt-6.2"),
            ("gpt-6.1-astra", "gpt-astra"),
            ("gpt-6-astra", "gpt-astra"),
            ("openai/gpt-6-3-astra-fast", "gpt-astra-6.3"),
            ("gateway-gpt-63-astra", "gpt-astra-6.3"),
            ("gpt-astra-latest", "gpt-astra-6.3"),
            ("gpt-7-astra", "gpt-astra-6.3"),
            ("Claude-Sonnet", "anthropic"),
            ("muse-ember-1", "meta-ember"),
            ("muse-spark", "meta"),
            ("kimi-k2", "kimi"),
            ("trinity", "trinity"),
            ("gemini-pro", "gemini"),
            ("qwen-kimiko", "qwen"),
        ] {
            assert_eq!(automatic("test", id), Some(profile), "{id}");
        }
        assert_eq!(automatic("moonshot", "k3.1-pro"), Some("kimi"));
        assert_eq!(automatic("ollama", "my-model"), Some("local"));
        assert_eq!(automatic("test", "unknown"), None);
        assert_eq!(automatic("LiteLLM", "agilis-1"), Some("qwen"));
        assert_eq!(automatic("other", "agilis-1"), None);
    }
}
