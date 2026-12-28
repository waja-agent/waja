//! What the screens need of `waja`: a link to each open chat, and short commands beside them. The
//! program that hosts the screens brings its own [`Port`].

use std::fmt;
use std::sync::Arc;

use rune::SecretString;
use waja_protocol::keeper::{Ceiling, Held, KeeperSettings, Rights, ToKeeper};
use waja_protocol::{Add, AgentNote, AgentSave, AppSet, BoardLine, FromWaja, RoomNow, RoomSave, SkillSave, ToWaja};

use crate::words;

/// The chat a [`Link`] is opened for.
#[derive(Clone, Debug, PartialEq)]
pub struct Open {
    /// The id of a saved chat; without one a new chat begins.
    pub chat: Option<String>,
    /// The folder `waja` runs in.
    pub cwd: String,
    /// Whether `waja` asks before every call, not only before one that may change something.
    pub every: bool,
    pub permissions: waja_protocol::Permissions,
    /// The agent of a new chat. A saved one has its own.
    pub agent: Option<String>,
    /// Whether it is of a room or a thread. Only whoever runs the rooms may have those open.
    pub rooms: bool,
}

/// What comes from an open chat.
#[derive(Clone, Debug, PartialEq)]
pub enum Incoming {
    Message(FromWaja),
    /// In what the keeper tells of a chat that is attached: a message that an app sent there before.
    Sent(ToWaja),
    /// All that was said before is told; what follows happens now.
    Caught {
        /// How long the last turn has worked by now, or took, in seconds.
        worked: Option<f64>,
    },
    /// Nothing was attached: its last turn begins at another place by now. The link does nothing.
    Moved {
        at: Option<u64>,
    },
    /// The keeper has stopped its last turn, while no app was there.
    Limit(Ceiling),
    /// The program of the chat has ended. It comes once, behind every message. The link may be kept:
    /// it does nothing any more.
    Gone {
        /// The last error it told on stderr, without the `Error: ` in front.
        said: Option<String>,
    },
}

/// Takes what comes from an open chat, on any thread.
pub type Sink = Arc<dyn Fn(Incoming) + Send + Sync>;

/// An open chat. Both methods return at once. Dropping the link closes it.
pub trait Link: Send {
    /// Sends a message. One that the program does not live to read is lost; then [`Incoming::Gone`]
    /// comes.
    fn send(&self, message: &ToWaja);
    /// Ends the program of the chat, behind the messages that were sent. [`Incoming::Gone`] tells
    /// when it is done.
    fn close(&self);
}

/// Whether the work goes on when the app is gone.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tie {
    /// The programs of the chats end with the app.
    #[default]
    Alone,
    /// The keeper holds them.
    Kept,
    /// There is a keeper, and it does not know this app: so much goes on there. The programs that the app
    /// starts now end with it. Once that keeper has ended, by itself or by [`Port::stop_all`], another one
    /// takes its place.
    Refused { working: u64, waiting: u64 },
}

/// How the app stands to the keeper, and the chats that the keeper holds.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tied {
    pub tie: Tie,
    pub held: Vec<Held>,
}

/// Who runs the rooms.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RoomsIn {
    /// The keeper: they go on when the app is gone.
    Keeper,
    /// One of a Waja from before, which does not follow what is set for a room.
    OldKeeper,
    /// A program of the app, with which they end.
    App,
    /// Nobody now, for this reason.
    Nowhere(String),
}

/// What there is to tell of the rooms.
#[derive(Clone, Debug, PartialEq)]
pub enum RoomNews {
    /// Who runs them from now on. Whoever ran them before is gone: what the rooms are is to be read again.
    In(RoomsIn),
    /// All those in which something goes on, or somebody still owes an answer.
    Now(Vec<RoomNow>),
    Line {
        room: String,
        line: BoardLine,
    },
    Closed {
        room: String,
    },
    /// Nothing that was told of what was said there counts any more: it is to be read again.
    Changed {
        room: String,
    },
    /// An order was not carried out.
    Refused {
        room: Option<String>,
        text: String,
    },
    /// A thread that the user began has its chat now.
    ThreadBegan {
        room: Option<String>,
        chat: Option<String>,
        thread: String,
    },
}

/// The key of a provider or of an app on its way to `waja`. It is not printed, and it is wiped out of the memory
/// when it has arrived.
pub struct Secret(String);

impl Drop for Secret {
    fn drop(&mut self) {
        drop(SecretString::from(std::mem::take(&mut self.0))); // which does that
    }
}

impl Secret {
    pub fn new(text: String) -> Secret {
        Secret(text)
    }

    /// The text, for the input of `waja key set` or `waja app connect` and nothing else.
    pub fn reveal(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret(..)")
    }
}

/// What is done to a lasting agent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AgentOrder {
    Delete,
    /// Gives one that comes with waja its own files back.
    Reset,
    Hide,
    Show,
    /// Keeps this note of its memory, as the user read it. When it is another one by now nothing is changed.
    Keep(AgentNote),
    /// Drops this note, in the same way.
    Forget(AgentNote),
    /// Writes a new note; this is its text.
    Remember(String),
}

/// A short command, a program of its own beside the open chats.
#[derive(Debug)]
pub enum Call {
    /// `waja query <what>`, such as `chats` or `chat <id>`.
    Query {
        what: String,
    },
    /// The permission rules that hold in the folder, those that the app sends with a chat among them.
    Rules {
        sent: waja_protocol::Permissions,
    },
    /// Chooses the provider; an empty `url` leaves its address as it is.
    Provider {
        name: String,
        url: String,
    },
    Model {
        id: String,
    },
    /// Keeps a key, which is one line; a line end behind it does not count.
    Key {
        provider: String,
        key: Secret,
    },
    /// Decides whether the files of a project folder are used. It is the folder of the call or one
    /// above it.
    Trust {
        folder: String,
        on: bool,
    },
    /// Names a chat that is not open. A title is one line, as a key is.
    Rename {
        chat: String,
        title: String,
    },
    /// Set the saved working directory to the folder of this call.
    Move {
        chat: String,
    },
    Delete {
        chat: String,
    },
    /// Saves a form as a new agent, or as the agent `id`.
    SaveAgent {
        id: Option<String>,
        save: AgentSave,
    },
    Agent {
        id: String,
        what: AgentOrder,
    },
    /// Goes on with Waja in a chat whose agent is gone or broken.
    Release {
        chat: String,
    },
    /// Changes what a chat that nobody has open sends by itself.
    Schedule {
        chat: String,
        order: ScheduleOrder,
    },
    /// Makes a chat of an agent that sends a message by itself.
    ScheduleAgent {
        id: String,
        order: NewSchedule,
    },
    /// Sets what is asked for before the tools of an app are used, and which agents have it.
    SetApp {
        id: String,
        set: AppSet,
    },
    DisconnectApp {
        id: String,
    },
    /// Forgets the sign-in to a provider.
    SignOut {
        provider: String,
    },
    /// Lets agents work with the Claude Code of the user, or does not.
    LetClaude {
        on: bool,
    },
    /// Asks the server of an app for its tools again. It is slow, and changes nothing that the user has set.
    RefreshApp {
        id: String,
    },
    /// Looks at a package and holds it, without adding it: a link, a folder of this computer, or `waja:<id>` for
    /// what comes with Waja.
    CheckPackage {
        source: String,
    },
    /// The same for what is installed, where it came from.
    CheckUpdate {
        id: String,
    },
    /// Asks the sources of the installed packages whether they have newer ones.
    News,
    /// Adds the package that is held under this number.
    AddPackage {
        number: String,
        add: Add,
    },
    RemovePackage {
        id: String,
    },
    /// Saves a form as a new skill, or as the skill `name`.
    SaveSkill {
        name: Option<String>,
        save: SkillSave,
    },
    DeleteSkill {
        name: String,
    },
    /// Saves a form as a new room, or as the room `id`.
    SaveRoom {
        id: Option<String>,
        save: RoomSave,
    },
    /// Deletes a room that nobody runs, with the chats in it.
    DeleteRoom {
        id: String,
    },
    EditRoom {
        id: String,
        what: RoomEdit,
    },
}

impl Call {
    /// Whether it changes nothing that the user has set, so that nothing has to wait for it.
    pub fn only_asks(&self) -> bool {
        matches!(self, Call::Query { .. } | Call::Rules { .. } | Call::RefreshApp { .. }) || self.goes_far()
    }

    /// Whether it asks somebody who may be far away, for more than a few words.
    pub fn goes_far(&self) -> bool {
        matches!(self, Call::CheckPackage { .. } | Call::CheckUpdate { .. } | Call::News)
    }
}

/// The app that is to be connected, or to be signed in to again: one that `waja` knows by its `id`, or one
/// at an address of the user. Or a `provider`, which has nothing of the rest.
#[derive(Debug, Default)]
pub struct ConnectApp {
    pub id: Option<String>,
    pub url: Option<String>,
    /// What the user calls the app at `url`.
    pub title: Option<String>,
    /// For an app that is opened with a key.
    pub key: Option<Secret>,
    /// The provider that the user signs in to, in place of an app.
    pub provider: Option<String>,
}

/// What becomes of a message that a chat sends by itself. The time is `every 30m`, `at 09:00` or
/// `daily 09:00`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ScheduleOrder {
    Add { when: String, text: String },
    Remove { when: String, text: String },
}

/// What is done to the memory of a room, and to the messages that come there by themselves.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RoomEdit {
    /// Keeps this note, as the user read it. When it is another one by now nothing is changed.
    Keep(AgentNote),
    /// Drops this note, in the same way.
    Forget(AgentNote),
    /// Writes a new note; this is its text.
    Remember(String),
    /// The message calls these agents, or the one that answers when nobody is called.
    Schedule { order: ScheduleOrder, to: Vec<String> },
}

/// A message in a chat of its own, which works in the folder `cwd`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewSchedule {
    pub cwd: String,
    pub when: String,
    pub text: String,
}

/// Takes the answer to a [`Call`], on any thread: what it printed, or why it failed.
pub type Done = Box<dyn FnOnce(Result<String, String>) + Send>;

/// The way to `waja`.
pub trait Port: Send + Sync {
    /// Opens a chat. What it says goes to `sink`, which may be called before this returns. An error
    /// says why the program cannot be started; nothing goes to `sink` then.
    fn open(&self, open: Open, sink: Sink) -> Result<Box<dyn Link>, String>;
    /// Runs a command in the folder `cwd` and returns at once. Those that change something, all but
    /// [`Call::only_asks`], run one after another, in the order they were called.
    /// `done` is called once, whatever happens, and may be called before this returns.
    fn call(&self, call: Call, cwd: &str, done: Done);

    /// Connects an app, beside all that is called: the user may take minutes to sign in. `visit` is given
    /// the page where they do, at most once. The end of it goes to `done`, as with [`Port::call`]. Dropping
    /// what is returned gives the connection up. `None` where no app can be connected; nothing is called then.
    fn connect_app(
        &self,
        _order: ConnectApp,
        _cwd: &str,
        _visit: Box<dyn FnOnce(String) + Send>,
        _done: Done,
    ) -> Option<Box<dyn Send>> {
        None
    }

    // ---- the keeper, which a host without one leaves out ----

    /// Whether there may be a keeper. Else the app sees to the schedules as long as it is there.
    fn may_have_keeper(&self) -> bool {
        true
    }

    /// Tells from now on how the app stands to the keeper, each time that it changes.
    fn watch(&self, _tell: Arc<dyn Fn(Tied) + Send + Sync>) {}

    /// Takes over a chat that the keeper holds, when `at` is still the place of its last turn. What was
    /// said since then goes to `sink`, up to [`Incoming::Caught`].
    fn attach(&self, _key: u64, _at: Option<u64>, _sink: Sink) -> Result<Box<dyn Link>, String> {
        Err("There is no keeper".into())
    }

    /// Tells from now on who runs the rooms, and what happens in them.
    fn watch_rooms(&self, _tell: Arc<dyn Fn(RoomNews) + Send + Sync>) {}

    /// Says something about the rooms to whoever runs them, which [`RoomNews`] answers. An error says why
    /// nobody was told.
    fn room(&self, _order: &ToKeeper) -> Result<(), String> {
        Err(words::NO_ROOMS.into())
    }

    /// Leaves the keeper alone with the chats. No link closes its chat any more.
    fn hang_up(&self) {}

    /// Ends every chat of the keeper, with what runs in their terminals, and the keeper.
    fn stop_all(&self) {}

    /// Ends every chat as when a program without a keeper quits.
    fn end(&self) {}

    /// What the keeper does while no app is there.
    fn keep(&self, _settings: &KeeperSettings) {}

    /// What a chat may do that the app would open now. No round that goes out by itself gets more.
    fn allows(&self, _now: &Rights) {}

    /// Has the keeper begin when the user logs in, or not, or with `None` only asks how it is. The system knows
    /// it, and `told` gets it or why that is not known. The word `approval` says that the user has to allow it
    /// in the settings of the system.
    fn login(&self, _on: Option<bool>, _told: Box<dyn FnOnce(Result<bool, String>) + Send>) {}

    /// Lets the system ask the user, once, whether Waja may notify. When it asks now, this is true and
    /// `answered` is called after the answer.
    fn ask_to_notify(&self, _answered: Box<dyn FnOnce() + Send>) -> bool {
        false
    }

    /// Something about a schedule has changed.
    fn schedules_changed(&self) {}

    /// A stateless prediction from recent conversation text, with no tools or chat mutations.
    /// Hosts without a model-backed service may decline it.
    fn follow_up(&self, _cwd: &str, _user: &str, _answer: &str, _done: Done) -> bool {
        false
    }

    /// A short name for a chat from its first message, as stateless as [`Port::follow_up`].
    fn title(&self, _cwd: &str, _user: &str, _done: Done) -> bool {
        false
    }

    /// The instructions of an agent, drafted from its name and its job alone, as stateless as
    /// [`Port::follow_up`]. Nothing is saved.
    fn draft_agent(&self, _cwd: &str, _name: &str, _job: &str, _done: Done) -> bool {
        false
    }
}
