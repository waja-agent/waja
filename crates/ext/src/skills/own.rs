//! The skills that the user writes and changes. They lie in the config of the user, where packages go too.

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use waja_core::{App, paths};
use waja_protocol::{SkillDetail, SkillItem, SkillSave, unseen};
use waja_util::fs::{create_private_dir, set_private, write_atomic};
use waja_util::hash::sha256_hex;
use waja_util::{Error, Result};

use super::{DESCRIPTION, Skill, discover, frontmatter};
use crate::library;

/// The longest name, in characters.
const NAME: usize = 80;
/// What the tool for skills reads of one.
const KB: usize = 64;

fn wrong(why: impl Into<String>) -> Error {
    Error::Runtime(why.into())
}

fn root(app: &App) -> PathBuf {
    paths::personal(app, None).join("skills")
}

fn one(app: &App, name: &str) -> Result<Skill> {
    let found = discover(app).remove(name);
    found.ok_or_else(|| Error::Lookup(format!("Unknown skill: {name}")))
}

/// The folder of a skill that the user may change here.
fn yours(app: &App, name: &str) -> Result<PathBuf> {
    let path = one(app, name)?.path;
    let folder = path.parent().filter(|folder| folder.parent() == Some(&root(app)));
    let folder = folder.ok_or_else(|| wrong(format!("The skill {name} is not one of yours")))?;
    for path in [folder, &path] {
        if path.is_symlink() {
            return Err(wrong(format!("{} is a symlink", path.display())));
        }
    }
    Ok(folder.to_owned())
}

/// Everything about a skill, wherever it is from.
pub fn detail(app: &App, name: &str) -> Result<SkillDetail> {
    let skill = one(app, name)?;
    let text = fs::read_to_string(&skill.path)?;
    // all of it, as a form that shows less would write less
    let says = frontmatter(&text).remove("description").unwrap_or_default();
    let folder = skill.path.parent().unwrap_or(&skill.path);
    // one that no package could be still has the file that was read
    let files = library::names_in(folder).unwrap_or_else(|_| vec!["SKILL.md".into()]);
    Ok(SkillDetail {
        item: SkillItem {
            name: name.into(),
            title: skill.title,
            description: says,
            yours: skill.path.starts_with(root(app)),
        },
        text: parts(&text).1.into(),
        hash: sha256_hex(text.as_bytes()),
        files,
        folder: folder.display().to_string(),
    })
}

/// The lines above the text of a skill, and the text.
fn parts(text: &str) -> (&str, &str) {
    super::parts(text).map_or(("", text), |(above, rest)| {
        (above, rest.strip_prefix('\n').unwrap_or(rest))
    })
}

/// What the lines above a text say.
fn told(above: &str) -> BTreeMap<String, String> {
    frontmatter(&format!("---{above}---\n"))
}

/// These lines with another value for `name`. All the others stay as they are.
fn with(above: &str, name: &str, value: &str) -> String {
    let said = format!("{name}: {value}\n");
    let (mut lines, mut key, mut is_said) = (String::new(), "", false);
    for line in above.split_inclusive('\n') {
        let goes_on = line.starts_with(char::is_whitespace) && !key.is_empty();
        let of = match line.split_once(':') {
            _ if goes_on => key,
            Some((name, _)) => {
                key = name.trim();
                key
            }
            None => "",
        };
        if of != name || line.trim().is_empty() {
            lines += line;
        } else if !is_said {
            lines += &said;
            is_said = true;
        }
    }
    if !is_said {
        lines += &said;
    }
    lines
}

/// Writes a form: a new skill without `name`, else a change of the one that was read as `save.hash`. Gives its name.
pub fn save(app: &App, name: Option<&str>, save: &SkillSave) -> Result<String> {
    let plain = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
    let (title, says) = (plain(&save.title), plain(&save.says));
    if title.is_empty() {
        return Err(wrong("A skill needs a name"));
    }
    let there = name.map(|name| yours(app, name)).transpose()?;
    let _lock = paths::locked(app)?;
    let before = match &there {
        Some(folder) => fs::read_to_string(folder.join("SKILL.md"))?,
        None => String::new(),
    };
    if there.is_some() && save.hash.as_deref() != Some(&sha256_hex(before.as_bytes())) {
        return Err(wrong("The skill was changed since it was read; read it again"));
    }
    let above = parts(&before).0;
    let mut above = if above.is_empty() { "\n" } else { above }.to_string();
    let fields = [("name", &title, NAME), ("description", &says, DESCRIPTION)];
    for (what, text, most) in fields {
        // what was not changed may be longer than what is written here, and stands as somebody wrote it
        if told(&above).get(what).map_or("", String::as_str) == text {
            continue;
        }
        if text.chars().count() > most {
            return Err(wrong(format!("The {what} is longer than {most} characters")));
        }
        if text.contains(unseen) {
            return Err(wrong(format!("The {what} cannot be written down as it is")));
        }
        above = with(&above, what, text);
    }
    // a value that the lines cannot hold would come back as another one
    let back = told(&above);
    for (what, text, _) in fields {
        if back.get(what).map_or("", String::as_str) != text {
            return Err(wrong(format!("The {what} cannot be written down as it is")));
        }
    }
    let text = format!("---{above}---\n\n{}", save.text);
    if text.len() > KB * 1024 {
        return Err(wrong(format!("The skill is larger than {KB} KB")));
    }
    let folder = match there {
        Some(folder) => folder,
        None => {
            let folder = library::free_skill(app, &title)?;
            create_private_dir(&folder)?;
            folder
        }
    };
    let file = folder.join("SKILL.md");
    write_atomic(&file, text.as_bytes())?;
    set_private(&file)?;
    Ok(folder.file_name().unwrap_or_default().to_string_lossy().into_owned())
}

/// Takes a skill of the user away. What nobody else has is kept beside, in `library/kept`.
pub fn delete(app: &App, name: &str) -> Result<()> {
    let folder = yours(app, name)?;
    let id = format!("skill/{name}");
    if library::records(app)?.contains_key(&id) {
        return library::remove(app, &id);
    }
    let _lock = paths::locked(app)?;
    library::keep_beside(app, &folder)
}
