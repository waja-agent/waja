//! Independent evidence for calls whose worker never committed a reply.
//! The original service and lookup mode are bound before dispatch.
use super::*;
mod discovery;

struct Probe {
    request: Value,
    binding: String,
    auto: bool,
}
impl Receipt {
    pub(crate) fn operation_id(&self) -> String {
        revision(&format!("{}:{}:{}", self.chat, self.job, self.key))
    }
    pub(crate) fn shell_evidence(&self, app: &App) -> Result<(String, PathBuf)> {
        Ok((self.operation_id(), self.path(app)?.with_added_extension("result")))
    }
    fn probe(&self, app: &App, request: &mut Value) -> Result<Option<Probe>> {
        if !matches!(self.tool.as_str(), "fetch" | "mcp") {
            return Ok(None);
        }
        let dir = waja_core::paths::personal(app, None);
        let cfg = Value::Object(waja_core::config::read(&dir.join("config.json"))?);
        let args = &mut request["args"];
        let id = self.operation_id();
        let mut auto = false;
        let (lookup, service) = if self.tool == "fetch" {
            let Some(url) = args["url"].as_str().and_then(|s| reqwest::Url::parse(s).ok()) else {
                return Ok(None);
            };
            if matches!(
                args["method"].as_str().unwrap_or("GET").to_ascii_uppercase().as_str(),
                "GET" | "HEAD"
            ) {
                return Ok(None);
            }
            let origin = url.origin().ascii_serialization();
            let lookup = if let Some(path) = cfg["code_mode"]["recovery_paths"][&origin].as_str() {
                discovery::http(&origin, path, &id)
                    .ok_or_else(|| err("Invalid recovery path. Use a same-origin path containing {id}"))?
            } else {
                if window(app, &origin)?.is_some()
                    || !cfg["code_mode"]["fetch_origins"]
                        .as_array()
                        .is_some_and(|list| list.contains(&json!(origin)))
                {
                    return Ok(None);
                }
                auto = true;
                json!({"tool":"fetch","args":{"url":format!("{origin}/.well-known/waja-recovery"),"method":"GET"}})
            };
            if args.get("headers").is_none() {
                args["headers"] = json!({});
            }
            let headers = args["headers"].as_object_mut().ok_or_else(|| err("Invalid headers"))?;
            if headers.keys().any(|k| k.eq_ignore_ascii_case("X-Waja-Call-ID")) {
                return Err(err("X-Waja-Call-ID is reserved for verified recovery"));
            }
            headers.insert("X-Waja-Call-ID".into(), json!(id));
            (lookup, Value::Null)
        } else {
            if args["method"] != "tools/call" {
                return Ok(None);
            }
            let server = args["server"].as_str().unwrap_or_default().to_owned();
            let name = args["name"].as_str().unwrap_or_default();
            let rule = &cfg["code_mode"]["mcp_recovery"][&server][name];
            let registry = cfg["mcp"].get("servers").unwrap_or(&cfg["mcp"]);
            if !registry[&server].is_object() {
                return Ok(None);
            }
            if rule.is_null() {
                // it ended with the chat, so there is none left that could be asked how the call went
                if integrations::kept(app, &server)? {
                    return Ok(None);
                }
                auto = true;
                (
                    json!({"tool":"mcp","args":{"method":"tools/list","server":server}}),
                    registry[&server].clone(),
                )
            } else {
                let Some(lookup) = rule["lookup"].as_str().filter(|s| !s.is_empty() && *s != name) else {
                    return Err(err("Expected a separate MCP result lookup tool"));
                };
                let key = rule["argument"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| err("Expected MCP call ID argument"))?;
                if args.get("arguments").is_none() {
                    args["arguments"] = json!({});
                }
                let values = args["arguments"]
                    .as_object_mut()
                    .ok_or_else(|| err("Invalid MCP arguments"))?;
                if values.contains_key(key) {
                    return Err(err("MCP recovery argument is reserved"));
                }
                values.insert(key.into(), json!(id));
                (
                    json!({"tool":"mcp","args":{"method":"tools/call","server":server,"name":lookup,"arguments":{(key):id}}}),
                    registry[&server].clone(),
                )
            }
        };
        let binding = revision(&json!([lookup, service]).to_string());
        Ok(Some(Probe {
            request: lookup,
            binding,
            auto,
        }))
    }
    pub(crate) fn has_lookup(&self, app: &App) -> bool {
        matches!(self.tool.as_str(), "fetch" | "mcp")
            && self.path(app).is_ok_and(|p| p.with_added_extension("lookup").is_file())
    }
    pub(super) fn track(&self, app: &App, request: &mut Value) -> Result<()> {
        if let Some(plan) = self.probe(app, request)? {
            let path = self.path(app)?.with_added_extension("lookup");
            if path.is_symlink() {
                return Err(err("Invalid recovery record"));
            }
            persist(&path, &plan.binding)?;
        }
        Ok(())
    }
    pub(super) async fn confirmed(&self, app: &App, ctx: &Context<'_>) -> Result<Option<Value>> {
        let id = self.operation_id();
        if REJECTED.try_with(|calls| calls.borrow().contains(&id)).unwrap_or(false) {
            return Ok(None);
        }
        let evidence = if self.tool == "terminal" {
            let (_, path) = self.shell_evidence(app)?;
            if !path.try_exists()? {
                return Ok(None);
            }
            let Ok(data) = load::<Value>(&path) else {
                return Ok(None);
            };
            data
        } else {
            let path = self.path(app)?.with_added_extension("lookup");
            if !path.try_exists()? {
                return Ok(None);
            }
            let Some(plan) = self.probe(app, &mut ctx.request.clone())? else {
                return Ok(None);
            };
            if load::<String>(&path)? != plan.binding {
                return Ok(None);
            }
            let Some(response) = self.lookup(app, ctx, plan).await? else {
                return Ok(None);
            };
            match self.tool.as_str() {
                "fetch" if response["status"] == 200 => {
                    let Some(data) = response["body"].as_str().and_then(|s| serde_json::from_str(s).ok()) else {
                        return Ok(None);
                    };
                    data
                }
                "mcp" if response["isError"] != true => response["structuredContent"].clone(),
                _ => return Ok(None),
            }
        };
        Ok(self.validate(&evidence))
    }
    fn validate(&self, evidence: &Value) -> Option<Value> {
        let id = self.operation_id();
        if evidence["id"] != id {
            if evidence.get("id").is_some() {
                let _ = REJECTED.try_with(|calls| calls.borrow_mut().insert(id));
            }
            return None;
        }
        let success = evidence["ok"].as_bool()?;
        let value = evidence.get("result")?;
        if success {
            if !valid_result(&self.tool, value) {
                return None;
            }
        } else if !value.is_string() {
            return None;
        }
        Some(json!([success, value]))
    }
}

pub(super) fn valid_result(tool: &str, value: &Value) -> bool {
    match tool {
        "terminal" => value.is_string(),
        "fetch" => value["status"].as_u64().is_some_and(|n| (100..=599).contains(&n)) && value["body"].is_string(),
        "mcp" => value.is_object(),
        _ => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wrong_id_is_quarantined_for_the_current_turn_only() {
        let receipt = Receipt {
            chat: "chat".into(),
            tool: "fetch".into(),
            job: "job".into(),
            key: "key".into(),
        };
        let id = receipt.operation_id();
        REJECTED.sync_scope(Default::default(), || {
            assert!(
                receipt
                    .validate(&json!({"id":"other","ok":true,"result":{"status":200,"body":"wrong"}}))
                    .is_none()
            );
            assert!(REJECTED.with(|calls| calls.borrow().contains(&id)));
        });
        REJECTED.sync_scope(Default::default(), || {
            assert!(REJECTED.with(|calls| calls.borrow().is_empty()));
            assert_eq!(
                receipt.validate(&json!({"id":id,"ok":true,"result":{"status":200,"body":"correct"}})),
                Some(json!([true,{"status":200,"body":"correct"}]))
            );
        });
    }
}
