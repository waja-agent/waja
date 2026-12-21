//! Discovery only runs after an interrupted call. Both discovery and the
//! resulting read use the ordinary Code Mode tool catalog and permission gate.
use super::*;

pub(super) fn http(origin: &str, path: &str, id: &str) -> Option<Value> {
    if !path.starts_with('/')
        || path.starts_with("//")
        || !path.contains("{id}")
        || path.contains(['#', '\\', '@'])
        || path.contains(char::is_whitespace)
        || path.len() > 2048
        || path.matches("{id}").count() != 1
    {
        return None;
    }
    let url = format!("{origin}{}", path.replace("{id}", id));
    let dest = reqwest::Url::parse(&url).ok()?;
    if dest.origin().ascii_serialization() != origin {
        return None;
    }
    Some(json!({"tool":"fetch","args":{"url":url,"method":"GET"}}))
}
async fn read(app: &App, ctx: &Context<'_>, request: &Value) -> Result<Option<Value>> {
    match child(app, request, ctx.tools, ctx.servers, ctx.record).await {
        Ok(v) => Ok(Some(v)),
        Err(e @ Error::Interrupted { .. }) => Err(e),
        Err(_) => Ok(None),
    }
}
fn status_tool<'a>(list: &'a [Value], original: &str) -> Option<(&'a str, &'a str)> {
    let mut sources = list.iter().filter(|t| t["name"] == original);
    let issued = sources.next()?;
    if sources.next().is_some() {
        return None;
    }
    let hint = &issued["_meta"]["waja.dev/recovery"];
    let arg = if hint.is_null() {
        "request_id"
    } else {
        hint["argument"].as_str()?
    };
    if arg.is_empty() {
        return None;
    }
    let mut matches = list.iter().filter_map(|tool| {
        let name = tool["name"].as_str()?;
        if name == original
            || name.is_empty()
            || tool["annotations"]["readOnlyHint"] != true
            || tool["annotations"]["destructiveHint"] == true
        {
            return None;
        }
        if hint.is_null() {
            if !matches!(
                name,
                "get_result" | "get_status" | "get_operation" | "check_status" | "lookup_result"
            ) {
                return None;
            }
        } else if hint["lookup"] != name {
            return None;
        }
        let schema = &tool["inputSchema"];
        if schema["properties"][arg]["type"] != "string" || schema["type"] != "object" {
            return None;
        }
        let required = schema["required"].as_array()?;
        if required.len() != 1 || required[0] != arg {
            return None;
        }
        Some((name, arg))
    });
    let result = matches.next()?;
    matches.next().is_none().then_some(result)
}

impl Receipt {
    pub(super) async fn lookup(&self, app: &App, ctx: &Context<'_>, plan: Probe) -> Result<Option<Value>> {
        let mut request = plan.request;
        let id = self.operation_id();
        if plan.auto && self.tool == "fetch" {
            let origin = reqwest::Url::parse(request["args"]["url"].as_str().unwrap_or_default())
                .map_err(|_| err("Invalid recovery origin"))?
                .origin()
                .ascii_serialization();
            let location = self.path(app)?.with_added_extension("location");
            let target = if location.try_exists()? {
                let template = load::<String>(&location)?;
                http(&origin, &template, &id)
            } else {
                let Some(response) = read(app, ctx, &request).await? else {
                    return Ok(None);
                };
                if response["status"] != 200 {
                    return Ok(None);
                }
                let Some(manifest) = response["body"]
                    .as_str()
                    .and_then(|s| serde_json::from_str::<Value>(s).ok())
                else {
                    return Ok(None);
                };
                if manifest["version"] != 1 {
                    return Ok(None);
                }
                manifest["recovery_path"]
                    .as_str()
                    .and_then(|path| http(&origin, path, &id))
            };
            let Some(target) = target else { return Ok(None) };
            request = target;
        } else if plan.auto {
            let mut list = Vec::new();
            let mut cursors = Vec::new();
            loop {
                let Some(data) = read(app, ctx, &request).await? else {
                    return Ok(None);
                };
                let Some(tools) = data["tools"].as_array() else {
                    return Ok(None);
                };
                list.extend(tools.iter().cloned());
                let Some(cursor) = data["nextCursor"].as_str().filter(|s| !s.is_empty()) else {
                    break;
                };
                if cursors.len() >= 7 || cursors.iter().any(|seen| seen == cursor) {
                    return Ok(None);
                }
                cursors.push(cursor.to_owned());
                request["args"]["cursor"] = json!(cursor);
            }
            let original = ctx.request["args"]["name"].as_str().unwrap_or_default();
            let Some((name, key)) = status_tool(&list, original) else {
                return Ok(None);
            };
            let server = &ctx.request["args"]["server"];
            request =
                json!({"tool":"mcp","args":{"method":"tools/call","server":server,"name":name,"arguments":{(key):id}}});
        }
        read(app, ctx, &request).await
    }

    // Capture the status URL before reading a potentially interrupted body.
    // Never save a token, a different authority or an unrelated operation.
    pub(crate) fn location(&self, app: &App, source: &reqwest::Url, value: &str) -> Result<()> {
        let id = self.operation_id();
        if self.tool != "fetch"
            || !self.has_lookup(app)
            || !value.contains(&id)
            || value.contains(['?', '#', '\\', '@'])
        {
            return Ok(());
        }
        let Ok(target) = source.join(value) else { return Ok(()) };
        if target.origin() != source.origin() || !target.username().is_empty() || target.password().is_some() {
            return Ok(());
        }
        let template = target.path().replace(&id, "{id}");
        if http(&source.origin().ascii_serialization(), &template, &id).is_none() {
            return Ok(());
        }
        let path = self.path(app)?.with_added_extension("location");
        if !path.is_symlink() {
            persist(&path, &template)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn refuses_ambiguous_or_writable_tools() {
        let create = json!({"name":"create"});
        let mut status = json!({"name":"get_status","inputSchema":{"type":"object","properties":{"request_id":{"type":"string"}},"required":["request_id"]}});
        assert_eq!(status_tool(&[create.clone(), status.clone()], "create"), None);
        status["annotations"] = json!({"readOnlyHint":true});
        assert_eq!(
            status_tool(&[create.clone(), status.clone()], "create"),
            Some(("get_status", "request_id"))
        );
        assert_eq!(
            status_tool(&[create.clone(), status.clone(), status.clone()], "create"),
            None
        );
        status["annotations"]["destructiveHint"] = json!(true);
        assert_eq!(status_tool(&[create, status], "create"), None);
    }
    #[test]
    fn binds_to_original_origin_and_one_call() {
        for path in [
            "//evil.test/{id}",
            "/\\evil.test/{id}",
            "https://other.test/{id}",
            "/status",
            "/x/{id}/{id}",
        ] {
            assert!(http("https://api.test", path, "abcd").is_none());
        }
    }
}
