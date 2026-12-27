//! What workers changed waits in their copies until the leader takes it into the project. That a leader
//! decides on each change, that a conflict never reaches the project and that landings go one by one is
//! ported from the swarm of Open Vetta (docs/swarm/core-model.md, Apache-2.0).
use super::{State, Team, Work};
use futures_util::future::LocalBoxFuture;
use serde_json::{Value, json};
use std::{cell::RefCell, collections::BTreeMap, path::PathBuf};
use waja_core::{App, config::Settings};
use waja_ext::{
    gate,
    tools::{self, Tool, ToolResult},
};
use waja_util::{
    Error, Result,
    text::shorten,
    workcopy::{Copy, Source},
};

pub(super) const NAME: &str = "land";
/// Files named for one worker, and workers named in one report.
const FILES: usize = 6;
const WORKERS: usize = 32;

#[derive(Default)]
pub(super) struct Copies {
    /// By the step of the worker, which is what the leader knows it by.
    waiting: RefCell<BTreeMap<u64, Waiting>>,
    turn: tokio::sync::Mutex<()>,
}

struct Waiting {
    copy: Copy,
    role: String,
    files: Vec<PathBuf>,
    ok: bool,
}

impl Waiting {
    /// The files as they are told, those that the worker deleted as such.
    fn names(&self) -> Vec<String> {
        let told = |name: &PathBuf| {
            let gone = !self.copy.path.join(name).exists();
            format!("{}{}", name.display(), if gone { " (deleted)" } else { "" })
        };
        self.files.iter().map(told).collect()
    }
}

fn list(names: &[PathBuf]) -> String {
    let names = names.iter().map(|name| name.display().to_string());
    shorten(&names.collect::<Vec<_>>().join(", "), 2000)
}

pub(super) fn tool() -> Tool {
    Tool {
        name: NAME.into(),
        description: "Bring the files that workers changed in their own copies into the project, as uncommitted edits. \
            Give the steps of the reports that you accept, in the order in which to apply them. Edits that the project got \
            meanwhile are merged. If the same lines changed, nothing of that worker is written: delegate the part again, \
            and the new worker starts from the project as it is then."
            .into(),
        parameters: json!({
            "type":"object",
            "properties":{"steps":{"type":"array","items":{"type":"integer","minimum":1},"minItems":1,"maxItems":WORKERS,
                "description":"Values of step under unlanded in a team report"}},
            "required":["steps"],"additionalProperties":false
        }),
        run: land,
    }
}

fn steps(args: &Settings) -> Vec<u64> {
    let steps = args.get("steps").and_then(Value::as_array);
    steps.into_iter().flatten().filter_map(Value::as_u64).collect()
}

/// Tells whoever decides about the call which files it would write. The model has no say in that.
pub(super) fn name_files(app: &App, args: &mut Settings) {
    args.remove("files");
    args.remove(gate::PATHS);
    let state = app.state::<State>();
    let team = state.team.borrow();
    let Some(team) = team.as_ref() else { return };
    let waiting = team.copies.waiting.borrow();
    let landed: Vec<&Waiting> = steps(args).into_iter().filter_map(|step| waiting.get(&step)).collect();
    let files: Vec<String> = landed.iter().flat_map(|waiting| waiting.names()).collect();
    args.insert("files".into(), json!(files));
    // and for the rules where each is, as the chat may be in a folder below
    if let Some(source) = &team.source {
        let paths = landed
            .iter()
            .flat_map(|waiting| &waiting.files)
            .map(|name| source.root().join(name));
        let paths: Vec<String> = paths.map(|path| path.to_string_lossy().into_owned()).collect();
        args.insert(gate::PATHS.into(), json!(paths));
    }
}

pub(super) fn title(app: &App, args: &Settings) -> String {
    let state = app.state::<State>();
    let team = state.team.borrow();
    let mut roles = vec![];
    if let Some(team) = team.as_ref() {
        let waiting = team.copies.waiting.borrow();
        for step in steps(args) {
            if let Some(found) = waiting.get(&step)
                && !roles.contains(&found.role)
            {
                roles.push(found.role.clone());
            }
        }
    }
    format!("นำงานเข้าโปรเจกต์ · {}", roles.join(", "))
}

fn land(app: &App, args: Settings) -> LocalBoxFuture<'_, Result<ToolResult>> {
    Box::pin(async move {
        let team = app.state::<State>().team.borrow().clone();
        let Some(team) = team else {
            return Err(Error::Runtime("Only the leader of a team can land changes".into()));
        };
        let source = team
            .source
            .as_ref()
            .ok_or_else(|| Error::Runtime("Workers edit the project itself. There is nothing to land.".into()))?;
        let steps = steps(&args);
        if steps.is_empty() {
            return Err(Error::Runtime("Give the steps of the workers to land".into()));
        }
        let _turn = team.copies.turn.lock().await;
        let mut result = ToolResult::text("");
        let (mut whole, mut some) = (true, false);
        for step in steps {
            if !result.text.is_empty() {
                result.text.push_str("\n\n");
            }
            result.text.push_str(&format!("Step {step}: "));
            let waiting = team.copies.waiting.borrow_mut().remove(&step);
            let Some(waiting) = waiting else {
                result.text.push_str("nothing waits to be landed.");
                whole = false;
                continue;
            };
            match team.take(app, source, &waiting).await {
                Ok(taken) => {
                    whole &= taken.partial.is_none();
                    some = true;
                    result.add(taken.result);
                    result.text.push_str(&taken.partial.unwrap_or_default());
                }
                Err(error) => {
                    whole = false;
                    team.copies.waiting.borrow_mut().insert(step, waiting);
                    if matches!(error, Error::Interrupted { .. }) {
                        return Err(error);
                    }
                    result.text.push_str(&error.to_string());
                }
            }
        }
        result.ok = Some(whole);
        result.partial = !whole && some;
        Ok(result)
    })
}

struct Taken {
    result: ToolResult,
    /// What was not taken, and where it is.
    partial: Option<String>,
}

impl Team {
    async fn take(&self, app: &App, source: &Source, waiting: &Waiting) -> Result<Taken> {
        let copy = &waiting.copy;
        let merge = source.merge(copy, tools::FILE_LIMIT as u64).await?;
        // the user or the gate decided on these files and no others
        let decided = |path: &PathBuf| {
            let name = path.strip_prefix(source.root()).ok();
            name.is_some_and(|name| waiting.files.iter().any(|file| file == name))
        };
        if !merge.edits.iter().all(|edit| decided(&edit.path)) {
            return Err(Error::Runtime(format!(
                "Nothing was written. The copy was changed after its worker ended: {}",
                copy.path.display()
            )));
        }
        if !merge.conflicts.is_empty() {
            return Err(Error::Runtime(format!(
                "Nothing was written. The project changed in the same places meanwhile: {}. Delegate this part again, or look at the copy: {}",
                list(&merge.conflicts),
                copy.path.display()
            )));
        }
        let (result, refused) = tools::land(app, merge.edits).await?;
        let mut left = merge.left;
        left.extend(refused.into_iter().map(|path| match path.strip_prefix(source.root()) {
            Ok(name) => name.to_owned(),
            Err(_) => path,
        }));
        let result = result.unwrap_or_else(|| ToolResult::text("The project already holds these changes."));
        if !left.is_empty() {
            let partial = format!(
                "\nNot landed, as they are hidden, protected, too large, links or outside the project: {}. They stay in {}",
                list(&left),
                copy.path.display()
            );
            return Ok(Taken {
                result,
                partial: Some(partial),
            });
        }
        let mut result = result;
        if !source.remove(copy, true).await.unwrap_or(false) {
            let kept = format!(
                "\nThe copy stays for its commits or build products: {}",
                copy.path.display()
            );
            result.text.push_str(&kept);
        }
        Ok(Taken { result, partial: None })
    }

    /// Once a worker ended: a copy without changes is removed, any other waits for the leader. The answer
    /// is what the report says of it.
    pub(super) async fn keep(&self, work: &mut Work<'_>, source: &Source, ok: bool) -> Option<String> {
        let copy = work.copy.take()?;
        let path = copy.path.display().to_string();
        let changed = match source.changed(&copy).await {
            Ok(changed) => changed,
            Err(error) => return Some(format!("Working copy: {path} ({error})\n")),
        };
        if changed.files.is_empty() {
            return match source.remove(&copy, false).await {
                Ok(true) => None,
                Ok(false) => Some(format!("Working copy: {path}\n")),
                Err(error) => Some(format!("Working copy: {path} ({error})\n")),
            };
        }
        let waiting = Waiting {
            copy,
            role: work.hand.name.clone(),
            files: changed.files,
            ok,
        };
        let names = shorten(&waiting.names().join(", "), 2000);
        self.copies.waiting.borrow_mut().insert(work.step, waiting);
        Some(format!("Working copy: {path}\nChanged there, not landed: {names}\n"))
    }

    pub(super) fn unlanded(&self) -> Vec<Value> {
        let waiting = self.copies.waiting.borrow();
        let told = waiting.iter().take(WORKERS).map(|(step, waiting)| {
            let names = waiting.names();
            let mut item = json!({"step":step,"agent":waiting.role,"ok":waiting.ok,"files":
                names.iter().take(FILES).map(|name| shorten(name, 80)).collect::<Vec<_>>()});
            if names.len() > FILES {
                item["more"] = json!(names.len() - FILES);
            }
            item
        });
        told.collect()
    }

    /// The files that a worker changed so far, for who checks its answer.
    pub(super) async fn evidence(&self, work: &Work<'_>) -> Option<Vec<String>> {
        let changed = self.source.as_ref()?.changed(work.copy.as_ref()?).await.ok()?;
        let names = changed.files.iter().chain(&changed.left);
        Some(names.take(100).map(|name| name.display().to_string()).collect())
    }
}
