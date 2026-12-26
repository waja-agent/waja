//! The files an installation is made of, embedded in the program.

use std::path::PathBuf;

use waja_util::Result;
use waja_util::id::random_hex;

use crate::App;
use crate::paths::root;

pub const SYSTEM: &str = include_str!("../../../assets/prompts/system.md");

/// Relative path (forward slashes) and content of every installed file.
pub const FILES: &[(&str, &str)] = &[
    ("config.json", include_str!("../../../assets/config.json")),
    ("prompts/system.md", SYSTEM),
    ("prompts/context.md", include_str!("../../../assets/prompts/context.md")),
    ("prompts/cwd.md", include_str!("../../../assets/prompts/cwd.md")),
    ("prompts/date.md", include_str!("../../../assets/prompts/date.md")),
    ("prompts/skills.md", include_str!("../../../assets/prompts/skills.md")),
    ("prompts/tools.md", include_str!("../../../assets/prompts/tools.md")),
    (
        "prompts/terminal.md",
        include_str!("../../../assets/prompts/terminal.md"),
    ),
    (
        "prompts/models/gpt.md",
        include_str!("../../../assets/prompts/models/gpt.md"),
    ),
    (
        "prompts/models/gpt-6.2.md",
        include_str!("../../../assets/prompts/models/gpt-6.2.md"),
    ),
    (
        "prompts/models/gpt-astra.md",
        include_str!("../../../assets/prompts/models/gpt-astra.md"),
    ),
    (
        "prompts/models/gpt-astra-6.3.md",
        include_str!("../../../assets/prompts/models/gpt-astra-6.3.md"),
    ),
    (
        "prompts/models/anthropic.md",
        include_str!("../../../assets/prompts/models/anthropic.md"),
    ),
    (
        "prompts/models/kimi.md",
        include_str!("../../../assets/prompts/models/kimi.md"),
    ),
    (
        "prompts/models/meta.md",
        include_str!("../../../assets/prompts/models/meta.md"),
    ),
    (
        "prompts/models/meta-ember.md",
        include_str!("../../../assets/prompts/models/meta-ember.md"),
    ),
    (
        "prompts/models/trinity.md",
        include_str!("../../../assets/prompts/models/trinity.md"),
    ),
    (
        "prompts/models/gemini.md",
        include_str!("../../../assets/prompts/models/gemini.md"),
    ),
    (
        "prompts/models/qwen.md",
        include_str!("../../../assets/prompts/models/qwen.md"),
    ),
    (
        "prompts/models/local.md",
        include_str!("../../../assets/prompts/models/local.md"),
    ),
    (
        "prompts/goal/kickoff.md",
        include_str!("../../../assets/prompts/goal/kickoff.md"),
    ),
    (
        "prompts/goal/reminder.md",
        include_str!("../../../assets/prompts/goal/reminder.md"),
    ),
    (
        "prompts/goal/continuation.md",
        include_str!("../../../assets/prompts/goal/continuation.md"),
    ),
    (
        "prompts/goal/judge.md",
        include_str!("../../../assets/prompts/goal/judge.md"),
    ),
    (
        "prompts/compaction.md",
        include_str!("../../../assets/prompts/compaction.md"),
    ),
    (
        "agents/analyst/agent.json",
        include_str!("../../../assets/agents/analyst/agent.json"),
    ),
    (
        "agents/analyst/AGENT.md",
        include_str!("../../../assets/agents/analyst/AGENT.md"),
    ),
    (
        "agents/lead/agent.json",
        include_str!("../../../assets/agents/lead/agent.json"),
    ),
    (
        "agents/lead/AGENT.md",
        include_str!("../../../assets/agents/lead/AGENT.md"),
    ),
    (
        "agents/reviewer/agent.json",
        include_str!("../../../assets/agents/reviewer/agent.json"),
    ),
    (
        "agents/reviewer/AGENT.md",
        include_str!("../../../assets/agents/reviewer/AGENT.md"),
    ),
    (
        "agents/developer/agent.json",
        include_str!("../../../assets/agents/developer/agent.json"),
    ),
    (
        "agents/developer/AGENT.md",
        include_str!("../../../assets/agents/developer/AGENT.md"),
    ),
    (
        "agents/researcher/agent.json",
        include_str!("../../../assets/agents/researcher/agent.json"),
    ),
    (
        "agents/researcher/AGENT.md",
        include_str!("../../../assets/agents/researcher/AGENT.md"),
    ),
    (
        "agents/designer/agent.json",
        include_str!("../../../assets/agents/designer/agent.json"),
    ),
    (
        "agents/designer/AGENT.md",
        include_str!("../../../assets/agents/designer/AGENT.md"),
    ),
];

/// What can be added to Waja, relative to `assets/library`. It is read from the program and never installed:
/// which tools of an app only read must not be up to a file that a model could change.
pub const LIBRARY: &[(&str, &str)] = &[
    ("index.json", include_str!("../../../assets/library/index.json")),
    (
        "agents/meeting-helper/AGENT.md",
        include_str!("../../../assets/library/agents/meeting-helper/AGENT.md"),
    ),
    (
        "agents/meeting-helper/agent.json",
        include_str!("../../../assets/library/agents/meeting-helper/agent.json"),
    ),
    (
        "agents/tester/AGENT.md",
        include_str!("../../../assets/library/agents/tester/AGENT.md"),
    ),
    (
        "agents/tester/agent.json",
        include_str!("../../../assets/library/agents/tester/agent.json"),
    ),
    (
        "agents/translator/AGENT.md",
        include_str!("../../../assets/library/agents/translator/AGENT.md"),
    ),
    (
        "agents/translator/agent.json",
        include_str!("../../../assets/library/agents/translator/agent.json"),
    ),
    (
        "skills/compare-sources/SKILL.md",
        include_str!("../../../assets/library/skills/compare-sources/SKILL.md"),
    ),
    (
        "skills/find-root-cause/SKILL.md",
        include_str!("../../../assets/library/skills/find-root-cause/SKILL.md"),
    ),
    (
        "skills/meeting-tasks/SKILL.md",
        include_str!("../../../assets/library/skills/meeting-tasks/SKILL.md"),
    ),
    (
        "skills/project-plan/SKILL.md",
        include_str!("../../../assets/library/skills/project-plan/SKILL.md"),
    ),
    (
        "skills/summarize-documents/SKILL.md",
        include_str!("../../../assets/library/skills/summarize-documents/SKILL.md"),
    ),
    (
        "skills/write-tests/SKILL.md",
        include_str!("../../../assets/library/skills/write-tests/SKILL.md"),
    ),
];

/// Makes the installation folder if it is missing and returns it. Nothing is written when it
/// exists. The files go to a hidden folder beside it first, so a reader never sees half of them.
pub fn materialize(app: &App) -> Result<PathBuf> {
    let target = root(app);
    if target.exists() {
        return Ok(target);
    }
    let parent = app.home().join("app");
    let temporary = parent.join(format!(".install-{}", random_hex(8)));
    let written = write_all(&temporary).and_then(|()| std::fs::rename(&temporary, &target));
    match written {
        Ok(()) => Ok(target),
        Err(_) if target.exists() => {
            let _ = std::fs::remove_dir_all(&temporary); // another process finished first
            Ok(target)
        }
        Err(error) => {
            let _ = std::fs::remove_dir_all(&temporary);
            Err(error.into())
        }
    }
}

fn write_all(folder: &std::path::Path) -> std::io::Result<()> {
    for (path, text) in FILES {
        let file = folder.join(path);
        if let Some(parent) = file.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(file, text)?;
    }
    Ok(())
}
