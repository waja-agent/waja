//! What the screens need of `waja`: a link to each open chat, and short commands beside them. The
//! program that hosts the screens brings its own [`Port`].

use std::fmt;
use std::sync::Arc;

use rune::SecretString;
use waja_protocol::{AgentNote, AgentSave, FromWaja, ToWaja};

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
}

/// What comes from an open chat.
#[derive(Clone, Debug, PartialEq)]
pub enum Incoming {
    Message(FromWaja),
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

/// The key of a provider on its way to `waja`. It is not printed, and it is wiped out of the memory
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

    /// The text, for the input of `waja key set` and nothing else.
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
#[expect(
    clippy::large_enum_variant,
    reason = "a whole agent is saved seldom, and only one at a time"
)]
pub enum Call {
    /// `waja query <what>`, such as `chats` or `chat <id>`.
    Query {
        what: String,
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
}

/// Takes the answer to a [`Call`], on any thread: what it printed, or why it failed.
pub type Done = Box<dyn FnOnce(Result<String, String>) + Send>;

/// The way to `waja`.
pub trait Port: Send + Sync {
    /// Opens a chat. What it says goes to `sink`, which may be called before this returns. An error
    /// says why the program cannot be started; nothing goes to `sink` then.
    fn open(&self, open: Open, sink: Sink) -> Result<Box<dyn Link>, String>;
    /// Runs a command in the folder `cwd` and returns at once. Those that change something, all but
    /// [`Call::Query`], run one after another, in the order they were called. `done` is called once,
    /// whatever happens, and may be called before this returns.
    fn call(&self, call: Call, cwd: &str, done: Done);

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
