//! The window: what it knows, and what of it does not belong to a chat. What can be pressed sends an
//! [`Action`]; the shell decides, and the window shows what it says then.

use std::any::Any;
use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use rune::{AppSpec, Cx, El, KeyEvent, Live, LiveRegion, TextEdit, Tx, col, row};
use waja_protocol::FromWaja;

use super::agents::Go;
pub use super::crew::TeamView;
use super::dashboard::Stage;
pub use super::follow_up::Talk;
use super::island::{IslandScreen, Shown};
pub use super::panel::viewer::Unread;
use super::parts;
use super::room::settings::Shows;
use super::setup::SetUp;
pub use super::side::order::{ChatSort, SidebarOrder};
use super::still::{self, Knows, Place, Still};
use super::sure::{Menu, Naming, Sure};
use super::unfit::{self, Unfit};
use super::{chat, dashboard, dock, island_scenes, needs, setup, sheet, side, sure, window_scenes as scenes};
use crate::card;
use crate::chat::{From, Slot};
use crate::link;
use crate::look::{self, Look, Looks};
use crate::port::Incoming;
use crate::shell::{Action, Event, Page, Settings, Shell};
use crate::words;

/// The size of the window when it opens, and the smallest one.
pub const SIZE: (f32, f32) = (900.0, 700.0);
const SMALLEST: (f32, f32) = (360.0, 480.0);
/// Below this width the menu stands above the page, and the list of chats has a page of its own.
pub(super) const NARROW: f32 = 820.0;

/// Temporary state of the private companion. No bearer credential is held by the view.
#[derive(Default)]
pub enum Pairing {
    #[default]
    Off,
    Starting,
    Invite {
        link: String,
        remaining: u64,
    },
    Confirm(String),
    Connected,
    Failed,
    Expired,
}

impl Pairing {
    pub fn active(&self) -> bool {
        !matches!(self, Self::Off | Self::Failed | Self::Expired)
    }
}

#[derive(Clone, Copy)]
pub enum PairAction {
    Start,
    Remote,
    Accept,
    Stop,
}

/// What the window knows.
pub struct Screen {
    pub pairing: Pairing,
    pub pair_generation: u64,
    pub awake: bool,
    pub awake_failed: bool,
    pub(super) desktop: bool,
    pub(super) updates: super::updates::Updates,
    pub(super) studio: super::studio::Studio,
    pub(super) inspect: super::context::Inspect,
    pub(super) native_title: bool,
    pub voice: super::voice::Voice,
    pub shell: Shell,
    /// `look.of(cx.system_dark())` is the one to draw with.
    pub look: Looks,
    pub picture: Picture,
    /// `None` in a picture.
    pub host: Option<Box<dyn Host>>,
    /// Whether the shortcut that opens the panel works, and why not. `None` where there is none.
    pub shortcut: Option<Result<(), String>>,
    /// Why the app cannot be used, if that is so. Then the window says that and nothing else.
    pub unfit: Option<Unfit>,
    /// The folder that is written as `~`.
    pub home: String,
    pub(super) field: Field,
    pub(super) room: super::room::Room,
    pub(super) beside: super::room::thread::Beside,
    pub(super) follow_ups: super::follow_up::FollowUps,
    pub(super) titles: super::title::Titles,
    /// How often the host came to know more files by their names.
    pub(super) names_known: u64,
    pub(super) image_zoom: rune_kit::ImageZoom,
    pub(super) image_preview: Option<super::image_preview::Preview>,
    /// Whether the end of the conversation is seen.
    pub(super) at_end: bool,
    /// Whether the end of the conversation is so far away that a button leads there.
    pub(super) far: bool,
    /// Keep replies separate from chat drafts and discard them when the question closes.
    pub(super) decisions: BTreeMap<(Slot, u64), super::choice::Draft>,
    pub(super) folded_projects: BTreeSet<String>,
    pub(super) sidebar: side::Sidebar,
    pub(super) crew: super::crew::Crew,
    /// The buttons that have just copied something.
    pub(super) copied: super::copied::Copied,
    /// Whether the system asks for less motion.
    pub(super) reduced: Cell<bool>,
    /// The Unix time in seconds at which the window is drawn.
    pub(super) unix: Cell<i64>,
    /// Whether the window has no room for the list beside the page. Set as it is drawn.
    pub(super) narrow: Cell<bool>,
    /// The steps that are unfolded: each group by its chat and the number of its first step.
    pub(super) unfolded: BTreeSet<(Slot, u64)>,
    /// Individual disclosures inside an expanded group, keyed by stable item number.
    pub(super) open_steps: BTreeSet<(Slot, u64)>,
    /// The files whose changes are shown, each by its path and the first step of its card.
    pub(super) open_files: BTreeSet<(Slot, u64, String)>,
    /// The same beside the chat, where the changes of a whole turn are shown.
    pub(super) beside_files: BTreeSet<(Slot, u64, String)>,
    /// The turns of which all changed files are named, each by the first step that changed one.
    pub(super) all_changed: BTreeSet<(Slot, u64)>,
    /// The long messages of the user that are shown to their end.
    pub(super) open_prompts: BTreeSet<(Slot, u64)>,
    /// Whether the row of the shown chat can be seen in the list.
    pub(super) row_is_seen: bool,
    /// Whether a narrow window shows the list of chats in place of the chat.
    pub(super) lists: bool,
    pub(super) menu: Option<Menu>,
    pub(super) naming: Option<Naming>,
    pub(super) sure: Option<Sure>,
    /// Whether the user was told of the work that nobody can talk with now.
    pub(super) lost_told: bool,
    /// What is to be asked once it is known what runs in the terminals of its chat.
    pub(super) soon: Option<Sure>,
    pub(super) set_up: SetUp,
    /// The buttons that must not be pressed by accident.
    still: Still,
    /// When the window was last drawn, and what it showed then.
    drawn: f64,
    showed: Showed,
    /// Where those that scroll are seen: in the conversation, or on the page of what waits.
    pub(super) view: Live<Place>,
    /// The link whose address a screen reader has told last.
    told: Option<String>,
    /// Why something that the window did itself did not work.
    pub(super) note: Option<String>,
    /// How many seconds the turn of the shown chat has taken. `None` while none runs, and where there is
    /// no clock.
    pub(super) worked: Option<u64>,
}

/// The page, the chat, the room and the thread in the window, and whether the list is in their place.
type Showed = (Page, Option<Slot>, Option<String>, Option<Slot>, bool);

/// The program around the screens. What happens goes to it; it tells the shell, and does what the
/// shell asks for.
pub trait Host: Any {
    fn pair(&mut self, _what: PairAction, _generation: u64, _folder: &str) -> bool {
        false
    }
    fn keep_awake(&mut self, _awake: bool) -> bool {
        false
    }
    /// Has the work begin when the user logs in, or not, or only asks how it is. The answer comes with
    /// [`Screen::login_is`].
    fn login(&mut self, _on: Option<bool>) {}
    /// Lets the system ask the user, once, whether Waja may notify. When it asks now, this is true and
    /// [`Screen::may_notify`] comes after the answer.
    fn ask_to_notify(&mut self) -> bool {
        false
    }
    fn bookmarks(&mut self, _source: &str, _thai: bool) {}
    fn install_release(&mut self, _release: &super::updates::Release) -> bool {
        false
    }
    fn check_release(&mut self) -> bool {
        false
    }
    fn hover_link(&mut self, _url: Option<&str>) {}
    fn document(&self, _path: &str, _root: &str) -> bool {
        false
    }
    /// Where the file or folder at this whole path is really, if it is there.
    fn file(&self, _path: &str) -> Option<String> {
        None
    }
    /// Where the files of the folder `root` are that `name` may stand for, as far as it is known. The host
    /// calls [`Screen::files_known`] once it knows more.
    fn named(&self, _root: &str, _name: &str) -> Vec<String> {
        vec![]
    }
    /// Reads the file at this whole path, which comes back with [`Screen::file_read`]. False if it is a folder.
    fn read_file(&self, _path: &str) -> bool {
        false
    }
    /// Shows it in the folder it is in. False if it is gone.
    fn reveal(&self, _path: &str) -> bool {
        false
    }
    fn thumbnail(&self, _path: &str, _root: Option<&str>) -> Option<rune::Image> {
        None
    }
    fn save_image(&self, _path: &str, _root: Option<&str>, _dest: &std::path::Path) -> bool {
        false
    }
    fn image_preview(&self, path: &str, root: Option<&str>) -> Option<rune::Image> {
        self.thumbnail(path, root)
    }
    /// Writes a text into the file that the user picked. Whether that went well.
    fn save_text(&self, _text: &str, _dest: &std::path::Path) -> bool {
        false
    }
    fn follow_up(&mut self, _talk: Talk, _number: u64, _cwd: &str, _user: &str, _answer: &str) -> bool {
        false
    }
    /// Asks the model for a name of the chat. It comes back with [`Screen::title_received`], or never.
    fn title(&mut self, _slot: Slot, _cwd: &str, _user: &str) {}
    /// Asks the model to draft the instructions of an agent from its name and its job. It comes back with
    /// [`Screen::agent_drafted`] and this number. False where no model can be asked.
    fn draft_agent(&mut self, _number: u64, _cwd: &str, _name: &str, _job: &str) -> bool {
        false
    }
    fn preview_file(&self, _path: &str, _root: Option<&str>) {}
    fn appearance(&self) -> Option<bool> {
        None
    }
    fn entrance_theme(&mut self, _dark: Option<bool>) {}
    fn browser_theme(&mut self, _dark: Option<bool>) {}
    fn browser_command(&mut self, _ticket: u64, _message: &FromWaja) -> bool {
        false
    }
    fn cancel_browser(&mut self, _ticket: u64) {}
    fn navigate(&mut self, _url: &str) {}
    fn save_sidebar(&mut self, _order: &SidebarOrder) {}
    fn save_team(&mut self, _view: TeamView) {}
    fn on(&mut self, shell: &mut Shell, event: Event, tx: &mut Tx);

    /// Seconds on the same monotonic clock as shell events, while visible.
    fn visible_time(&self) -> Option<f64> {
        None
    }
    /// Whether apps can be connected here.
    fn connects_apps(&self) -> bool {
        false
    }
    /// Closes the window in the way of the host. False where it has none of its own.
    fn close_window(&mut self) -> bool {
        false
    }
    /// The user wants an app that could not be used to be tried again.
    fn tries_again(&mut self) {}
    fn voice(&mut self, _: &mut super::voice::Voice, _: super::voice::Control) {}
    fn read_back(&mut self, _: &str, _: f32) {}
}

/// What stands in place of the window. Only a picture has something there.
#[derive(Default)]
pub enum Picture {
    #[default]
    None,
    /// The parts that the screens are made of.
    Parts,
    /// The island, on a screen of a Mac.
    Island(Box<IslandScreen>),
}

/// For who makes the app. It holds what was said and typed, so it belongs in no log; the key is not in it,
/// also while it is typed.
impl fmt::Debug for Screen {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let screen = &mut f.debug_struct("Screen");
        screen.field("shell", &self.shell).field("set_up", &self.set_up);
        screen.finish_non_exhaustive()
    }
}

impl Default for Screen {
    /// Before the program that hosts it has told anything.
    fn default() -> Screen {
        let settings = Settings {
            language: crate::language::Language::English,
            folder: String::new(),
            compact_at: None,
            efforts: Default::default(),
            background: Default::default(),
            every: false,
            allow_all_full_access: false,
            knows_apps: false,
            permissions: Default::default(),
            made: false,
        };
        Screen::new(Shell::new(settings, String::new()), String::new(), None)
    }
}

/// A state with a name, which is the one of its picture too.
pub type Scene = (&'static str, fn(&mut Screen));

/// The states that `ui/scripts/shots.sh` makes pictures of. Each begins with the state of a window
/// that has just opened and sets it up without a clock and without chance, so that a picture
/// changes only when the code does.
pub const SCENES: &[Scene] = &[
    ("empty", |_| {}),
    ("parts", |s| s.picture = Picture::Parts),
    ("island-rest", |s| s.island(island_scenes::rest())),
    ("island-compact", |s| s.island(island_scenes::compact())),
    ("island-compact-waits", |s| s.island(island_scenes::compact_waits())),
    ("island-peek", |s| s.island(island_scenes::peek())),
    ("island-act", |s| s.island(island_scenes::act())),
    ("island-act-waits", |s| s.island(island_scenes::act_waits())),
    ("island-ask", |s| s.island(island_scenes::ask_short())),
    ("island-ask-long", |s| s.island(island_scenes::ask_long())),
    ("island-ask-facts", |s| s.island(island_scenes::ask_facts())),
    ("island-ask-title", |s| s.island(island_scenes::ask_title())),
    ("island-ask-secret", |s| s.island(island_scenes::ask_secret())),
    ("island-ask-called", |s| s.island(island_scenes::ask_called())),
    ("island-say", |s| s.island(island_scenes::say())),
    ("island-say-failed", |s| s.island(island_scenes::say_failed())),
    ("island-panel", |s| s.island(island_scenes::panel())),
    ("island-panel-busy", |s| s.island(island_scenes::panel_busy())),
    ("island-panel-title", |s| s.island(island_scenes::panel_title())),
    ("island-panel-setup", |s| s.island(island_scenes::panel_setup())),
    ("window-new", |s| {
        scenes::new(s);
        s.voice.available = true;
    }),
    ("window-pinned", |s| {
        scenes::new(s);
        s.sidebar.order.pins = vec!["chat-c2".into(), "project-/Users/me/Waja".into(), "chat-c4".into()];
        s.sidebar.hover = Some("chat-c1".into());
    }),
    ("window-voice", |s| {
        scenes::new(s);
        s.voice.available = true;
        s.voice.ready = true;
        s.control(super::voice::Control::Listen);
        if let Some(meter) = &mut s.voice.meter {
            meter.live = true;
            meter.partial = "ช่วยสรุปรายงาน sales ของเดือนนี้".into();
            for level in [
                0.02, 0.24, 0.5, 0.07, 0., 0., 0.2, 0.14, 0., 0.05, 0.24, 0.36, 0.03, 0.01, 0.,
            ] {
                meter.push(level, 0.);
            }
        }
    }),
    ("window-picker", scenes::picker),
    ("window-permissions", |s| {
        scenes::new(s);
        s.studio.composer = Some(super::composer::Menu::Permissions);
    }),
    ("window-full-access", scenes::full_access),
    ("window-full-access-360", scenes::full_access),
    ("window-add", |s| {
        scenes::new(s);
        s.studio.composer = Some(super::composer::Menu::Add);
        s.voice.available = true;
    }),
    ("window-modes", |s| {
        scenes::attachments(s);
        s.studio.composer = Some(super::composer::Menu::Mode);
        s.voice.available = true;
    }),
    ("window-team", scenes::team),
    ("window-dashboard", |s| scenes::dashboard(s, 32, Stage::Office)),
    ("window-dashboard-monitor", |s| scenes::dashboard(s, 32, Stage::Monitor)),
    ("window-dashboard-workflow", |s| {
        scenes::dashboard_sample(s, Stage::Workflow)
    }),
    ("window-dashboard-detail-360", |s| {
        scenes::dashboard_sample(s, Stage::Workflow)
    }),
    ("window-dashboard-360", |s| scenes::dashboard(s, 32, Stage::Office)),
    ("window-dashboard-monitor-360", |s| {
        scenes::dashboard(s, 32, Stage::Monitor)
    }),
    ("window-dashboard-workflow-360", |s| {
        scenes::dashboard(s, 32, Stage::Workflow)
    }),
    ("window-dashboard-board", |s| scenes::dashboard(s, 8, Stage::Board)),
    ("window-dashboard-board-room", scenes::rooms::team),
    ("window-dashboard-board-360", |s| scenes::dashboard(s, 8, Stage::Board)),
    ("window-swarm", |s| {
        scenes::new(s);
        s.studio.page = Some(super::studio::View::Team);
        s.studio.preset(&super::studio::TEAMS[0].2);
    }),
    ("window-room", scenes::rooms::room),
    ("window-room-720", scenes::rooms::room),
    ("window-room-mention", scenes::rooms::mention),
    ("window-room-asks", scenes::rooms::asks),
    ("window-room-rests", scenes::rooms::rests),
    ("window-room-new", scenes::rooms::new),
    ("window-room-settings", scenes::rooms::settings),
    ("window-room-settings-720", scenes::rooms::settings),
    ("window-room-settings-360", scenes::rooms::settings),
    ("window-room-settings-look", |s| {
        scenes::rooms::settings_at(s, Shows::Looks)
    }),
    ("window-room-settings-folders", |s| {
        scenes::rooms::settings_at(s, Shows::Folders)
    }),
    ("window-room-settings-history", scenes::rooms::anew),
    ("window-room-compacts", scenes::rooms::compacts),
    ("window-room-clear", scenes::rooms::clears),
    ("window-room-settings-notes", |s| {
        scenes::rooms::remembers(s, Shows::Notes)
    }),
    ("window-room-settings-routines", |s| {
        scenes::rooms::remembers(s, Shows::Routines)
    }),
    ("window-room-schedule", scenes::rooms::schedule),
    ("window-room-silent", scenes::rooms::silent),
    ("window-room-follow-up", scenes::rooms::follow_up),
    ("window-room-team", |s| scenes::rooms::team_there(s, TeamView::Office)),
    ("window-room-team-monitor", |s| {
        scenes::rooms::team_there(s, TeamView::Monitor)
    }),
    ("window-room-team-list", |s| {
        scenes::rooms::team_there(s, TeamView::Rows)
    }),
    ("window-room-thread", scenes::rooms::thread_beside),
    ("window-room-thread-720", scenes::rooms::thread_beside),
    ("window-room-thread-new", scenes::rooms::thread_new),
    ("window-chat-thread", scenes::rooms::thread_of_chat),
    ("window-room-empty", scenes::rooms::empty),
    ("window-room-delete", scenes::rooms::delete),
    ("window-agents", scenes::all_agents),
    ("window-agents-360", scenes::all_agents),
    ("window-agents-none", scenes::no_agents),
    ("window-agents-refused", scenes::agents_refused),
    ("window-agent-gone", scenes::agent_gone),
    ("window-agent-unsent", scenes::agent_unsent),
    ("window-agent-unsent-360", scenes::agent_unsent),
    ("window-agent-new", scenes::agent_new),
    ("window-agent-new-360", scenes::agent_new),
    ("window-agent-claude", scenes::agent_claude),
    ("window-agent-wrong", scenes::agent_wrong),
    ("window-agent", scenes::agent_page),
    ("window-agent-360", scenes::agent_page),
    ("window-agent-memory", scenes::agent_memory),
    ("window-agent-note-changed", scenes::agent_note_changed),
    ("window-agent-delete", scenes::agent_delete),
    ("window-agent-delete-rooms", scenes::agent_delete_rooms),
    ("window-agent-form-apps", scenes::agent_form_apps),
    ("window-market-apps", scenes::market_apps),
    ("window-market-apps-360", scenes::market_apps),
    ("window-market-app", scenes::market_app),
    ("window-market-app-360", scenes::market_app),
    ("window-market-connecting", scenes::market_connecting),
    ("window-market-key", scenes::market_key),
    ("window-market-add-app", scenes::market_add_app),
    ("window-market-agents", scenes::market_agents),
    ("window-market-agents-360", scenes::market_agents),
    ("window-market-review-agent", scenes::market_review_agent),
    ("window-market-review-agent-360", scenes::market_review_agent),
    ("window-agent-asks-apps", scenes::agent_asks_apps),
    ("window-market-skills", scenes::market_skills),
    ("window-market-skills-360", scenes::market_skills),
    ("window-market-review", scenes::market_review),
    ("window-market-review-360", scenes::market_review),
    ("window-market-review-file", scenes::market_review_file),
    ("window-market-refused", scenes::market_refused),
    ("window-market-update-edited", scenes::market_update_edited),
    ("window-skill-form", scenes::skill_form),
    ("window-new-chat-examples", scenes::new),
    ("window-browser", |s| {
        scenes::new(s);
        s.studio.panel = Some(super::panel::Tab::Browser);
    }),
    ("window-answer", scenes::answer),
    ("window-link", scenes::link),
    ("window-steps", scenes::steps),
    ("window-works", scenes::works),
    ("window-edits", scenes::edits),
    ("window-file", scenes::file),
    ("window-thinks", scenes::thinks),
    ("window-progress", |s| scenes::timeline(s, false, true)),
    ("window-plan", scenes::plan),
    ("window-plan-360", scenes::plan),
    ("window-changed", scenes::changed),
    ("window-changed-360", scenes::changed),
    ("window-changes", scenes::changes),
    ("window-office", |s| scenes::crew(s, 32, TeamView::Office)),
    ("window-office-few", |s| scenes::crew(s, 5, TeamView::Office)),
    ("window-office-over", scenes::crew_over),
    ("window-office-360", |s| scenes::crew(s, 32, TeamView::Office)),
    ("window-monitor", |s| scenes::crew(s, 32, TeamView::Monitor)),
    ("window-monitor-360", |s| scenes::crew(s, 5, TeamView::Monitor)),
    ("window-teams", scenes::crew_kept),
    ("window-recap", |s| scenes::timeline(s, true, false)),
    ("window-choices", scenes::choices),
    ("window-questions", scenes::questions),
    ("window-compacting", scenes::compacting),
    ("window-compacted", scenes::compacted),
    ("window-context", scenes::context),
    ("window-context-360", scenes::context),
    ("window-context-part", scenes::context_part),
    ("window-context-raw", scenes::context_raw),
    ("window-context-raw-360", scenes::context_raw),
    ("window-log", |s| scenes::timeline(s, true, true)),
    ("window-asks", scenes::asks),
    ("window-asks-secret", scenes::asks_secret),
    ("window-ask-app", scenes::asks_app),
    ("window-died", scenes::died),
    ("window-error", scenes::error),
    ("window-lost", scenes::lost),
    ("window-terminal", scenes::terminal),
    ("window-copied", scenes::copied),
    ("window-old", scenes::old),
    ("window-trust", scenes::trust),
    ("window-menu", scenes::menu),
    ("window-delete", scenes::delete),
    ("window-to-terminal", scenes::to_terminal),
    ("window-name", scenes::name),
    ("window-list-title", scenes::list),
    ("window-needs", scenes::needs),
    ("window-needs-none", scenes::needs_none),
    ("window-setup-provider", scenes::provider),
    ("window-setup-address", scenes::provider_address),
    ("window-setup-address-failed", scenes::provider_failed),
    ("window-setup-key", scenes::key),
    ("window-setup-key-failed", scenes::key_failed),
    ("window-setup-models", scenes::models),
    ("window-setup-models-search", scenes::models_search),
    ("window-setup-models-failed", scenes::models_failed),
    ("window-setup-folder", scenes::folder),
    ("window-setup-folder-failed", scenes::folder_failed),
    ("window-settings", scenes::settings),
    ("window-settings-look", scenes::settings_look),
    ("window-settings-look-360", scenes::settings_look),
    ("window-settings-failed", scenes::settings_failed),
    ("window-settings-key", scenes::settings_key),
    ("window-settings-key-moves", scenes::key_moves),
    ("window-settings-plans", scenes::plans::plans),
    ("window-settings-plans-none", scenes::plans::none),
    ("window-settings-plans-claude", scenes::plans::claude),
    ("window-settings-plans-claude-360", scenes::plans::claude),
    ("window-settings-plans-claude-off", scenes::plans::claude_off),
    ("window-settings-plans-claude-out", scenes::plans::claude_signed_out),
    ("window-settings-rules", scenes::rules::rules),
    ("window-settings-rules-none", scenes::rules::none),
    ("window-settings-rules-broken", scenes::rules::broken),
    ("window-settings-unread", scenes::rules::unread),
    ("window-unread", scenes::rules::unread_chats),
    ("window-ask-rule", scenes::rules::asks),
    ("window-setup-sign-in", scenes::plans::sign_in),
    ("window-setup-sign-in-waits", scenes::plans::signing_in),
    ("window-setup-sign-in-failed", scenes::plans::not_signed_in),
    ("window-quit", scenes::quit),
    ("window-quit-open", scenes::quit_open),
    ("window-quit-working", scenes::quit_working),
    ("window-quit-schedules", scenes::quit_schedules),
    ("window-key-lost", scenes::key_lost),
    ("window-chat-ceiling", scenes::ceiling),
    ("window-agent-schedules", scenes::agent_schedules),
    ("window-schedule-new", scenes::schedule_new),
    ("window-schedule-new-360", scenes::schedule_wrong),
    ("window-chat-schedule", scenes::chat_schedule),
    ("window-settings-background", scenes::settings_background),
    ("window-settings-background-wrong", scenes::settings_background_wrong),
    ("window-settings-background-360", scenes::settings_background_wrong),
    ("window-broken", |s| s.unfit = Some(Unfit::Files)),
    ("window-not-started", scenes::not_started),
    ("window-answer-760", scenes::answer),
    ("window-works-760", scenes::works),
    ("window-answer-360", scenes::answer),
    ("window-link-360", scenes::link),
    ("window-asks-360", scenes::asks),
    ("window-trust-360", scenes::trust),
    ("window-delete-360", scenes::delete),
    ("window-list-360", scenes::list_narrow),
    ("window-title-360", scenes::title_narrow),
    ("window-needs-360", scenes::needs),
    ("window-setup-address-360", scenes::provider_address),
    ("window-setup-key-360", scenes::key),
    ("window-setup-models-360", scenes::models),
    ("window-setup-folder-360", scenes::folder),
    ("window-settings-360", scenes::settings),
    ("window-settings-key-moves-360", scenes::key_moves),
    ("window-settings-plans-360", scenes::plans::plans),
    ("window-settings-plans-none-360", scenes::plans::none),
    ("window-setup-sign-in-waits-360", scenes::plans::signing_in),
    ("window-settings-rules-360", scenes::rules::rules),
    ("window-settings-rules-none-360", scenes::rules::none),
    ("window-settings-rules-broken-360", scenes::rules::broken),
    ("window-settings-unread-360", scenes::rules::unread),
    ("window-ask-rule-360", scenes::rules::asks),
];

/// The size of the picture of a scene. One whose name ends in a number is as wide as that.
pub fn picture_size(scene: &str) -> (f32, f32) {
    match scene.rsplit('-').next().and_then(|last| last.parse().ok()) {
        Some(width) => (width, 780.0),
        None => (1280.0, 800.0),
    }
}

impl Screen {
    pub fn with_sidebar(mut self, order: SidebarOrder) -> Self {
        self.sidebar.order = order;
        self
    }

    pub fn with_team(mut self, view: TeamView) -> Self {
        self.crew.view = view;
        self
    }

    /// `home` is the folder that is written as `~`.
    pub fn new(shell: Shell, home: String, host: Option<Box<dyn Host>>) -> Screen {
        let mut look = Looks::default();
        look.set_language(shell.settings().language);
        Screen {
            pairing: Pairing::Off,
            pair_generation: 0,
            awake: false,
            awake_failed: false,
            desktop: false,
            updates: Default::default(),
            studio: Default::default(),
            native_title: false,
            voice: super::voice::Voice::default(),
            shell,
            look,
            picture: Picture::None,
            host,
            shortcut: None,
            unfit: None,
            home,
            field: Field::default(),
            room: Default::default(),
            beside: Default::default(),
            follow_ups: Default::default(),
            titles: Default::default(),
            names_known: 0,
            image_zoom: rune_kit::ImageZoom::new(),
            image_preview: None,
            at_end: true,
            far: false,
            decisions: BTreeMap::new(),
            folded_projects: BTreeSet::new(),
            sidebar: side::Sidebar::default(),
            crew: Default::default(),
            copied: Default::default(),
            inspect: Default::default(),
            reduced: Cell::new(false),
            unix: Cell::new(0),
            narrow: Cell::new(false),
            unfolded: BTreeSet::new(),
            open_steps: BTreeSet::new(),
            open_files: BTreeSet::new(),
            beside_files: BTreeSet::new(),
            all_changed: BTreeSet::new(),
            open_prompts: BTreeSet::new(),
            row_is_seen: false,
            lists: false,
            menu: None,
            naming: None,
            sure: None,
            lost_told: false,
            soon: None,
            set_up: SetUp::default(),
            still: Still::default(),
            drawn: 0.0,
            showed: (Page::Chat, None, None, None, false),
            view: Live::new([0.0; 4]),
            told: None,
            note: None,
            worked: None,
        }
    }

    pub fn set_appearance(&mut self, dark: Option<bool>) {
        self.studio.dark = dark;
        if let Some(host) = &mut self.host {
            host.entrance_theme(dark);
            host.browser_theme(dark);
        }
    }

    pub fn desktop(mut self, title: bool) -> Self {
        self.desktop = true;
        self.set_appearance(self.host.as_ref().and_then(|host| host.appearance()));
        self.native_title = title;
        self
    }

    pub fn with_browser(mut self, available: bool) -> Self {
        self.studio.embedded = available;
        self
    }

    // ---- what happens ----

    /// Takes in what happened, also what the user does in the window.
    pub fn on(&mut self, event: Event, tx: &mut Tx) {
        if matches!(event, Event::User(Action::AskQuit)) {
            if self.asks_to_throw_away(tx) {
                return;
            }
            self.keeps_room_texts(tx); // the app waits for a change that is on its way
        }
        match &event {
            Event::User(Action::Stop { slot })
            | Event::Incoming {
                slot,
                what: Incoming::Gone { .. } | Incoming::Message(FromWaja::Done {}),
            } => self.cancel_control(Some(*slot)),
            _ => {}
        }
        let command = match &event {
            Event::Incoming {
                slot,
                what: Incoming::Message(msg @ FromWaja::Browser { .. }),
            } => Some((*slot, msg.clone())),
            _ => None,
        };
        // what the keeper tells of a chat was said before the app came: it is no news, and nothing is
        // opened or read out for it
        let old = match &event {
            Event::Incoming { slot, .. } => self.shell.chat(*slot).is_some_and(crate::chat::Chat::is_joined),
            _ => false,
        };
        let browser_event = match &event {
            Event::Incoming {
                slot,
                what: Incoming::Message(msg @ (FromWaja::Turn { .. } | FromWaja::Read { .. } | FromWaja::Done {})),
            } if self.studio.embedded && !old => Some((*slot, msg.clone())),
            _ => None,
        };
        let done = match &event {
            Event::Incoming {
                slot,
                what: Incoming::Message(FromWaja::Done {}),
            } if !old => Some(*slot),
            _ => None,
        };
        if let Event::Incoming {
            slot,
            what: Incoming::Message(FromWaja::Turn { .. }),
        } = &event
            && dashboard::subject(&self.studio.dashboard, &self.shell).is_some_and(|chat| chat.slot == *slot)
        {
            // its team is another one now
            let room = self.studio.dashboard.room.take();
            self.studio.dashboard = dashboard::Options::about(Some(*slot), room);
        }

        let from = match &event {
            Event::Incoming { slot, what } if !old => Some((*slot, News::of(what), self.failed(*slot))),
            _ => None,
        };
        let goes = matches!(&event, Event::User(action) if goes(action));
        let shows = goes && !matches!(&event, Event::User(Action::Page(Page::Needs | Page::Setup)));
        let to_thread = match &event {
            Event::User(Action::OpenThread { .. }) => true,
            Event::User(Action::Show { slot }) => self.shell.chat(*slot).is_some_and(|chat| chat.thread),
            _ => false,
        };
        if goes {
            self.studio.page = None;
            self.studio.composer = None;
            self.lists = false;
        }
        let (stage, by_user) = (self.stage(), matches!(event, Event::User(_)));
        let (page, shown, row) = (self.shell.page(), self.shell.shown(), side::shown_row(self));
        let room = self.shell.open_room().map(str::to_owned);
        let said = self.said_in_room(&event);
        let was_choosing = shown.and_then(|slot| self.shell.chat(slot)?.choice.as_ref()).is_some();
        let was_asked = self.asked();
        let (agent, worked) = (self.agent_of_page(), self.ends_work_of_page(&event));
        let read = self.notes_of_page();
        let market = self.before_market();
        if let Some(host) = &mut self.host {
            host.on(&mut self.shell, event, tx);
            if let Some(id) = worked {
                host.on(&mut self.shell, Event::User(Action::LoadAgent { id }), tx);
            }
        }
        if let Some((slot, msg)) = browser_event {
            self.preview_event(slot, &msg);
        }
        if let Some((slot, command)) = command {
            self.browser_command(slot, command, tx);
        }
        self.finish_move();
        self.look.set_language(self.shell.settings().language);
        if let Some(slot) = done
            && self.voice.settings.reply
            && !self.voice.active()
            && let Some(answer) = self.shell.chat(slot).and_then(|c| c.read_back.as_deref())
            && let Some(host) = self.host.as_mut()
        {
            host.read_back(answer, self.voice.settings.rate);
        }

        if self.shell.permissions_locked() && matches!(self.studio.composer, Some(super::composer::Menu::Permissions)) {
            self.studio.composer = None;
        }
        self.goes_on(&stage, by_user, tx);
        self.agent_form_goes_on(tx);
        self.agent_page_goes_on(agent, read, tx);
        self.market_goes_on(&market, tx);
        self.comes_to_ask();
        self.background_goes_on();
        self.schedules_go_on(tx);
        self.room_form_goes_on(tx);
        self.room_settings_go_on(tx);
        self.thread_form_goes_on(tx);
        let other_room = self.shell.open_room() != room.as_deref();
        if self.shell.page() != page || self.shell.shown() != shown || other_room {
            self.beside.under = false;
            self.studio.composer = None;
            self.image_preview = None;
            self.cancel_control(None);
            self.studio.panes.cancel_request();
            self.studio.dropping = false;
            self.sidebar.menu = None;
            self.menu = None; // what it hangs on may be gone
        }
        // the chat in use goes to the top of the list, and the list goes with it
        let goes = side::shown_row(self).filter(|goes| row.is_some_and(|row| row != *goes));
        if let Some((_, key)) = goes.filter(|_| self.row_is_seen) {
            tx.scroll_into_view_in("chats-view", key);
        }
        let shell = &self.shell;
        if shows
            && shell.page() == Page::Chat
            && let Some(chat) = shell.shown().and_then(|slot| shell.chat(slot))
        {
            self.folded_projects.remove(&chat.cwd);
        }
        self.decisions.retain(|(slot, id), _| {
            shell
                .chat(*slot)
                .and_then(|c| c.choice.as_ref())
                .is_some_and(|q| q.id == *id)
        });
        self.open_steps.retain(|(slot, _)| shell.chat(*slot).is_some());
        self.open_files.retain(|(slot, ..)| shell.chat(*slot).is_some());
        self.beside_files.retain(|(slot, ..)| shell.chat(*slot).is_some());
        self.all_changed.retain(|(slot, _)| shell.chat(*slot).is_some());
        self.open_prompts.retain(|(slot, _)| shell.chat(*slot).is_some());
        self.unfolded.retain(|(slot, _)| shell.chat(*slot).is_some());
        if let Some((slot, news, failed)) = from
            && let Some(says) = self.news(slot, news, failed)
        {
            tx.announce(says, LiveRegion::Polite);
        }
        if let Some(says) = said {
            tx.announce(says, LiveRegion::Polite);
        }
        let to_thread = to_thread && self.shell.open_thread().is_some();
        if to_thread {
            self.beside.under = false;
            tx.focus_when_shown(super::room::thread::FIELD, tx.by_keys());
        }
        if shows && self.shell.page() == Page::Room && !tx.by_keys() && !to_thread {
            tx.focus_when_shown(super::room::FIELD, false);
        }
        // whoever opens a chat with the keyboard may be on the way to the next one
        let slot = self.shell.shown();
        let choice = slot.and_then(|slot| self.shell.chat(slot)?.choice.as_ref());
        let chose = choice.map(|q| (q.id, q.prompts[0].question.clone()));
        let on_page = self.shell.page() == Page::Chat && self.studio.page.is_none();
        // what takes the place of the field takes the keyboard from it, and from what stood there before
        let there = tx.focused().is_none() || tx.focus_within(dock::PLACE);
        let free = shows || there;
        if let (Some(slot), Some((id, question))) = (slot, &chose)
            && (!was_choosing || shown != Some(slot))
        {
            self.studio.composer = None;
            tx.announce(question.clone(), LiveRegion::Polite);
            if on_page && free {
                super::choice::comes(self, (slot, *id), tx);
            }
        }
        if let Some(super::composer::Menu::Allow(ask)) = self.studio.composer
            && !card::waiting(&self.shell).iter().any(|(_, one)| one.id == ask)
        {
            self.studio.composer = None;
        }
        let asked = self.asked();
        if on_page && asked.is_some() && free && (was_asked != asked || shown != slot) {
            tx.focus_when_shown(dock::CARD, false);
        }
        let opened = shows && !tx.by_keys() && !to_thread;
        let decided = (was_choosing || was_asked.is_some()) && shown == slot && there;
        if on_page
            && chose.is_none()
            && asked.is_none()
            && (opened || decided)
            && slot.is_none_or(|slot| self.shell.writable(slot))
        {
            tx.focus_when_shown(chat::FIELD, false);
        }
    }

    /// The user does something.
    pub(super) fn act(&mut self, action: Action, tx: &mut Tx) {
        self.note = None;
        if goes(&action) && self.asks_before_leaving() {
            self.sure = Some(Sure::Leave(Go::Do(Box::new(action))));
            return;
        }
        self.on(Event::User(action), tx);
    }

    /// Whether the user can connect apps. A picture of the window shows how.
    pub(super) fn connects_apps(&self) -> bool {
        self.host.as_ref().is_none_or(|host| host.connects_apps())
    }

    /// The system did not open an address.
    pub fn link_not_opened(&mut self) {
        let lang = self.shell.settings().language;
        self.note = Some(lang.text(words::LINK_NOT_OPENED).into());
    }

    fn failed(&self, slot: Slot) -> Option<String> {
        let failed = card::failed(self.shell.settings().language, self.shell.chat(slot)?)?;
        Some(format!("{} {}", failed.head, failed.text))
    }

    /// What a screen reader is told when something new has come: whole answers, questions and ends that
    /// were not good, each once. The island tells what belongs to it.
    fn news(&self, slot: Slot, news: News, failed: Option<String>) -> Option<String> {
        let lang = self.shell.settings().language;
        let chat = self.shell.chat(slot).filter(|chat| chat.from == From::Window)?;
        // what is said in a room is told from its board
        let seen = (chat.thread || chat.room.is_none()) && self.sees(slot);
        match news {
            News::Answer(text) if seen => Some(card::plain(&text)).filter(|text| !text.is_empty()),
            News::Question => {
                let question = card::question(lang, chat, chat.asks.last()?.id, &self.home, true)?;
                let title = question.title.as_deref().unwrap_or_default();
                Some(format!(
                    "{}: {title} {}",
                    lang.text(words::NEEDS_YOU),
                    parts::honest(&question.why(lang).join(". "))
                ))
            }
            News::Other if seen => self.failed(slot).filter(|now| failed.as_ref() != Some(now)),
            _ => None,
        }
    }

    // ---- what must not be pressed by accident ----

    /// A button that answers a question. It is where `view` is, unless it belongs to a dialog.
    pub(super) fn careful(&self, button: El, key: &str, view: Option<&Live<Place>>) -> El {
        self.still.watch::<Screen>(button, key.into(), view)
    }

    /// Whether a press on such a button is meant for it.
    pub(super) fn is_meant(&self, key: &str, tx: &Tx) -> bool {
        self.still.is_meant(key, tx.clock(), tx)
    }

    /// Counts how long the turns of the shown chat and of the thread beside it take, and comes back with the
    /// next second. Whether a time is another one than before.
    fn count(&mut self, tx: &mut Tx) -> bool {
        let worked = self.counted(self.shell.shown(), tx);
        let beside = self.counted(self.thread_here(), tx);
        let before = (self.worked, self.beside.worked);
        (self.worked, self.beside.worked) = (worked, beside);
        before != (worked, beside)
    }

    /// How many seconds the turn of a chat has taken. Nothing is counted while the user is waited for.
    fn counted(&self, slot: Option<Slot>, tx: &mut Tx) -> Option<u64> {
        let time = self.host.as_ref().and_then(|host| host.visible_time());
        let chat = slot.and_then(|slot| self.shell.chat(slot));
        let since = match chat.filter(|chat| !crate::card::waits(chat)).map(|chat| &chat.work) {
            Some(crate::chat::Work::Busy { since, .. }) => Some(*since),
            _ => None,
        };
        let worked = time.zip(since).map(|(now, since)| (now - since).clamp(0.0, 1e9));
        if let Some(worked) = worked {
            tx.wake_at(tx.clock() + 1.0 - worked.fract());
        }
        worked.map(|worked| worked as u64).filter(|worked| *worked > 0)
    }

    /// Looks where the buttons are.
    fn look(&mut self, tx: &Tx) {
        let now = tx.clock();
        let room = self.shell.open_room().map(str::to_owned);
        let shows = (
            self.shell.page(),
            self.shell.shown(),
            room,
            self.thread_here(),
            self.lists,
        );
        if self.showed != shows {
            self.still.turns(now);
            self.showed = shows;
        }
        let asks = self.sure_buttons();
        let lies_over = self.studio.composer.is_some()
            || self.list_menu().is_some()
            || self.open_menu().is_some()
            || asks.is_some()
            || !tx.window_visible();
        let (forms, room) = (&self.studio.schedule, self.room.covers());
        self.still.look(self.drawn, now, |key| {
            let covered = lies_over && !asks.is_some_and(|asks| asks.contains(&key)) && !dock::in_list(key);
            covered || forms.covers(key) || room
        });
        self.drawn = now;
    }

    /// How many groups of steps and how many buttons it keeps something about, for the tests.
    #[doc(hidden)]
    pub fn remembers(&self) -> (usize, usize) {
        (
            self.unfolded.len() + self.open_steps.len() + self.open_files.len() + self.open_prompts.len(),
            self.still.count(),
        )
    }

    /// Opens an address. Whoever sees it has been shown where it leads. A screen reader says only the
    /// words of a link, so its first press tells the address, and the second one opens it.
    pub(super) fn open_link(&mut self, url: &str, tx: &mut Tx) {
        let lang = self.shell.settings().language;
        let heard = tx.press_point().is_none() && !tx.by_keys();
        if heard && self.told.as_deref() != Some(url) {
            self.told = Some(url.into());
            let goes = link::shown(link::Inside::of(url).map_or(url, link::Inside::name));
            tx.announce(lang.link_goes(&goes), LiveRegion::Assertive);
            return;
        }
        self.told = None;
        if let Some(inside) = link::Inside::of(url) {
            let shown = match inside {
                link::Inside::File(path, line) => self.open_file(path, line),
                link::Inside::Named(name, line) => self.open_named(name, line),
            };
            if !shown {
                self.link_not_opened();
            }
            return;
        }
        if self.studio.external_links || !self.preview(url) {
            self.act(Action::OpenLink { url: url.into() }, tx);
        }
    }

    /// Something is done, and what comes next is a message. Only a key shows where the keyboard is.
    pub(super) fn back_to_field(&self, tx: &mut Tx) {
        if self.thread_here().is_some() && tx.focus_within(super::room::thread::PANE) {
            return tx.focus_when_shown(super::room::thread::FIELD, tx.by_keys());
        }
        if self.shell.page() == Page::Room {
            return tx.focus_when_shown(super::room::FIELD, tx.by_keys());
        }
        let chat = self.shell.shown().and_then(|slot| self.shell.chat(slot));
        if let Some(q) = chat.and_then(|chat| chat.choice.as_ref()) {
            super::choice::takes_keys(self, (chat.map_or(0, |chat| chat.slot), q.id), tx);
        } else if self.asked().is_some() {
            tx.focus_when_shown(dock::CARD, false);
        } else {
            tx.focus_when_shown(chat::FIELD, tx.by_keys());
        }
    }

    /// The same on any page, for a button that is seen on several. A click leaves the keyboard where it
    /// is: the next question may be on its way.
    pub(super) fn leaves_button(&self, tx: &mut Tx) {
        match self.shell.page() {
            _ if !tx.by_keys() => {}
            Page::Chat | Page::Room => self.back_to_field(tx),
            Page::Needs => tx.focus_when_shown(needs::PAGE, false),
            Page::Setup => {}
        }
    }

    fn island(&mut self, shown: Shown) {
        self.picture = Picture::Island(Box::new(island_scenes::screen(shown)));
    }
}

/// Whether the window shows something else then.
fn goes(action: &Action) -> bool {
    matches!(
        action,
        Action::Show { .. }
            | Action::Pick { .. }
            | Action::NewChat { .. }
            | Action::NewProjectChat { .. }
            | Action::NewAgentChat { .. }
            | Action::OpenRoom { .. }
            | Action::OpenThread { .. }
            | Action::Page(_)
    )
}

/// What came from `waja`, for a screen reader.
enum News {
    Answer(String),
    Question,
    Other,
}

impl News {
    fn of(what: &Incoming) -> News {
        match what {
            Incoming::Message(FromWaja::Assistant { text }) => News::Answer(text.clone()),
            Incoming::Message(FromWaja::Ask(_)) => News::Question,
            _ => News::Other,
        }
    }
}

// ---- the field ----

/// What is typed for the chat in the window. The shell has the text of every chat; here is what it does
/// not know, the caret and what is being composed.
#[derive(Default)]
pub(super) struct Field {
    slot: Option<Slot>,
    edit: TextEdit,
    /// The text as the shell had it last.
    text: String,
}

impl Screen {
    /// Another one, when the window shows another chat by now or its text was sent.
    fn other_field(&self) -> Option<Field> {
        let slot = self.shell.shown();
        let text = self.shell.draft(slot);
        (slot != self.field.slot || text != self.field.text).then(|| {
            let mut edit = TextEdit::new(text);
            edit.focused = self.field.edit.focused;
            Field {
                slot,
                edit,
                text: text.into(),
            }
        })
    }

    /// What the field shows.
    pub(super) fn typed<R>(&self, show: impl FnOnce(&TextEdit) -> R) -> R {
        let other = self.other_field();
        show(&other.as_ref().unwrap_or(&self.field).edit)
    }

    pub(super) fn edit(&mut self) -> &mut TextEdit {
        if let Some(other) = self.other_field() {
            self.field = other;
        }
        &mut self.field.edit
    }

    pub(super) fn has_typed(&mut self, tx: &mut Tx) {
        self.studio.composer = None;
        let text = self.field.edit.text.clone();
        self.field.text.clone_from(&text);
        let slot = self.field.slot;
        self.on(Event::User(Action::Type { slot, text }), tx);
    }

    pub(super) fn send(&mut self, tx: &mut Tx) {
        if self.shell.draft(self.shell.shown()).trim().is_empty() && self.shell.composer().files.is_empty() {
            return;
        }
        self.studio.composer = None;
        self.act(Action::Send { from: From::Window }, tx);
        if let Some(slot) = self.shell.shown() {
            tx.scroll_to_bottom(chat::log(slot));
        }
    }
}

// ---- what is drawn ----

pub fn window(s: &Screen, cx: &mut Cx<Screen>) -> El {
    let look = s.look.of(s.studio.dark.unwrap_or(cx.system_dark()));
    look.window.begin(cx);
    s.reduced.set(cx.is_reduced_motion());
    s.unix.set(cx.unix_ms().div_euclid(1000));
    if setup::preferences::plans::sees_plans(s) {
        // what is said of times there goes on by the minute
        cx.wake_at_unix((cx.unix_ms().div_euclid(60_000) + 1) * 60_000);
    }
    let page = match &s.picture {
        Picture::None => match &s.unfit {
            Some(unfit) => unfit::page(unfit, &look.window, cx),
            None => app(s, look, cx),
        },
        Picture::Parts => sheet::view(look),
        Picture::Island(island) => {
            let mut inner = cx.retype();
            let desk = island_scenes::desk(island, look, cx.system_dark(), &mut inner);
            cx.absorb(inner);
            desk
        }
    };
    let wide = cx.window_size().0;
    let alone = s.voice.open || (s.shell.page() == Page::Setup && !s.shell.leads()) || s.unfit.is_some();
    let headless = super::panel::sidebar_width(s, wide) == 0.
        && !super::panel::native_browser(s)
        && !super::panel::head_at_edge(s, wide);
    col()
        .key("window")
        .w_full()
        .h_full()
        .fill(look.window.paper)
        .children((s.native_title && (alone || headless)).then(|| {
            let title = row().w_full().h(48.0).window_drag();
            if alone || wide < NARROW {
                title
            } else {
                title.fill(look.side.paper)
            }
        }))
        .child(page.grow(1.0).h(0.0).min_h(0.0))
}

fn app(s: &Screen, look: &Look, cx: &mut Cx<Screen>) -> El {
    cx.keyboard_focus_only(); // a click leaves no button behind that a key would press
    cx.no_focus_rescue(); // nor does one that goes away hand the keyboard to its neighbour
    cx.press_on_return();
    cx.help_look(look.window.help(cx.window_size().0));
    let narrow = cx.window_size().0 < NARROW;
    s.narrow.set(narrow);
    let sidebar = super::panel::sidebar_width(s, cx.window_size().0);
    let on = &look.window;
    let all = if s.voice.open {
        super::voice::page(s, on, cx.window_size().0)
    } else if s.shell.page() == Page::Setup && !s.shell.leads() {
        setup::page(s, on.kit.dark, cx.window_size().0, narrow)
    } else {
        let dark = look.window.kit.dark;
        let size = cx.window_size();
        let page = match s.shell.page() {
            Page::Chat | Page::Room if narrow && s.lists => side::lists(s, look, dark),
            Page::Chat if let Some(view) = s.studio.page => {
                let top = if !narrow {
                    2. * super::panel::SHELL
                } else if s.native_title {
                    108.
                } else {
                    60.
                };
                super::studio::page(s, on, view, size.0, size.1 - top)
            }
            Page::Chat | Page::Room => super::panel::layout(s, look, size, narrow, cx.hover_none()),
            Page::Needs => needs::page(s, look, size),
            Page::Setup => setup::page(s, dark, size.0, narrow),
        };
        let page = col().key("page").grow(1.0).child(page);
        let all = if narrow {
            col()
                .children((!s.studio.panes.full && !super::panel::native_browser(s)).then(|| side::top(s, look)))
                .child(page.w_full().min_h(0.0))
        } else {
            let left = (sidebar > 0.).then(|| side::side(s, look, dark, sidebar));
            let handle = super::panel::left_handle(s, &look.side, size.0, sidebar);
            // the pages other than a chat and a room are one sheet each
            let shares = s.shell.page() == Page::Room || (s.shell.page() == Page::Chat && s.studio.page.is_none());
            let page = if shares {
                page.w(0.0).h_full()
            } else {
                let shell = super::panel::SHELL;
                let page = super::panel::sheet(on, page).grow(1.).w(0.).h_full();
                row().grow(1.).w(0.).h_full().padding(shell).child(page)
            };
            row().fill(look.side.paper).children(left).children(handle).child(page)
        };
        all.w_full().h_full()
    };
    let mut over = vec![];
    setup::overlay(s, on, cx, &mut over);
    super::composer::overlay(s, on, &mut over);
    super::room::overlay(s, on, &mut over);
    super::agents::overlay(s, on, &mut over);
    side::overlay(s, on, &mut over);
    sure::menu(s, on, &mut over);
    super::schedule::dialog(s, on, &mut over);
    super::room::dialog(s, on, &mut over);
    super::updates::dialog(s, on, &mut over);
    super::market::dialog(s, on, cx.window_size(), &mut over);
    sure::dialog(s, on, &mut over);
    super::context::raw::dialog(s, on, cx.window_size(), &mut over);
    super::image_preview::dialog(s, on, cx.window_size(), cx.is_reduced_motion(), &mut over);
    let all = still::hears::<Screen>(all);
    still::hears_keys::<Screen>(col().w_full().h_full().child(all).children(over))
}

impl Knows for Screen {
    fn still(&mut self) -> &mut Still {
        &mut self.still
    }
}

/// Rune calls it at the beginning of each frame. Whoever sets another one calls this from there.
pub fn poll(s: &mut Screen, now: f64, tx: &mut Tx) -> bool {
    s.look(tx);
    if s.host.is_none() {
        return false;
    }
    let changed = s.copied.poll(tx) | super::choice::poll(s, tx) | super::crew::poll(s, tx);
    s.request_follow_up();
    s.request_titles();
    let zoom = s.image_preview.is_some() && s.image_zoom.poll(now, tx);
    let counts = s.count(tx);
    let reads = s.reads_room();
    s.poll_updates(tx) || changed || zoom || counts || reads
}

/// The keys that nothing in the window has taken.
fn on_key(s: &mut Screen, event: &KeyEvent, tx: &mut Tx) -> bool {
    if event.key == rune::Key::Escape && s.close_raw() {
        return true;
    }
    if event.key == rune::Key::Escape && s.image_preview.take().is_some() {
        s.back_to_field(tx);
        return true;
    }
    if s.voice.active() && event.key == rune::Key::Escape {
        s.control(super::voice::Control::Cancel);
        return true;
    }
    if event.key == rune::Key::Escape && s.studio.composer.take().is_some() {
        s.back_to_field(tx);
        return true;
    }
    if event.key == rune::Key::Escape && setup::escape(s, tx) {
        return true;
    }
    if event.key == rune::Key::Escape && (s.escapes_agent_form(tx) || s.escapes_skill(tx)) {
        return true;
    }
    if event.key == rune::Key::Escape && s.studio.panes.full {
        s.studio.panes.full = false;
        s.back_to_field(tx);
        return true;
    }
    if event.key == rune::Key::Escape && s.panel_here() == Some(super::panel::Tab::Room) {
        s.leaves_room_settings(tx);
        return true;
    }
    if event.key == rune::Key::Escape && s.panel_here().is_some() {
        s.close_panel();
        s.back_to_field(tx);
        return true;
    }
    if super::choice::shortcut(s, event, tx) {
        return true;
    }
    if event.key == rune::Key::Escape && s.thread_here().is_some() {
        s.close_thread(tx);
        return true;
    }
    // as in opencode's app: the button that stops the work gives way to the one that sends
    if event.key == rune::Key::Escape
        && s.shell.page() == Page::Chat
        && s.studio.page.is_none()
        && let Some(chat) = s.shell.shown().and_then(|slot| s.shell.chat(slot))
        && matches!(chat.work, crate::chat::Work::Busy { .. })
    {
        let slot = chat.slot;
        s.act(Action::Stop { slot }, tx);
        s.back_to_field(tx);
        return true;
    }
    still::stray_key(s, event, tx);
    false
}

/// The program of the window, for the desktop and the web to run.
pub fn spec() -> AppSpec<Screen> {
    look::letters();
    AppSpec {
        min_size: Some(SMALLEST),
        scenes: SCENES,
        fonts: look::FONTS,
        families: look::FAMILIES,
        poll: Some(poll),
        on_key: Some(on_key),
        setup: Some(super::crew::wakes),
        ..AppSpec::new(words::TITLE, SIZE, Screen::default, window)
    }
}
