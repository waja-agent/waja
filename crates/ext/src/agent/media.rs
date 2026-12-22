//! Transform a provider projection only. Unknown capabilities preserve existing behavior.
use crate::llm::discovery::Capabilities;
use serde_json::{Value, json};
use waja_ai::Message;

pub(super) fn filter(rows: &mut [Message], caps: &Capabilities) -> usize {
    let mut omitted = 0;
    for row in rows {
        let Some(Value::Array(parts)) = row.get_mut("content") else {
            continue;
        };
        for part in parts {
            let mime = part["mime_type"]
                .as_str()
                .or_else(|| part["mimeType"].as_str())
                .or_else(|| part["file"]["mime_type"].as_str())
                .unwrap_or_default();
            let (kind, ok) = match part["type"].as_str().unwrap_or_default() {
                "image" | "image_url" | "input_image" => ("image", caps.vision),
                "audio" | "input_audio" => ("audio", caps.audio),
                "video" | "video_url" | "input_video" => ("video", caps.video),
                "file" | "input_file"
                    if mime
                        .split(';')
                        .next()
                        .is_some_and(|m| m.trim().eq_ignore_ascii_case("application/pdf"))
                        || part["file"]["file_data"]
                            .as_str()
                            .is_some_and(|v| v.starts_with("data:application/pdf;"))
                        || part["file"]["filename"]
                            .as_str()
                            .is_some_and(|n| n.to_ascii_lowercase().ends_with(".pdf")) =>
                {
                    ("PDF", caps.pdf)
                }
                _ => continue,
            };
            if ok == Some(false) {
                omitted += 1;
                *part = json!({"type":"text","text":format!("[Waja: {kind} attachment omitted because this model does not support it. Do not infer its contents.]")});
            }
        }
    }
    omitted
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn switching_models_preserves_original_media() {
        let saved = vec![super::super::message(
            "user",
            json!([{"type":"text","text":"ok"},{"type":"image_url","image_url":{"url":"private-pixels"}},{"type":"file","file":{"filename":"notes.PDF"}}]),
        )];
        let mut projected = saved.clone();
        let mut caps = Capabilities::default();
        caps.vision = Some(false);
        caps.pdf = Some(false);
        assert_eq!(filter(&mut projected, &caps), 2);
        assert!(!projected[0]["content"].to_string().contains("private-pixels"));
        caps.vision = Some(true);
        let mut next = saved.clone();
        assert_eq!(filter(&mut next, &caps), 1);
        assert_eq!(next[0]["content"][1], saved[0]["content"][1]);
    }
}
