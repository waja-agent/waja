//! Skills and whole agents as packages: where they come from, what was found in them, what is installed.

use serde_json::{Value, json};

use crate::apps::{Words, body, each, texts, words};
use crate::query::flag;
use crate::{AgentSettings, Files, Look, Object, SkillItem, field, number, some_text, text};

words! {
    Kind {
        Skill = "skill",
        Agent = "agent",
    }
}

words! {
    /// What a package does to a file that is installed.
    How {
        Added = "added",
        Changed = "changed",
        Removed = "removed",
    }
}

/// Where a package comes from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Source {
    /// It comes with Waja.
    Waja { id: String },
    /// `branch` is what the link names: a branch, a tag or a commit. `folder` is empty for the whole repository.
    Git {
        url: String,
        branch: Option<String>,
        folder: String,
        commit: String,
    },
    /// A folder on this computer.
    Folder { path: String },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FoundFile {
    pub path: String,
    pub size: u64,
    /// Whether it can run as a program.
    pub runs: bool,
    /// `None` when it is not text, or too long to be shown.
    pub text: Option<String>,
    /// Whether it is left out when the package is added.
    pub unused: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    pub path: String,
    pub how: How,
}

/// A package that is held and not installed. Nothing of it has run.
#[derive(Clone, Debug, PartialEq)]
pub struct Checked {
    /// What `library add` takes.
    pub number: String,
    /// Of every file. `library add` takes it back, so that only what was shown is installed.
    pub hash: String,
    pub kind: Kind,
    pub name: String,
    pub title: String,
    pub says: String,
    pub version: String,
    pub source: Source,
    pub files: Vec<FoundFile>,
    /// The apps it says it needs. It gets none of them by that.
    pub apps: Vec<String>,
    /// Those of an agent.
    pub settings: Option<AgentSettings>,
    /// The id of what is installed from the same source.
    pub replaces: Option<String>,
    pub changes: Vec<Change>,
    /// Whether the user has changed what it replaces.
    pub edited: bool,
    /// The id of what is installed and holds the same.
    pub same: Option<String>,
}

/// A package that comes with Waja, or that is installed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LibraryItem {
    /// The kind and the name, such as `skill/pdf`.
    pub id: String,
    pub kind: Kind,
    /// The name of the skill, or the id of the agent once it is installed.
    pub name: String,
    pub title: String,
    pub says: String,
    pub english: Option<Words>,
    pub group: String,
    pub version: String,
    pub source: Source,
    pub installed: bool,
    pub edited: bool,
    /// The version or the commit that its source has now. Nothing in the package may have changed by it.
    pub newer: Option<String>,
    /// Why its source could not be asked for a newer one.
    pub failed: Option<String>,
    /// What an agent that comes with Waja is like, while it is not installed.
    pub agent: Option<Sketch>,
}

/// What an agent is like before it is there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sketch {
    pub look: Look,
    /// How many skills it brings.
    pub skills: u64,
    /// The apps it says it needs.
    pub apps: Vec<String>,
}

/// What `library add` reads.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Add {
    pub hash: String,
    /// The agents that get a skill, beside those that use every one.
    pub agents: Vec<String>,
    /// Whether an agent may change files; `None` is what the package says.
    pub files: Option<Files>,
    /// Whether what the user has changed stays. It must be said when there is such a change.
    pub keep: Option<bool>,
}

/// Everything about one skill. On the wire the fields of `item` stand beside the others.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SkillDetail {
    pub item: SkillItem,
    /// What it tells the model, without the lines above it.
    pub text: String,
    /// Of what was read; a change sends it back, so that it does not undo another one.
    pub hash: String,
    pub files: Vec<String>,
    pub folder: String,
}

/// What `skill save` reads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SkillSave {
    pub title: String,
    pub says: String,
    pub text: String,
    /// `None` for a new skill.
    pub hash: Option<String>,
}

impl Source {
    pub fn read(kind: &str, value: &Value) -> Result<Self, String> {
        let o = body(kind, value)?;
        Ok(match text(kind, o, "from")?.as_str() {
            "waja" => Self::Waja {
                id: text(kind, o, "id")?,
            },
            "git" => Self::Git {
                url: text(kind, o, "url")?,
                branch: some_text(kind, o, "branch")?,
                folder: text(kind, o, "folder")?,
                commit: text(kind, o, "commit")?,
            },
            "folder" => Self::Folder {
                path: text(kind, o, "path")?,
            },
            other => return Err(format!("{kind}: field from holds the unknown word {other:?}")),
        })
    }

    pub fn value(&self) -> Value {
        match self {
            Self::Waja { id } => json!({"from": "waja", "id": id}),
            Self::Git {
                url,
                branch,
                folder,
                commit,
            } => {
                let mut source = json!({"from": "git", "url": url});
                if let Some(branch) = branch {
                    source["branch"] = branch.as_str().into();
                }
                source["folder"] = folder.as_str().into();
                source["commit"] = commit.as_str().into();
                source
            }
            Self::Folder { path } => json!({"from": "folder", "path": path}),
        }
    }
}

impl Checked {
    pub fn read(kind: &str, o: &Object) -> Result<Self, String> {
        let file = |o: &Object| {
            Ok(FoundFile {
                path: text(kind, o, "path")?,
                size: number(kind, o, "size")?,
                runs: flag(kind, o, "runs")?,
                text: some_text(kind, o, "text")?,
                unused: o.contains_key("unused") && flag(kind, o, "unused")?,
            })
        };
        let change = |o: &Object| {
            Ok(Change {
                path: text(kind, o, "path")?,
                how: How::read(kind, o, "how")?,
            })
        };
        let settings = o.get("settings").map(AgentSettings::read);
        Ok(Self {
            number: text(kind, o, "number")?,
            hash: text(kind, o, "hash")?,
            kind: Kind::read(kind, o, "kind")?,
            name: text(kind, o, "name")?,
            title: text(kind, o, "title")?,
            says: text(kind, o, "says")?,
            version: text(kind, o, "version")?,
            source: Source::read(kind, field(kind, o, "source")?)?,
            files: each(kind, o, "files", file)?,
            apps: texts(kind, o, "apps")?,
            settings: settings.transpose().map_err(|e| format!("{kind}: {e}"))?,
            replaces: some_text(kind, o, "replaces")?,
            changes: each(kind, o, "changes", change)?,
            edited: flag(kind, o, "edited")?,
            same: some_text(kind, o, "same")?,
        })
    }

    pub fn value(&self) -> Value {
        let file = |file: &FoundFile| {
            let mut one = json!({"path": file.path, "size": file.size, "runs": file.runs});
            if let Some(text) = &file.text {
                one["text"] = text.as_str().into();
            }
            if file.unused {
                one["unused"] = true.into();
            }
            one
        };
        let change = |change: &Change| json!({"path": change.path, "how": change.how.code()});
        let mut body = json!({
            "number": self.number,
            "hash": self.hash,
            "kind": self.kind.code(),
            "name": self.name,
            "title": self.title,
            "says": self.says,
            "version": self.version,
            "source": self.source.value(),
            "files": self.files.iter().map(file).collect::<Vec<_>>(),
            "apps": self.apps,
            "changes": self.changes.iter().map(change).collect::<Vec<_>>(),
            "edited": self.edited,
        });
        if let Some(settings) = &self.settings {
            body["settings"] = settings.value();
        }
        for (name, id) in [("replaces", &self.replaces), ("same", &self.same)] {
            if let Some(id) = id {
                body[name] = id.as_str().into();
            }
        }
        body
    }
}

impl LibraryItem {
    pub(crate) fn read(kind: &str, o: &Object) -> Result<Self, String> {
        Ok(Self {
            id: text(kind, o, "id")?,
            kind: Kind::read(kind, o, "kind")?,
            name: text(kind, o, "name")?,
            title: text(kind, o, "title")?,
            says: text(kind, o, "says")?,
            english: Words::read(kind, o)?,
            group: text(kind, o, "group")?,
            version: text(kind, o, "version")?,
            source: Source::read(kind, field(kind, o, "source")?)?,
            installed: flag(kind, o, "installed")?,
            edited: flag(kind, o, "edited")?,
            newer: some_text(kind, o, "newer")?,
            failed: some_text(kind, o, "failed")?,
            agent: o.get("agent").map(|agent| Sketch::read(kind, agent)).transpose()?,
        })
    }

    pub(crate) fn value(&self) -> Value {
        let mut body = json!({
            "id": self.id,
            "kind": self.kind.code(),
            "name": self.name,
            "title": self.title,
            "says": self.says,
            "group": self.group,
            "version": self.version,
            "source": self.source.value(),
            "installed": self.installed,
            "edited": self.edited,
        });
        if let Some(english) = &self.english {
            body["english"] = english.value();
        }
        for (name, text) in [("newer", &self.newer), ("failed", &self.failed)] {
            if let Some(text) = text {
                body[name] = text.as_str().into();
            }
        }
        if let Some(agent) = &self.agent {
            body["agent"] = agent.value();
        }
        body
    }
}

impl Sketch {
    fn read(kind: &str, value: &Value) -> Result<Self, String> {
        let o = body(kind, value)?;
        let look = body(kind, field(kind, o, "look")?)?;
        Ok(Self {
            look: Look {
                face: text(kind, look, "face")?,
                color: text(kind, look, "color")?,
            },
            skills: number(kind, o, "skills")?,
            apps: texts(kind, o, "apps")?,
        })
    }

    fn value(&self) -> Value {
        json!({
            "look": {"face": self.look.face, "color": self.look.color},
            "skills": self.skills,
            "apps": self.apps,
        })
    }
}

impl Add {
    pub fn read(value: &Value) -> Result<Self, String> {
        let kind = "library add";
        let o = body(kind, value)?;
        let files = match o.get("files").map(Value::as_str) {
            None => None,
            Some(Some("edit")) => Some(Files::Edit),
            Some(Some("read")) => Some(Files::Read),
            Some(_) => return Err(format!("{kind}: field files must be edit or read")),
        };
        Ok(Self {
            hash: text(kind, o, "hash")?,
            agents: if o.contains_key("agents") {
                texts(kind, o, "agents")?
            } else {
                vec![]
            },
            files,
            keep: o.contains_key("keep").then(|| flag(kind, o, "keep")).transpose()?,
        })
    }

    pub fn value(&self) -> Value {
        let mut body = json!({"hash": self.hash, "agents": self.agents});
        if let Some(files) = self.files {
            body["files"] = files.code().into();
        }
        if let Some(keep) = self.keep {
            body["keep"] = keep.into();
        }
        body
    }
}

impl SkillDetail {
    pub(crate) fn read(kind: &str, o: &Object) -> Result<Self, String> {
        Ok(Self {
            item: SkillItem::read(kind, o)?,
            text: text(kind, o, "text")?,
            hash: text(kind, o, "hash")?,
            files: texts(kind, o, "files")?,
            folder: text(kind, o, "folder")?,
        })
    }

    pub(crate) fn value(&self) -> Value {
        let mut body = self.item.value();
        body["text"] = self.text.as_str().into();
        body["hash"] = self.hash.as_str().into();
        body["files"] = json!(self.files);
        body["folder"] = self.folder.as_str().into();
        body
    }
}

impl SkillSave {
    pub fn read(value: &Value) -> Result<Self, String> {
        let kind = "skill save";
        let o = body(kind, value)?;
        Ok(Self {
            title: text(kind, o, "title")?,
            says: text(kind, o, "says")?,
            text: text(kind, o, "text")?,
            hash: some_text(kind, o, "hash")?,
        })
    }

    pub fn value(&self) -> Value {
        let mut body = json!({"title": self.title, "says": self.says, "text": self.text});
        if let Some(hash) = &self.hash {
            body["hash"] = hash.as_str().into();
        }
        body
    }
}
