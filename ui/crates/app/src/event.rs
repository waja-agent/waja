//! What goes into [`Shell::on`](crate::shell::Shell::on) and what comes out of it.

use waja_protocol::keeper::{KeeperSettings, ToKeeper};
use waja_protocol::{Add, AgentSave, Allow, AppSet, RoomSave, SkillSave, ToWaja};

use crate::chat::{From, Slot};
use crate::port::{AgentOrder, Call, ConnectApp, Incoming, Open, RoomEdit, RoomNews, ScheduleOrder, Secret, Tied};
use crate::shell::{Background, Places, Settings, Wanted, Whose};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Chat,
    /// The room that was opened last.
    Room,
    /// Everything that waits for an answer.
    Needs,
    Setup,
}

/// What has to be there before a message can be sent, in the order in which the user is asked for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// Who serves the models, and the address.
    Provider,
    Key,
    Model,
    /// The folder of new chats, confirmed by the user.
    Folder,
}

/// What a thread begins from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ThreadFrom {
    /// A line of a board.
    Room { room: String, seq: u64 },
    /// A message in the chat of an agent.
    Chat { slot: Slot, quote: String },
}

/// Something that happened.
#[derive(Debug)]
pub enum Event {
    /// The app is there.
    Started,
    /// The program of a chat says something. When it could not be started, it is gone, and why is
    /// what it said.
    Incoming {
        slot: Slot,
        what: Incoming,
    },
    /// The page where the user signs in to the app of an [`Effect::ConnectApp`].
    Visit {
        call: u64,
        url: String,
    },
    /// The answer to [`Effect::Call`], and to [`Effect::ConnectApp`].
    Called {
        call: u64,
        result: Result<String, String>,
    },
    /// The answer to [`Effect::MakeFolder`]: the folder is there now, or why not.
    FolderMade {
        path: String,
        result: Result<(), String>,
    },
    /// How the app stands to the keeper now, and what the keeper holds.
    Tied(Tied),
    /// This app has no keeper, and none will come.
    NoKeeper,
    /// What there is to tell of the rooms, also why an [`Effect::Room`] was not carried out.
    Rooms(RoomNews),
    User(Action),
    /// Time went by. Once a second is enough.
    Tick,
}

/// Something the user does.
#[derive(Debug)]
pub enum Action {
    SetPermission(waja_protocol::PermissionMode),
    /// The user explicitly confirmed Full access for this running task.
    ConfirmFullAccess {
        slot: Slot,
        generation: u64,
    },
    SetLanguage(crate::language::Language),
    SetCompactAt(u8),
    Compact {
        slot: Slot,
    },
    /// Takes back what a turn of `waja` did to files, or does it again.
    Undo {
        slot: Slot,
        turn: String,
    },
    LoadModels,
    /// Asks for the pieces of the last request of a chat, or for the text of the one at a place.
    LoadRequest {
        slot: Slot,
        at: Option<u64>,
    },
    CopyText(String),
    /// An explicit edit to the mode or local attachments of one window draft.
    Compose {
        slot: Option<Slot>,
        options: waja_protocol::Compose,
    },
    /// How hard the model of a draft is to think. New chats with that model go on with it. `None` leaves it
    /// to the model.
    SetEffort {
        slot: Option<Slot>,
        effort: Option<String>,
    },
    /// The text of a field is this now. Without a slot it is the field of a chat that is not there
    /// yet.
    Type {
        slot: Option<Slot>,
        text: String,
    },
    /// The text of the field of the island is this now.
    TypeIsland {
        text: String,
    },
    /// Sends what was typed: from the island to the chat of
    /// [`island_chat`](crate::shell::Shell::island_chat), from the window to the one it shows, and
    /// to a new one when there is none.
    Send {
        from: From,
    },
    /// The review button alone constructs this. Never enters the approval path.
    SendVoice {
        slot: Option<Slot>,
        text: String,
        hints: Vec<waja_protocol::Hint>,
    },
    /// Sends a lost message again.
    SendAgain {
        slot: Slot,
        id: u64,
    },
    /// Begins a chat, in the folder `cwd` or the one of the settings. Until its first message it can
    /// be called again with another folder.
    NewChat {
        from: From,
        cwd: Option<String>,
    },
    /// Start with an empty composer, keeping other drafts in their own folders.
    NewProjectChat {
        cwd: String,
    },
    /// Shows a saved chat in the window.
    Pick {
        chat: String,
    },
    /// Shows a chat that the app has, also one that `waja` does not know yet.
    Show {
        slot: Slot,
    },
    /// Gives another folder to a chat that `waja` does not know yet.
    SetChatFolder {
        slot: Slot,
        path: String,
    },
    /// Ends the program of a chat that has old settings, whatever runs in its terminals. The next
    /// message starts one with the new ones.
    Renew {
        slot: Slot,
    },
    BrowserResult {
        slot: Slot,
        id: u64,
        ok: bool,
        text: String,
    },
    Choose {
        slot: Slot,
        question: u64,
        /// One for each question that was asked at once, or only one that skips all.
        replies: Vec<waja_protocol::Selection>,
    },
    Answer {
        slot: Slot,
        ask: u64,
        allow: Allow,
    },
    Stop {
        slot: Slot,
    },
    /// Goes on with a turn that broke off.
    GoOn {
        slot: Slot,
    },
    Rename {
        chat: String,
        title: String,
    },
    Move {
        chat: String,
        folder: String,
    },
    Delete {
        chat: String,
    },
    LoadAgents,
    /// Asks for everything about one agent, and for the skills it can be given.
    LoadAgent {
        id: String,
    },
    /// Asks for the skills that an agent can be given.
    LoadSkills,
    SaveAgent {
        id: Option<String>,
        save: AgentSave,
    },
    OrderAgent {
        id: String,
        what: AgentOrder,
    },
    Release {
        chat: String,
    },
    LoadSchedules,
    /// Sets or takes away a message that is sent by itself.
    Schedule {
        whose: Whose,
        order: ScheduleOrder,
    },
    /// Asks which apps there are.
    LoadApps,
    /// Asks for everything about one app. With `fresh` its server tells its tools again, too.
    LoadApp {
        id: String,
        fresh: bool,
    },
    ConnectApp(ConnectApp),
    /// Gives up the connection of this app, or without one of that at an address of the user.
    StopConnect {
        app: Option<String>,
    },
    SetApp {
        id: String,
        set: AppSet,
    },
    DisconnectApp {
        id: String,
    },
    /// Asks each plan of the user for what is left of it.
    ReadQuota,
    /// Asks for the permission rules that hold in the folder for new chats.
    ReadRules,
    /// Signs in to a provider that takes no key. The user does that in the browser.
    SignIn {
        provider: String,
    },
    StopSignIn,
    SignOut {
        provider: String,
    },
    /// Lets agents work with the Claude Code of the user, or does not.
    LetClaude {
        on: bool,
    },
    /// The user has read that Waja asks before the tools of apps are used.
    KnowApps,
    /// Asks which packages and which skills there are, and now and then whether there are newer ones.
    LoadLibrary,
    /// Asks the sources of the packages again whether they have newer ones.
    LookForNews,
    /// Looks at a package. Nothing is added by that.
    CheckPackage(Wanted),
    /// Gives up what is looked at.
    DropCheck,
    /// Adds what was looked at.
    AddPackage(Add),
    /// Asks for everything about one skill.
    LoadSkill {
        name: String,
    },
    /// Saves a form as a new skill, or as the skill `name`.
    SaveSkill {
        name: Option<String>,
        save: SkillSave,
    },
    RemoveSkill {
        name: String,
    },
    /// Goes on with Waja in a chat that `waja` does not know yet, whose agent is gone or broken.
    LeaveAgent {
        slot: Slot,
    },
    /// A new chat of the window with this agent.
    NewAgentChat {
        agent: String,
    },
    LoadRooms,
    /// Shows a room in the window.
    OpenRoom {
        room: String,
    },
    /// Asks for the lines before those that are there.
    EarlierLines {
        room: String,
    },
    /// Saves a form as a new room, or as the room `id`.
    SaveRoom {
        id: Option<String>,
        save: RoomSave,
    },
    /// Ends all that goes on in a room, and deletes it.
    DeleteRoom {
        room: String,
    },
    /// The text of the field of a room is this now.
    TypeInRoom {
        room: String,
        text: String,
    },
    /// Sends it to those that it calls. It stays in the field until it stands on the board.
    SayInRoom {
        room: String,
    },
    StopRoom {
        room: String,
    },
    /// Those that still owe an answer begin again.
    GoOnRoom {
        room: String,
    },
    /// What comes of an agent that has not answered another one: it is asked `again`, or that one goes on
    /// without it.
    AnswerRoom {
        room: String,
        agent: String,
        again: bool,
    },
    /// Begins a new conversation in a room, of which its agents know nothing yet.
    RenewRoom {
        room: String,
    },
    /// Has each agent of a room keep a summary in the place of its conversation.
    CompactRoom {
        room: String,
    },
    /// Deletes for good what was said in a room.
    ClearRoom {
        room: String,
    },
    /// Reads a room again.
    LoadRoom {
        room: String,
    },
    /// Changes its memory, or what comes there by itself.
    EditRoom {
        room: String,
        what: RoomEdit,
    },
    /// Gives an agent a task that begins from something that was said. It opens as soon as it is there.
    BeginThread {
        from: ThreadFrom,
        agent: String,
        title: String,
        text: String,
    },
    /// Shows a thread beside its room or its chat.
    OpenThread {
        thread: String,
    },
    CloseThread,
    /// Sends what stands in the field of a chat that is not the one in the window.
    SendIn {
        slot: Slot,
    },
    /// Asks the program of a chat what runs in its terminals. The user is about to be asked whether it may
    /// end: see [`Chat::is_looked_at`](crate::chat::Chat::is_looked_at).
    Look {
        slot: Slot,
    },
    /// Goes on with a chat in a terminal. One that works, or in which something runs, is asked about
    /// first.
    ToTerminal {
        slot: Slot,
    },
    /// The same, when the user wants it although the chat works.
    ToTerminalNow {
        slot: Slot,
    },
    Trust {
        folder: String,
        on: bool,
    },
    /// Chooses a provider. Nothing is done when its key would go to another place by that: see
    /// [`Shell::key_moves`](crate::shell::Shell::key_moves).
    SetProvider {
        name: String,
        url: String,
    },
    /// The same for an address to which the key that is set would go for the first time. The user has been
    /// asked: `key` is a new one for that place, and without it the old one may go there.
    MoveProvider {
        name: String,
        url: String,
        key: Option<Secret>,
    },
    /// The key that is set may go to the address that `waja` has now.
    KeepKey,
    SetKey {
        provider: String,
        key: Secret,
    },
    SetModel {
        id: String,
    },
    /// The user has confirmed the folder of new chats. It is made first, if it is not there.
    SetFolder {
        path: String,
    },
    /// The model has found a name for a chat that the user gave none.
    Title {
        slot: Slot,
        title: String,
    },
    /// Opens an address that stands in a text, if it is one of those that are opened.
    OpenLink {
        url: String,
    },
    /// Opens a page of the window. The one of the setup asks for what it shows, each time.
    Page(Page),
    /// The user wants to quit. When something works or was left running they are asked first.
    AskQuit,
    /// The same, to begin again as another version. What the user has chosen for quitting is not meant for
    /// it: work is asked about, and nothing else.
    QuitToUpdate,
    /// What goes on when the app is gone.
    SetBackground(Background),
    /// Ends the work that goes on although nobody can talk with it. Nothing happens to any other.
    StopAll,
    /// Quits, and nothing goes on.
    Quit,
    /// Quits, and the keeper goes on. Without one it is [`Action::Quit`].
    QuitKeeping,
}

/// Something to be done, in the order given.
#[derive(Debug)]
pub enum Effect {
    /// Starts a program for a chat that has none. When that fails, the reason comes back as its end:
    /// [`Incoming::Gone`].
    Open {
        slot: Slot,
        open: Open,
    },
    /// Takes over the program that the keeper holds under this number. It takes the place of an
    /// [`Effect::Open`]: when that fails, [`Incoming::Gone`] comes too.
    Attach {
        slot: Slot,
        key: u64,
        at: Option<u64>,
    },
    /// Only for a chat that is open. After an `Open` that failed there is nobody to send it to.
    Send {
        slot: Slot,
        message: ToWaja,
    },
    Close {
        slot: Slot,
    },
    /// Runs a short command in the folder `cwd` and gives its answer back as [`Event::Called`]. Those
    /// that change something run in the order given, as [`Port::call`](crate::port::Port::call) does
    /// it: a key is not kept here, so it cannot wait here.
    Call {
        call: u64,
        what: Call,
        cwd: String,
    },
    /// Connects an app, as [`Port::connect_app`](crate::port::Port::connect_app) does it. The page to sign
    /// in comes back as [`Event::Visit`], the end as [`Event::Called`].
    ConnectApp {
        call: u64,
        order: ConnectApp,
        cwd: String,
    },
    /// Gives such a connection up. Nothing comes of it any more.
    StopConnect {
        call: u64,
    },
    /// Makes a folder of the user, with those above it, and gives the answer back as
    /// [`Event::FolderMade`]. One that is there already is fine.
    MakeFolder {
        path: String,
    },
    /// The app has other settings now, and these are to be there when it starts again.
    Keep(Settings),
    /// Puts a text on the clipboard.
    Copy(String),
    /// Opens an address of the web or of mail in the program of the user for it.
    OpenLink(String),
    /// The window is wanted on the screen. It may be there already.
    ShowWindow,
    /// The providers whose key may not go to their address yet, each with the place that it was given for.
    /// They are to be there when the app starts again: see [`Shell::with_places`](crate::shell::Shell).
    KeepPlaces(Places),
    /// Asks the user whether to quit while so many chats are `working`, or something runs on in the
    /// terminals of others that was left `open` there, and then for [`Action::Quit`] or, with a keeper,
    /// [`Action::QuitKeeping`]. When neither is so it only tells them that so many `schedules` go on.
    AskQuit {
        working: usize,
        open: bool,
        schedules: usize,
    },
    /// Asks the user whether to stop the chat, and then for [`Action::ToTerminalNow`].
    AskToTerminal {
        slot: Slot,
    },
    /// The keeper is to look at the schedules again.
    SchedulesChanged,
    /// Says something about the rooms to whoever runs them, as [`Port::room`](crate::port::Port::room) does
    /// it. When nobody was told, the reason comes back as [`RoomNews::Refused`].
    Room(ToKeeper),
    /// Leaves the keeper alone with the chats: no link closes its chat from now on.
    HangUp,
    /// Has the keeper end every chat, also those that are not here.
    StopAll,
    /// Every program is gone, or left to the keeper: the app ends.
    Quit,
}

/// What an event brings along for the chats, and what is to be done for it.
pub(crate) struct Way {
    pub now: f64,
    /// Whether a program that starts now asks before every step.
    pub every: bool,
    pub compact_at: Option<u8>,
    pub permissions: waja_protocol::Permissions,
    /// What the keeper does while no app is there.
    pub keeper: KeeperSettings,
    /// The next number; none is given twice.
    pub next: u64,
    pub effects: Vec<Effect>,
}

impl Way {
    pub fn number(&mut self) -> u64 {
        self.next += 1;
        self.next - 1
    }
}
