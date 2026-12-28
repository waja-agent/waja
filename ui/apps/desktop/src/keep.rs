//! What the app keeps from one start to the next: the settings of the user and the place of the window.
//! No key and no text of the user is among it.

use std::collections::BTreeMap;
use std::fs::{self, DirBuilder, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use serde_json::{Value, json};
use waja_app::language::Language;
use waja_app::shell::{Background, Leave, Places, Settings, Unread};
use waja_app::views::window::{ChatSort, SidebarOrder, TeamView};
use waja_protocol::PermissionMode;
use waja_protocol::keeper::KeeperSettings;

use crate::screen::Frame;

/// How long the start of the app may wait for the disk of a folder.
const LOOK: Duration = Duration::from_secs(1);

#[derive(Clone, Debug, PartialEq)]
pub struct Kept {
    /// Missing for System, false for Light and true for Dark.
    pub dark: Option<bool>,
    pub sidebar: SidebarOrder,
    /// How the team of a chat is shown in it.
    pub team: TeamView,
    pub settings: Settings,
    /// The names of providers and the places that their keys were given for.
    pub places: Places,
    /// Where the window was, and how large. `None` before it was open once.
    pub window: Option<Frame>,
    /// What [`open`] could not read.
    pub unread: Option<Unread>,
}

impl From<Settings> for Kept {
    fn from(settings: Settings) -> Kept {
        Kept {
            dark: None,
            sidebar: SidebarOrder::default(),
            team: TeamView::default(),
            settings,
            places: Places::new(),
            window: None,
            unread: None,
        }
    }
}

// Four modes are left to choose from, so what an earlier version kept becomes one of them. `quiet` was
// its choice to refuse what had to be asked for. The grant stays out of the shared wire flag, even for an
// older app reading this file.
fn normalize_grants(settings: &mut Settings, quiet: bool) {
    let p = &mut settings.permissions;
    let free = !settings.every && p.can_allow_all_commands();
    // Everything was allowed in Auto too: that is Full access now.
    let both = std::mem::take(&mut p.allow_all_commands) && free && !quiet;
    settings.allow_all_full_access = free && (settings.allow_all_full_access || both);
    p.mode = match p.mode {
        PermissionMode::Auto if both => PermissionMode::Bypass,
        // Full access once left some steps to be asked for. The user has to agree anew to what it covers now.
        PermissionMode::Bypass if free && !settings.allow_all_full_access => PermissionMode::Auto,
        PermissionMode::Plan | PermissionMode::DontAsk => PermissionMode::Manual,
        mode => mode,
    };
    if !p.enabled(p.mode) {
        p.mode = PermissionMode::Manual;
    }
}

/// What goes on without the app. Only `null` is no ceiling: what is missing or wrong is as at the first start.
fn background(kept: &Value) -> Background {
    let first = Background::default();
    let most = |name: &str, first: Option<u64>| match &kept[name] {
        Value::Null if kept.get(name).is_some() => None,
        most => most.as_u64().filter(|most| *most > 0).or(first),
    };
    Background {
        leave: match kept["leave"].as_str() {
            Some("keep") => Leave::Keep,
            Some("stop") => Leave::Stop,
            _ => Leave::Ask,
        },
        told: kept["told"] == true,
        keeper: KeeperSettings {
            minutes: most("minutes", first.keeper.minutes),
            tokens: most("tokens", first.keeper.tokens),
            awake: kept["awake"].as_bool().unwrap_or(first.keeper.awake),
        },
    }
}

/// What stands in the file. What cannot be read there is as at the first start, with `folder`, and the
/// file stays as it is. What is not known there does not matter.
pub fn read(path: &Path, folder: &str) -> Kept {
    let text = fs::read(path).unwrap_or_default();
    let all: Value = serde_json::from_slice(&text).unwrap_or_default();
    let own = all["folder"].as_str().filter(|folder| !folder.is_empty());
    let made = all["made"] == true && own.is_some_and(is_there);
    let places = all["places"].as_object().into_iter().flatten();
    let places = places.filter_map(|(name, place)| Some((name.clone(), place.as_str()?.to_string())));
    let sides = ["x", "y", "width", "height"].map(|side| all["window"][side].as_f64());
    let mut settings = Settings {
        language: if all["language"] == "th" {
            Language::Thai
        } else {
            Language::English
        },
        folder: own.unwrap_or(folder).into(),
        compact_at: waja_protocol::Compose::percent(&all["compactAt"]),
        efforts: efforts(&all["efforts"]),
        background: background(&all["background"]),
        every: all["every"] == true,
        allow_all_full_access: all["allowAllFullAccess"] == true,
        knows_apps: all["knowsApps"] == true,
        permissions: waja_protocol::Permissions::read(&all),
        made,
    };
    normalize_grants(&mut settings, all["withoutPrompts"] == true);
    let order = &all["sidebarOrder"];
    let strings = |v: &Value| {
        v.as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect()
    };
    Kept {
        dark: all["dark"].as_bool(),
        team: all["teamView"].as_str().and_then(TeamView::of).unwrap_or_default(),
        settings,
        sidebar: SidebarOrder {
            pins: strings(&all["pins"]),
            projects: strings(&order["projects"]),
            empty_projects: strings(&order["emptyProjects"]),
            flat_chats: strings(&order["flatChats"]),
            rooms: all["roomsRead"]
                .as_object()
                .into_iter()
                .flatten()
                .filter_map(|(id, last)| Some((id.clone(), last.as_u64()?)))
                .collect(),
            chats: order["chats"]
                .as_object()
                .into_iter()
                .flatten()
                .map(|(k, v)| (k.clone(), strings(v)))
                .collect(),
            flat: order["flat"] == true,
            sort: match order["sort"].as_str() {
                Some("title") => ChatSort::Title,
                Some("manual") => ChatSort::Manual,
                _ => ChatSort::Recent,
            },
        },
        places: places.collect(),
        window: match sides {
            [Some(x), Some(y), Some(width), Some(height)] => Some([x, y, width, height]),
            _ => None,
        },
        unread: None,
    }
}

/// How much of the settings was understood.
#[derive(Clone, Copy, PartialEq)]
enum Read {
    All,
    /// All but some of what asks or denies.
    NotAllRules,
    Nothing,
}

fn understood(path: &Path) -> Read {
    let text = match fs::read(path) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Read::All,
        Err(_) => return Read::Nothing,
    };
    if text.iter().all(u8::is_ascii_whitespace) {
        return Read::All;
    }
    let Ok(Value::Object(all)) = serde_json::from_slice(&text) else {
        return Read::Nothing;
    };
    let written = match all.get("permissions") {
        None => return Read::All,
        Some(Value::Object(written)) => written.clone(),
        Some(_) => return Read::Nothing,
    };
    let known = waja_protocol::Permissions::read(&Value::Object(all)).json();
    let is_kept = |name: &str| match (written.get(name), known["permissions"].get(name)) {
        (Some(Value::Array(list)), None) => list.is_empty(),
        (written, known) => written == known,
    };
    match ["ask", "deny", "rules"].into_iter().all(is_kept) {
        true => Read::All,
        false => Read::NotAllRules,
    }
}

/// As [`read`], for the app, which writes into the file from now on. The user writes rules there by hand, so what
/// was not understood is laid aside before that and told, and of a file that says nothing it is not known what it
/// denied: every step is asked for. What an earlier start laid aside is told as long as it is there.
pub fn open(path: &Path, folder: &str) -> Kept {
    let mut kept = read(path, folder);
    let read = understood(path);
    if read == Read::All {
        kept.unread = asides(path).filter(|aside| aside.exists()).last().map(is_at);
        return kept;
    }
    if read == Read::Nothing {
        kept.settings.every = true;
        kept.settings.permissions.mode = PermissionMode::Manual;
    }
    kept.unread = Some(lay_aside(path, &kept).map_or_else(
        |_| Unread {
            stays: true,
            ..is_at(path.to_path_buf())
        },
        is_at,
    ));
    kept
}

fn is_at(file: PathBuf) -> Unread {
    Unread {
        file: file.display().to_string(),
        stays: false,
    }
}

/// The names for what is laid aside.
fn asides(path: &Path) -> impl Iterator<Item = PathBuf> {
    let first = std::iter::once("settings-unread.json".to_owned());
    let names = first.chain((2..100).map(|n| format!("settings-unread-{n}.json")));
    names.map(|name| path.with_file_name(name))
}

/// Copies the file and writes into it what was understood. When one of both cannot be done, it stays as it is.
fn lay_aside(path: &Path, kept: &Kept) -> io::Result<PathBuf> {
    let aside = asides(path).find(|aside| aside.symlink_metadata().is_err());
    let aside = aside.ok_or(io::ErrorKind::AlreadyExists)?;
    let done = fs::copy(path, &aside).and_then(|_| write(path, kept));
    if done.is_err() {
        let _ = fs::remove_file(&aside);
    }
    done.map(|()| aside)
}

/// Whether there is such a folder. One on another computer may take its time; then it counts as there.
fn is_there(folder: &str) -> bool {
    let (told, there) = mpsc::channel();
    let folder = folder.to_string();
    let looks = thread::Builder::new().spawn(move || told.send(Path::new(&folder).is_dir()));
    looks.is_err() || there.recv_timeout(LOOK).unwrap_or(true)
}

/// How hard each model is to think. What is none of the levels that can be chosen is left out.
fn efforts(all: &Value) -> BTreeMap<String, String> {
    let known = |effort: &&str| waja_app::shell::EFFORTS.contains(effort);
    let pairs = all.as_object().into_iter().flatten();
    pairs
        .filter_map(|(model, effort)| Some((model.clone(), effort.as_str().filter(known)?.to_string())))
        .collect()
}

/// Puts it into the file, whole or not at all. Only the user can read it. A file that was not read and is still
/// there is never written over.
pub fn write(path: &Path, kept: &Kept) -> io::Result<()> {
    if kept.unread.as_ref().is_some_and(|unread| unread.stays) {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut settings = kept.settings.clone();
    normalize_grants(&mut settings, false);
    let Settings {
        folder,
        every,
        allow_all_full_access,
        knows_apps,
        permissions,
        compact_at,
        efforts,
        background,
        made,
        language,
    } = settings;
    let mut all = json!({ "language":language.code(), "folder": folder, "every": every, "made": made });
    if let Some(dark) = kept.dark {
        all["dark"] = json!(dark);
    }
    if kept.team != TeamView::default() {
        all["teamView"] = json!(kept.team.code());
    }
    if allow_all_full_access {
        all["allowAllFullAccess"] = json!(true);
    }
    if knows_apps {
        all["knowsApps"] = json!(true);
    }
    if let Some(percent) = compact_at {
        all["compactAt"] = json!(percent);
    }
    if !efforts.is_empty() {
        all["efforts"] = json!(efforts);
    }
    if background != Background::default() {
        let Background { leave, told, keeper } = background;
        let leave = match leave {
            Leave::Ask => "ask",
            Leave::Keep => "keep",
            Leave::Stop => "stop",
        };
        all["background"] = json!({
            "leave": leave,
            "told": told,
            "minutes": keeper.minutes,
            "tokens": keeper.tokens,
            "awake": keeper.awake,
        });
    }
    all.as_object_mut()
        .unwrap()
        .extend(permissions.json().as_object().unwrap().clone());
    let order = &kept.sidebar;
    if !order.pins.is_empty() {
        all["pins"] = json!(order.pins);
    }
    if order.flat
        || order.sort != ChatSort::Recent
        || !order.chats.is_empty()
        || !order.projects.is_empty()
        || !order.empty_projects.is_empty()
        || !order.flat_chats.is_empty()
    {
        let sort = match order.sort {
            ChatSort::Recent => "recent",
            ChatSort::Manual => "manual",
            ChatSort::Title => "title",
        };
        all["sidebarOrder"] = json!({"projects":order.projects,"emptyProjects":order.empty_projects,"chats":order.chats,"flatChats":order.flat_chats,"flat":order.flat,"sort":sort});
    }
    if !order.rooms.is_empty() {
        all["roomsRead"] = json!(order.rooms);
    }
    if !kept.places.is_empty() {
        all["places"] = json!(kept.places);
    }
    if let Some([x, y, width, height]) = kept.window {
        all["window"] = json!({ "x": x, "y": y, "width": width, "height": height });
    }
    store(path, &all)
}

pub(crate) fn store(path: &Path, all: &Value) -> io::Result<()> {
    if let Some(folder) = path.parent() {
        DirBuilder::new().recursive(true).mode(0o700).create(folder)?;
    }
    let beside = path.with_extension("new");
    let _ = fs::remove_file(&beside); // one that was left there may be open to others
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&beside)?;
    let written = file
        .write_all(format!("{all:#}\n").as_bytes())
        .and_then(|()| file.sync_all());
    let written = written.and_then(|()| fs::rename(&beside, path));
    if written.is_err() {
        let _ = fs::remove_file(&beside);
    }
    written
}
