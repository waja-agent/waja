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
}

#[derive(Default, Clone, Debug, PartialEq, Eq)]
pub struct Permissions {
    pub mode: PermissionMode,
    pub disable_auto: bool,
    pub disable_bypass: bool,
    pub deny_prompts: bool,
    pub directories: Vec<String>,
    /// Exact Bash(command) rules, without shell wildcards.
    pub allow: Vec<String>,
}

impl Permissions {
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
            directories: list("additionalDirectories"),
            allow: list("allow"),
        };
        if !policy.enabled(policy.mode) {
            policy.mode = PermissionMode::Manual;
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
        if !self.directories.is_empty() {
            p["additionalDirectories"] = json!(self.directories);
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
