//! Only a trusted host chooses this policy at process startup. No tool arguments
//! or saved conversation messages can grant the agent more permissions.
use serde_json::{Value, json};

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub enum PermissionMode {
    Manual,
    AcceptEdits,
    Plan,
    #[default]
    Auto,
    DontAsk,
    Bypass,
}

impl PermissionMode {
    pub const ALL: [Self; 6] = [
        Self::Manual,
        Self::AcceptEdits,
        Self::Plan,
        Self::Auto,
        Self::DontAsk,
        Self::Bypass,
    ];

    pub fn code(self) -> &'static str {
        match self {
            Self::Manual => "default",
            Self::AcceptEdits => "acceptEdits",
            Self::Plan => "plan",
            Self::Auto => "auto",
            Self::DontAsk => "dontAsk",
            Self::Bypass => "bypassPermissions",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        if name == "manual" {
            return Some(Self::Manual);
        }
        Self::ALL.into_iter().find(|mode| mode.code() == name)
    }

    /// Of two modes, the one that lets less happen unasked.
    pub fn stricter(self, other: Self) -> Self {
        let rank = |mode| match mode {
            Self::Bypass => 0,
            Self::Auto => 1,
            Self::AcceptEdits => 2,
            Self::Manual => 3,
            Self::DontAsk => 4,
            Self::Plan => 5,
        };
        if rank(other) > rank(self) { other } else { self }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    Allow,
    Ask,
    Deny,
}

impl Effect {
    fn name(self) -> &'static str {
        match self {
            Self::Allow => "allow",
            Self::Ask => "ask",
            Self::Deny => "deny",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShellRule {
    pub resource: String,
    pub effect: Effect,
}

impl ShellRule {
    fn read(value: &Value) -> Option<Self> {
        let resource = value["resource"].as_str()?;
        let effect = match value["effect"].as_str()? {
            "allow" => Effect::Allow,
            "ask" => Effect::Ask,
            "deny" => Effect::Deny,
            _ => return None,
        };
        let prefix = resource.strip_suffix(" *").unwrap_or(resource);
        if value["action"] != "shell"
            || prefix.trim().is_empty()
            || prefix.trim() != prefix
            || (resource != "*" && prefix.contains(['*', '?']))
        {
            return None;
        }
        Some(Self {
            resource: resource.to_owned(),
            effect,
        })
    }
}

#[derive(Default, Clone, Debug, PartialEq, Eq)]
pub struct Permissions {
    pub mode: PermissionMode,
    pub disable_auto: bool,
    pub disable_bypass: bool,
    pub deny_prompts: bool,
    /// Explicit host consent, separate from refusing unapproved calls without prompting.
    pub allow_all_commands: bool,
    pub directories: Vec<String>,
    /// Exact Bash(command) rules, without shell wildcards.
    pub allow: Vec<String>,
    pub rules: Vec<ShellRule>,
    pub always_ask: bool,
}

impl Permissions {
    pub fn can_allow_all_commands(&self) -> bool {
        !self.disable_bypass && !self.always_ask && !self.deny_prompts && self.rules.is_empty()
    }

    pub fn unrestricted(&self) -> bool {
        self.allow_all_commands
            && matches!(self.mode, PermissionMode::Auto | PermissionMode::Bypass)
            && self.enabled(self.mode)
            && self.can_allow_all_commands()
    }

    pub fn enabled(&self, mode: PermissionMode) -> bool {
        !matches!(mode, PermissionMode::Auto if self.disable_auto)
            && !matches!(mode, PermissionMode::Bypass if self.disable_bypass)
    }

    pub fn read(settings: &Value) -> Self {
        let p = &settings["permissions"];
        let list = |k: &str| {
            p[k].as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .map(str::to_owned)
                .collect()
        };
        let mut policy = Self {
            mode: match settings.get("defaultMode").or_else(|| p.get("defaultMode")) {
                None => PermissionMode::Auto,
                Some(v) => v
                    .as_str()
                    .and_then(PermissionMode::parse)
                    .unwrap_or(PermissionMode::Manual),
            },
            disable_auto: p["disableAutoMode"] == "disable",
            disable_bypass: p["disableBypassPermissionsMode"] == "disable",
            deny_prompts: p["denyInsteadOfPrompting"] == true,
            allow_all_commands: p["allowAllCommands"] == true,
            directories: list("additionalDirectories"),
            allow: list("allow"),
            always_ask: p["alwaysAsk"] == true,
            rules: match p.get("rules") {
                None => Vec::new(),
                // Never drop a malformed restriction while keeping a broad allow.
                Some(value) => value
                    .as_array()
                    .and_then(|rules| rules.iter().map(ShellRule::read).collect())
                    .unwrap_or_else(|| {
                        vec![ShellRule {
                            resource: "*".to_owned(),
                            effect: Effect::Deny,
                        }]
                    }),
            },
        };
        if !policy.enabled(policy.mode) {
            policy.mode = PermissionMode::Manual;
        }
        // Conflicting preferences must not leave a dormant grant that turns on later.
        if !policy.can_allow_all_commands() {
            policy.allow_all_commands = false;
        }
        policy
    }

    pub fn json(&self) -> Value {
        let mut p = json!({});
        if self.disable_auto {
            p["disableAutoMode"] = json!("disable");
        }
        if self.disable_bypass {
            p["disableBypassPermissionsMode"] = json!("disable");
        }
        if self.deny_prompts {
            p["denyInsteadOfPrompting"] = json!(true);
        }
        if self.allow_all_commands && self.can_allow_all_commands() {
            p["allowAllCommands"] = json!(true);
        }
        if !self.directories.is_empty() {
            p["additionalDirectories"] = json!(self.directories);
        }
        if self.always_ask {
            p["alwaysAsk"] = json!(true);
        }
        if !self.rules.is_empty() {
            p["rules"] = Value::Array(
                self.rules
                    .iter()
                    .map(|r| {
                        json!({
                            "action":"shell","resource":r.resource,"effect":r.effect.name()
                        })
                    })
                    .collect(),
            );
        }
        if !self.allow.is_empty() {
            p["allow"] = json!(self.allow);
        }
        json!({"defaultMode":self.mode.code(),"permissions":p})
    }

    pub fn argument(&self) -> String {
        if self
            == &(Self {
                mode: self.mode,
                ..Self::default()
            })
        {
            format!("approve={}", self.mode.code())
        } else {
            format!("permissions={}", self.json())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_commands_require_explicit_host_consent_and_a_compatible_mode() {
        for opt in [Value::Null, json!(false), json!("true"), json!(1)] {
            assert!(!Permissions::read(&json!({"permissions":{"allowAllCommands":opt}})).unrestricted());
        }
        for mode in PermissionMode::ALL {
            let p = Permissions::read(&json!({"defaultMode":mode.code(),"permissions":{"allowAllCommands":true}}));
            assert_eq!(
                p.unrestricted(),
                matches!(mode, PermissionMode::Auto | PermissionMode::Bypass)
            );
            assert_eq!(Permissions::read(&p.json()), p);
            assert_eq!(p.argument(), format!("permissions={}", p.json()));
        }
        for mut options in [
            json!({"disableBypassPermissionsMode":"disable"}),
            json!({"denyInsteadOfPrompting":true}),
            json!({"alwaysAsk":true}),
            json!({"rules":[{"action":"shell","resource":"*","effect":"deny"}]}),
            json!({"rules":"malformed"}),
        ] {
            options["allowAllCommands"] = json!(true);
            let p = Permissions::read(&json!({"permissions":options}));
            assert!(!p.can_allow_all_commands() && !p.allow_all_commands && !p.unrestricted());
            assert!(p.json()["permissions"].get("allowAllCommands").is_none());
        }
    }

    #[test]
    fn defaults_alias_and_restrictions_survive_restart() {
        assert_eq!(Permissions::read(&json!({})).mode, PermissionMode::Auto);
        assert_eq!(PermissionMode::parse("manual"), Some(PermissionMode::Manual));
        for mode in PermissionMode::ALL {
            let p = Permissions::read(&json!({"defaultMode":mode.code(),"permissions":{
                "disableAutoMode":"disable", "disableBypassPermissionsMode":"disable",
                "denyInsteadOfPrompting":true,"additionalDirectories":["/work"],"allow":["Bash(make check)"]}}));
            assert_eq!(p.mode, if p.enabled(mode) { mode } else { PermissionMode::Manual });
            assert!(p.deny_prompts);
            assert_eq!(Permissions::read(&p.json()), p);
        }
    }
}
