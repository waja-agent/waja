//! A narrow, read-only alternative to broad shell access for storage questions.
use super::{App, Error, Result, Setup, ToolResult, kernel, tools};
use serde_json::json;
use std::cell::RefCell;
use std::rc::Rc;
use tokio::sync::OnceCell;
use waja_util::disk::{self, Usage};

pub(super) const NAME: &str = "disk_usage";
pub(super) const GUIDE: &str = "For a machine-wide disk, storage or cleanup assessment, call disk_usage first and by itself. It reports free space and aggregate sizes for the startup data volume, including outside the project. Never scan home with shell globs or delete anything when asked only to inspect. In the answer, list categories for review, with a check to make before any cleanup. Never label a category safe to delete, guarantee space savings, or claim a file age, contents or rebuildability. The scan measures none of these. Explain any partial coverage.";

#[derive(Default)]
struct Inventory(RefCell<Rc<OnceCell<String>>>);

pub(super) fn setup(setup: &mut Setup) {
    setup.before(&kernel::MESSAGE, -2, |app, _| {
        app.state::<Inventory>().0.take();
        Ok(())
    });
    setup.after(&tools::LIST_TOOLS, 0, |app, call| {
        if call.error.is_none() && super::automatic_tools(app) {
            call.result.get_or_insert_with(Vec::new).push(tools::Tool {
                name: NAME.into(),
                description: "Read-only machine disk overview. Use for storage, free space and cleanup questions instead of shell df/du. Reports aggregate sizes by category. No paths, file contents or changes.".into(),
                parameters: json!({"type":"object","properties":{},"additionalProperties":false}),
                run: |app, args| Box::pin(async move {
                    if !args.is_empty() {
                        return Ok(ToolResult::blocked("disk_usage takes no paths, options or commands. Request aggregate sizes with no arguments."));
                    }
                    // Several parallel tool calls in a message share one inventory.
                    let inventory = app.state::<Inventory>().0.borrow().clone();
                    let text = inventory.get_or_try_init(|| measure(app)).await?;
                    Ok(ToolResult::text(text))
                }),
            });
        }
        Ok(())
    });
}

async fn measure(app: &App) -> Result<String> {
    let cancel = kernel::cancel(app);
    let usage = tokio::task::spawn_blocking(move || disk::usage(&cancel))
        .await
        .map_err(|_| Error::Runtime("Disk inventory stopped unexpectedly".into()))??;
    Ok(summary(usage))
}

fn summary(usage: Usage) -> String {
    let gib = |bytes: u64| bytes as f64 / 1_073_741_824.0;
    let mut capacity = format!(
        "Startup storage: {:.2} GiB available of {:.2} GiB total.",
        gib(usage.available),
        gib(usage.capacity)
    );
    if usage.capacity > 0 && usage.available <= usage.capacity {
        let percent = 100.0 * usage.available as f64 / usage.capacity as f64;
        capacity.push_str(&format!(
            " {percent:.1}% available, {:.1}% used or reserved. Use these percentages directly.",
            100.0 - percent
        ));
    }
    let mut lines = vec![
        capacity,
        "Accessible data by directory category (estimated allocated space, counts each file once):".into(),
    ];
    let mut categories = usage.categories.into_iter().collect::<Vec<_>>();
    categories.sort_by_key(|&(_, size)| std::cmp::Reverse(size));
    for (name, size) in categories {
        lines.push(format!("{name}: {:.2} GiB", gib(size)));
    }
    if usage.limited || usage.inaccessible != 0 {
        lines.push(format!(
            "Partial inventory: {} inaccessible entries. Scan limit reached: {}. Sizes may be underestimates.",
            usage.inaccessible, usage.limited
        ));
    }
    lines.push("Excludes links and separate mounts. No file contents read or files changed.".into());
    lines.push("Review candidates only. These are directory-name hints, not verified contents, ages, backups or recoverable space. No category is confirmed safe to delete, including caches and build directories. Check each project or app before cleanup.".into());
    lines.join("\n")
}

/// Recognize disk commands only to give advice, never to grant a shell call.
pub(super) fn requested(command: &str) -> bool {
    command
        .split(|c: char| c.is_whitespace() || ";|&()".contains(c))
        .any(|word| matches!(word.rsplit('/').next(), Some("du" | "df")))
}

/// On macOS an invalid du before a successful sort/head would be reported as success.
pub(super) fn incompatible(command: &str) -> bool {
    cfg!(target_os = "macos")
        && requested(command)
        && super::commands(command).is_some_and(|commands| {
            commands.iter().any(|part| {
                let Some((program, args)) = part.words.split_first() else {
                    return false;
                };
                if program.text.rsplit('/').next() != Some("du") {
                    return false;
                }
                let mut all = false;
                let mut depth = false;
                for arg in args.iter().take_while(|a| a.text != "--") {
                    if let Some(flags) = arg.text.strip_prefix('-').filter(|s| !s.starts_with('-')) {
                        all |= flags.contains('a');
                        depth |= flags.contains('d');
                    }
                }
                all && depth
            })
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn measured_values_and_limits_are_explicit() {
        let summary = summary(Usage {
            capacity: 8 << 30,
            available: 3 << 30,
            categories: [("Build directories", 1 << 30), ("Caches", 2 << 30)].into(),
            inaccessible: 4,
            limited: true,
        });
        assert!(summary.contains("3.00 GiB available of 8.00 GiB"));
        assert!(summary.contains("37.5% available, 62.5% used or reserved"));
        assert!(summary.contains("Caches: 2.00 GiB\nBuild directories: 1.00 GiB"));
        assert!(summary.contains("No category is confirmed safe to delete"));
        assert!(summary.contains("Partial inventory: 4 inaccessible entries. Scan limit reached: true"));
    }
}
