//! The registration order of the program.

#[test]
fn the_registration_order_is_pinned() {
    let modules: Vec<&str> = waja_ext::MODULES.iter().map(|module| module.id).collect();
    assert_eq!(
        modules,
        [
            "context",
            "agents",
            "skills",
            "header",
            "input",
            "commands",
            "chat",
            "tooltext",
            "llm",
            "session",
            "tools",
            "gate",
            "agent",
            "progress",
            "terminal",
            "statusline",
            "background",
            "schedule",
            "cwd",
            "model",
            "steer",
            "today",
            "trust",
        ]
    );
    let plugins: Vec<&str> = waja_plugins::PLUGINS.iter().map(|plugin| plugin.id).collect();
    assert_eq!(
        plugins,
        [
            "waja/anthropic",
            "waja/gemini",
            "waja/chatgpt",
            "waja/pipe",
            "waja/front",
            "waja/app",
            "waja/keeper",
            "waja/claude"
        ]
    );
}
