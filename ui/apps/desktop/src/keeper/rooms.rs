//! The rooms. The keeper runs them, and what is said about them goes the same way as the chats. Where there is
//! no keeper a program of the app does it, which ends with the app. It begins with the first order, and gets
//! no key. There is only one of the two at a time, as only one may write the boards.

use waja_app::port::{RoomNews, RoomsIn};
use waja_app::words;
use waja_protocol::RoomNow;
use waja_protocol::keeper::Held;

use super::*;

pub(super) type TellRooms = Arc<dyn Fn(RoomNews) + Send + Sync>;

/// The program that runs the rooms of the app alone.
pub(super) struct Inside {
    /// Which of them it is, as another one may have begun since.
    number: u64,
    /// The way to the thread that writes to it.
    lines: Sender<Option<String>>,
    /// The chats that it holds.
    pub held: Vec<Held>,
    /// Whether something goes on in the rooms, as it was told last.
    works: bool,
    /// Whether something was said there that it has not answered yet.
    asked: bool,
}

impl Inside {
    pub fn say(&self, what: &ToKeeper) {
        let _ = self.lines.send(Some(encode_to_keeper(what) + "\n"));
    }

    /// Closes its input, behind what was said. It ends with all its chats then.
    pub fn close(&self) {
        let _ = self.lines.send(None);
    }

    /// Whether nothing is lost when it ends.
    pub fn rests(&self) -> bool {
        !self.works && !self.asked && self.held.is_empty()
    }
}

impl Now {
    /// Who runs the rooms. `None` as long as nobody knows whether there will be a keeper.
    fn rooms_in(&self) -> Option<RoomsIn> {
        match (self.stands, self.tie) {
            (Stands::Kept, _) if self.has_rooms && self.has_room_settings => Some(RoomsIn::Keeper),
            (Stands::Kept, _) if self.has_rooms => Some(RoomsIn::OldKeeper),
            (Stands::Kept, _) => Some(RoomsIn::Nowhere(words::ROOMS_AFTER_OLDER.into())),
            (Stands::Apart, _) if self.inside.is_some() => Some(RoomsIn::App),
            (Stands::Apart, Tie::Refused { .. }) => Some(RoomsIn::Nowhere(words::LOST_WAITS.into())),
            (Stands::Apart, _) => Some(RoomsIn::App),
            (Stands::Begins | Stands::Left, _) => None,
        }
    }
}

impl Shared {
    /// Nothing is locked while it is told.
    pub(super) fn tell_rooms(&self, news: RoomNews) {
        let tell = self.now().tell_rooms.clone();
        if let Some(tell) = tell {
            tell(news);
        }
    }

    /// Tells who runs the rooms, when that is known and is news.
    pub(super) fn tell_rooms_in(&self) {
        let now = {
            let mut now = self.now();
            let runs = now.rooms_in();
            let news = runs != now.told_in;
            now.told_in.clone_from(&runs);
            runs.filter(|_| news)
        };
        if let Some(now) = now {
            self.tell_rooms(RoomNews::In(now));
        }
    }

    /// Whoever ran them is gone, and nothing goes on in them.
    pub(super) fn rooms_end(&self) {
        self.now().told_in = None;
        self.tell_rooms(RoomNews::Now(vec![]));
        self.tell_rooms_in();
    }

    pub(super) fn room(self: &Arc<Self>, order: &ToKeeper) -> Result<(), String> {
        let mut now = self.now();
        match now.rooms_in() {
            Some(RoomsIn::Keeper | RoomsIn::OldKeeper) => {
                now.say(order);
                return Ok(());
            }
            Some(RoomsIn::Nowhere(why)) => return Err(why),
            None => return Err(words::ROOMS_BEGIN.into()),
            Some(RoomsIn::App) => {}
        }
        let inside = self.inside(&mut now)?;
        inside.asked |= !matches!(order, ToKeeper::RoomStop { .. } | ToKeeper::RoomsChanged {});
        inside.say(order);
        Ok(())
    }

    /// The program that runs the rooms of the app. It begins if it is not there.
    fn inside<'a>(self: &Arc<Self>, now: &'a mut Now) -> Result<&'a mut Inside, String> {
        if now.inside.is_none() {
            let inside = self.begin_inside(now.number())?;
            if let Some(rights) = &now.rights {
                inside.say(&ToKeeper::Rights(rights.clone()));
            }
            now.inside = Some(inside);
        }
        now.inside.as_mut().ok_or_else(String::new)
    }

    /// Opens a chat of a room or a thread that has waited. Only whoever runs the rooms may have it.
    pub(super) fn runs_inside(self: &Arc<Self>, number: u64) -> Result<(), String> {
        let mut now = self.now();
        let Some(Way::Waits {
            open,
            sink,
            said,
            closes,
        }) = now.chats.remove(&number)
        else {
            return Ok(());
        };
        if let Some(RoomsIn::Nowhere(why)) = now.rooms_in() {
            return Err(why);
        }
        let inside = self.inside(&mut now)?;
        inside.say(&opens(number, *open));
        for line in said {
            inside.say(&ToKeeper::Chat { number, line });
        }
        if closes {
            inside.say(&ToKeeper::Close { number });
        }
        let inside = true;
        now.chats.insert(number, Way::Kept { sink, closes, inside });
        Ok(())
    }

    /// Starts the program on a thread of its own: a Mac may take its time with that.
    fn begin_inside(self: &Arc<Self>, number: u64) -> Result<Inside, String> {
        let (lines, queue) = mpsc::channel();
        let shared = self.clone();
        spawn(move || {
            if let Err(text) = shared.serve_inside(number, queue) {
                shared.tell_rooms(RoomNews::Refused { room: None, text });
            }
            shared.inside_ends(number);
        })
        .map_err(not_started)?;
        Ok(Inside {
            number,
            lines,
            held: vec![],
            works: false,
            asked: false,
        })
    }

    /// Goes on with the program until that has ended.
    fn serve_inside(self: &Arc<Self>, number: u64, queue: Receiver<Option<String>>) -> Result<(), String> {
        let (waja, env) = self.processes.starts();
        let boot = json!({"env": env, "settings": self.settings()}).to_string() + "\n";
        let mut program = Program::start(waja, &["--rooms"], env, Path::new("/"))?;
        let mut input = &*program.input;
        input.write_all(boot.as_bytes()).map_err(not_started)?;
        let closing = Closing::default();
        let (input, closes) = (program.input.clone(), closing.clone());
        spawn(move || {
            write(&input, queue, &closes);
            closes.get_or_init(Instant::now); // from now on it is to end
        })
        .map_err(not_started)?;
        let mut said = Lines::new(MOST + AROUND);
        let mut hear = |line: &[u8]| {
            let line = str::from_utf8(line).ok().and_then(|line| decode_from_keeper(line).ok());
            if let Some(line) = line {
                self.hears_inside(number, line);
            }
        };
        program.listen(
            || closing.get().map(|since| *since + GRACE + LEAVES),
            |bytes| said.take(bytes, &mut hear),
        );
        said.end(&mut hear);
        Ok(())
    }

    fn hears_inside(&self, number: u64, line: FromKeeper) {
        let tied = {
            let mut now = self.now();
            let tie = now.tie;
            let Some(inside) = now.inside.as_mut().filter(|inside| inside.number == number) else {
                return;
            };
            match &line {
                FromKeeper::Chats(held) => {
                    inside.held.clone_from(held);
                    Some(Tied {
                        tie,
                        held: held.clone(),
                    })
                }
                FromKeeper::Rooms(rooms) => {
                    let goes_on =
                        |room: &RoomNow| !room.agents.is_empty() || !room.silent.is_empty() || room.compacts.is_some();
                    inside.works = rooms.iter().any(goes_on);
                    inside.asked = false;
                    None
                }
                FromKeeper::RoomRefused { .. }
                | FromKeeper::RoomClosed { .. }
                | FromKeeper::RoomChanged { .. }
                | FromKeeper::ThreadBegan { .. } => {
                    inside.asked = false;
                    None
                }
                _ => None,
            }
        };
        match tied {
            Some(tied) => self.tell(tied),
            None => self.passes_on(line),
        }
    }

    /// The program is gone, and with it its chats. The next order begins another one.
    fn inside_ends(&self, number: u64) {
        let (gone, tie, left) = {
            let mut now = self.now();
            if now.inside.as_ref().is_none_or(|inside| inside.number != number) {
                return;
            }
            now.inside = None;
            (now.gone(true), now.tie, now.stands == Stands::Left)
        };
        for sink in gone {
            sink(Incoming::Gone { said: None });
        }
        if !left {
            self.tell(Tied { tie, held: vec![] });
            self.rooms_end();
        }
        self.changed.notify_all(); // a keeper may take its place
    }

    /// What is told of the rooms in the same way by whoever runs them.
    pub(super) fn tells_of_rooms(&self, line: FromKeeper) {
        let news = match line {
            FromKeeper::Rooms(rooms) => RoomNews::Now(rooms),
            FromKeeper::RoomLine { room, line } => RoomNews::Line { room, line },
            FromKeeper::RoomClosed { room } => RoomNews::Closed { room },
            FromKeeper::RoomChanged { room } => RoomNews::Changed { room },
            FromKeeper::RoomRefused { room, text } => RoomNews::Refused { room, text },
            FromKeeper::ThreadBegan { room, chat, thread } => RoomNews::ThreadBegan { room, chat, thread },
            _ => return,
        };
        self.tell_rooms(news);
    }
}
