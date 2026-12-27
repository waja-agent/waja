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
    pub const ALL: [Self; 3] = [Self::Allow, Self::Ask, Self::Deny];

    pub fn name(self) -> &'static str {
        match self {
            Self::Allow => "allow",
            Self::Ask => "ask",
            Self::Deny => "deny",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|effect| effect.name() == name)
    }
}

/// What an [`ActionRule`] can be about, beside the tools of apps, `<server>_<tool>`.
const ACTIONS: [&str; 7] = ["shell", "read", "edit", "webfetch", "websearch", "skill", "subagent"];

/// One rule of a list in which the last match wins.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActionRule {
    /// One of the actions, the tool of an app, or a pattern.
    pub action: String,
    /// `*` stands for any text and `?` for one character.
    pub resource: String,
    pub effect: Effect,
}

impl ActionRule {
    /// `None` when it would not do what it says: an action that Waja does not have is no rule.
    pub fn read(value: &Value) -> Option<Self> {
        let (action, resource) = (value["action"].as_str()?, value["resource"].as_str()?);
        let effect = Effect::parse(value["effect"].as_str()?)?;
        let of_app = action.contains('_') && action != "external_directory";
        let known = ACTIONS.contains(&action) || of_app || action.contains(['*', '?']);
        let prefix = resource.strip_suffix(" *").unwrap_or(resource);
        if !known || action.contains(char::is_whitespace) || prefix.is_empty() || prefix.trim() != prefix {
            return None;
        }
        Some(Self {
            action: action.to_owned(),
            resource: resource.to_owned(),
            effect,
        })
    }

    pub fn json(&self) -> Value {
        json!({"action":self.action,"resource":self.resource,"effect":self.effect.name()})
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
    /// Rules as Claude Code writes them: `Bash(git push *)`. They are kept as they were written, also one that
    /// cannot be used, so that the user can be told of it.
    pub ask: Vec<String>,
    pub deny: Vec<String>,
    pub rules: Vec<ActionRule>,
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
        // Never drop a restriction that cannot be read: then everything is denied.
        let strict = |k: &str| {
            let Some(value) = p.get(k) else {
                return (Vec::new(), true);
            };
            let items = value.as_array().map_or(&[][..], Vec::as_slice);
            let texts: Vec<String> = items.iter().filter_map(Value::as_str).map(str::to_owned).collect();
            let whole = value.is_array() && texts.len() == items.len();
            (texts, whole)
        };
        let ((ask, ask_whole), (mut deny, deny_whole)) = (strict("ask"), strict("deny"));
        if !(ask_whole && deny_whole) {
            deny.push("*".to_owned());
        }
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
            ask,
            deny,
            always_ask: p["alwaysAsk"] == true,
            rules: match p.get("rules") {
                None => Vec::new(),
                // Never drop a malformed restriction while keeping a broad allow.
                Some(value) => value
                    .as_array()
                    .and_then(|rules| rules.iter().map(ActionRule::read).collect())
                    .unwrap_or_else(|| {
                        vec![ActionRule {
                            action: "shell".to_owned(),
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
            p["rules"] = self.rules.iter().map(ActionRule::json).collect();
        }
        if !self.allow.is_empty() {
            p["allow"] = json!(self.allow);
        }
        if !self.ask.is_empty() {
            p["ask"] = json!(self.ask);
        }
        if !self.deny.is_empty() {
            p["deny"] = json!(self.deny);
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

    #[test]
    fn ask_and_deny_are_kept_as_they_were_written() {
        let lists = json!({"ask":["Bash(git push *)"],"deny":["Bash(rm *)","Read(.env)","no rule at all",""]});
        let p = Permissions::read(&json!({"defaultMode":"plan","permissions":lists}));
        assert_eq!(p.ask, ["Bash(git push *)"]);
        assert_eq!(p.deny, ["Bash(rm *)", "Read(.env)", "no rule at all", ""]);
        assert_eq!(p.json(), json!({"defaultMode":"plan","permissions":lists}));
        assert_eq!(Permissions::read(&p.json()), p);
        assert_eq!(p.argument(), format!("permissions={}", p.json()));
        // they are looked at before each call, also in Full access
        assert!(p.can_allow_all_commands());
    }

    #[test]
    fn a_list_that_cannot_be_read_denies_everything() {
        for (settings, ask, deny) in [
            (json!({"deny":"Bash"}), vec![] as Vec<&str>, vec!["*"]),
            (json!({"deny":null}), vec![], vec!["*"]),
            (json!({"deny":["Bash(rm *)",5]}), vec![], vec!["Bash(rm *)", "*"]),
            (json!({"ask":{"Bash":true}}), vec![], vec!["*"]),
            (
                json!({"ask":["Edit",[]],"deny":["Read"]}),
                vec!["Edit"],
                vec!["Read", "*"],
            ),
            (json!({"ask":[],"deny":[]}), vec![], vec![]),
        ] {
            let p = Permissions::read(&json!({"permissions":settings}));
            assert_eq!(p.ask, ask, "{settings}");
            assert_eq!(p.deny, deny, "{settings}");
            assert_eq!(Permissions::read(&p.json()), p);
        }
    }

    #[test]
    fn rules_are_about_more_than_commands() {
        let rule = |action: &str, resource: &str| json!({"action":action,"resource":resource,"effect":"deny"});
        let read = |rule: &Value| Permissions::read(&json!({"permissions":{"rules":[rule]}}));
        for (action, resource) in [
            ("shell", "*"),
            ("shell", "git *"),
            ("shell", "git * --force"),
            ("shell", "rm -?f *"),
            ("read", "src/**"),
            ("edit", "*.lock"),
            ("webfetch", "*"),
            ("websearch", "*"),
            ("skill", "pdf"),
            ("subagent", "lead"),
            ("github_create_issue", "*"),
            ("github_*", "*"),
            ("*", "*"),
        ] {
            let p = read(&rule(action, resource));
            let kept = (p.rules[0].action.as_str(), p.rules[0].resource.as_str());
            assert_eq!(kept, (action, resource));
            assert_eq!(Permissions::read(&p.json()), p);
        }
        for bad in [
            rule("bash", "*"), // of an earlier opencode: it would do nothing here
            rule("external_directory", "*"),
            rule("", "*"),
            rule("shell read", "*"),
            rule("shell", ""),
            rule("shell", " *"),
            rule("shell", " git"),
            json!({"action":"shell","resource":"*","effect":"maybe"}),
            json!({"resource":"*","effect":"deny"}),
        ] {
            let p = read(&bad);
            let closed = (
                p.rules[0].action.as_str(),
                p.rules[0].resource.as_str(),
                p.rules[0].effect,
            );
            assert_eq!((p.rules.len(), closed), (1, ("shell", "*", Effect::Deny)), "{bad}");
        }
    }
}
