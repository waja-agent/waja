//! What a front end changes of the packages and of the skills: `library check | news | add | remove` and
//! `skill save | delete`. What the user wrote or pasted comes on the input, never as an argument.

use futures_util::future::LocalBoxFuture;
use serde_json::Value;
use waja_core::{App, commands, ui};
use waja_ext::{library, skills};
use waja_protocol::{Add, Query, SkillSave, encode_query};
use waja_util::{Error, Result};

use super::agents::given;

const USAGE: &str = "It is library check, library news, library add <number>, or library remove <id>";
const SKILL_USAGE: &str = "It is skill save [<name>], or skill delete <name>";
/// The one way to a repository of somebody else.
const PROTOCOL: &str = "https";

pub(super) fn command(app: &App, args: String) -> LocalBoxFuture<'_, Result<()>> {
    Box::pin(async move {
        let words: Vec<&str> = args.split_whitespace().collect();
        let answer = match words.as_slice() {
            ["check"] => Query::Checked(Box::new(check(app, &given(app).await?).await?)),
            ["news"] => Query::Library(library::news(app, PROTOCOL).await?),
            ["add", number] => {
                let add = Add::read(&given(app).await?).map_err(Error::Runtime)?;
                let id = library::add(app, number, &add)?;
                let mut items = library::listed(app)?;
                items.retain(|item| item.installed && item.id == id);
                Query::Library(items)
            }
            ["remove", id] => {
                library::remove(app, id)?;
                Query::Ok {}
            }
            // no word is repeated: one of them may be a link with a key in it
            _ => return Err(Error::Runtime(USAGE.into())),
        };
        ui::write(app, &encode_query(&answer))
    })
}

/// Looks at what the user names, or anew at an installed package.
async fn check(app: &App, input: &Value) -> Result<waja_protocol::Checked> {
    let input = input.as_object().filter(|input| input.len() == 1);
    let text = |name: &str| input.and_then(|input| input.get(name)?.as_str());
    match (text("source"), text("id")) {
        (Some(source), _) => library::stage(app, source).await,
        (_, Some(id)) => library::again(app, id, PROTOCOL).await,
        _ => Err(Error::Runtime(
            r#"To check a package give {"source":…}, or {"id":…} of an installed one"#.into(),
        )),
    }
}

pub(super) fn skill(app: &App, args: String) -> LocalBoxFuture<'_, Result<()>> {
    Box::pin(async move {
        // the name of a folder that the user made may have spaces
        let (verb, name) = commands::word(&args);
        let name = Some(name.trim()).filter(|name| !name.is_empty());
        let answer = match (verb, name) {
            ("save", name) => {
                let save = SkillSave::read(&given(app).await?).map_err(Error::Runtime)?;
                let name = skills::save(app, name, &save)?;
                Query::Skill(Box::new(skills::detail(app, &name)?))
            }
            ("delete", Some(name)) => {
                skills::delete(app, name)?;
                Query::Ok {}
            }
            _ => return Err(Error::Runtime(SKILL_USAGE.into())),
        };
        ui::write(app, &encode_query(&answer))
    })
}
