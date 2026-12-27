//! The states of the island as their pictures show them, and what is drawn around it there: a menu
//! bar with a notch, and a window below. The words in them are content, not words of the screens.

use rune::{Color, Cx, El, col, el, row, text};

use super::island::{self, IslandScreen, Shown};
use crate::card::{Act, Again, Card, Mark, Panel, Question, Said, Waits, Working};
use crate::island::Island;
use crate::look::{self, Look};
use crate::words;

/// The notch in the pictures.
const NOTCH: (f32, f32) = (179.0, 32.0);

pub type State = (&'static str, fn() -> Shown);

/// Every state, with the name of its picture.
pub const ALL: &[State] = &[
    ("island-rest", rest),
    ("island-compact", compact),
    ("island-compact-waits", compact_waits),
    ("island-peek", peek),
    ("island-act", act),
    ("island-act-waits", act_waits),
    ("island-ask", ask_short),
    ("island-ask-long", ask_long),
    ("island-ask-facts", ask_facts),
    ("island-ask-title", ask_title),
    ("island-ask-secret", ask_secret),
    ("island-say", say),
    ("island-say-failed", say_failed),
    ("island-panel", panel),
    ("island-panel-busy", panel_busy),
    ("island-panel-title", panel_title),
    ("island-panel-setup", panel_setup),
];

fn shown(now: Island, card: Card) -> Shown {
    Shown {
        now,
        card,
        ready: true,
        called: false,
        covers: false,
    }
}

pub fn rest() -> Shown {
    shown(Island::Rest, Card::Rest)
}

pub fn compact() -> Shown {
    let says = "2:07".into();
    shown(Island::Compact, Card::Compact { says, waits: false })
}

pub fn compact_waits() -> Shown {
    let says = words::waits(1);
    shown(Island::Compact, Card::Compact { says, waits: true })
}

fn graph() -> Working {
    Working {
        slot: 1,
        title: "กราฟยอดขายธันวา".into(),
        doing: "python3 graph.py".into(),
        waits: false,
        stuck: false,
        time: "0:12".into(),
        stops: true,
    }
}

fn tests() -> Working {
    Working {
        slot: 2,
        title: "เทสต์ที่ไม่ผ่าน".into(),
        doing: "cargo test --workspace".into(),
        waits: false,
        stuck: false,
        time: "2:07".into(),
        stops: true,
    }
}

pub fn peek() -> Shown {
    let works = vec![graph(), tests()];
    shown(Island::Peek, Card::Peek { works })
}

pub fn act() -> Shown {
    let lines = [
        ("ls ~/Waja/ยอดขาย", Mark::Done),
        ("head -n 3 ธันวา.csv", Mark::Done),
        ("python3 graph.py", Mark::Runs),
    ];
    let card = Card::Act(Act {
        work: graph(),
        named: false,
        lines: lines.map(|(text, mark)| (text.to_string(), mark)).into(),
        steps: 3,
    });
    shown(Island::Act { slot: 1 }, card)
}

pub fn act_waits() -> Shown {
    let why = "litellm cannot be reached at http://127.0.0.1:4000";
    let lines = vec![
        ("ls ~/Waja/ยอดขาย".to_string(), Mark::Done),
        (format!("{} {why}", words::PROVIDER_WAITS), Mark::Waits),
    ];
    let card = Card::Act(Act {
        work: graph(),
        named: false,
        lines,
        steps: 1,
    });
    shown(Island::Act { slot: 1 }, card)
}

fn question(command: &str, folder: &str, reason: &'static str) -> Question {
    Question {
        slot: 1,
        ask: 7,
        texts: vec![(None, command.into())],
        folder: folder.into(),
        reason,
        rule: None,
        notes: vec![],
        title: None,
        whole_turn: true,
        open: true,
        answered: None,
    }
}

fn asking(question: Question) -> Shown {
    let (slot, ask) = (question.slot, question.ask);
    shown(Island::Ask { slot, ask }, Card::Ask(question))
}

pub fn ask_short() -> Shown {
    asking(question("mkdir -p ~/Waja/ยอดขาย", "~/Waja", words::WHY_CHANGE))
}

/// More lines than are shown at once, with a character that nobody sees, and from another chat.
pub fn ask_long() -> Shown {
    const COMMAND: &str = "cd ~/Waja && rm report\u{202e}fdp.sh\nfor f in *.csv; do\n  grep -v '^#' \"$f\" >> \"รวม ยอดขาย.csv\"\ndone\nmv \"รวม ยอดขาย.csv\" ~/Documents/\nls -la ~/Documents | tail -n 3\nnpm run report -- --month 12\nnpm start\n";
    asking(Question {
        notes: vec![words::NOTE_BACKGROUND],
        title: Some("เทสต์ที่ไม่ผ่าน".into()),
        ..question(
            COMMAND,
            "~/Projects/shop/packages/reports/2026/december/branches/ลาดพร้าว",
            words::WHY_CHANGE,
        )
    })
}

/// More to decide by than there is room for: the facts scroll, and the buttons stay.
pub fn ask_facts() -> Shown {
    let lines = |what: &str| (1..=30).map(|n| format!("{what} {n}\n")).collect::<String>();
    asking(Question {
        texts: vec![
            (Some(words::RUNS.into()), lines("python3 report.py --branch")),
            (Some(words::TYPES.into()), lines("สาขา")),
        ],
        notes: vec![words::NOTE_RESET, words::NOTE_BACKGROUND],
        title: Some("รายงานของทุกสาขา".into()),
        ..question(
            "",
            "~/Projects/shop/packages/reports/2026/december/branches/ลาดพร้าว/ยอดขายรายวัน/แยกตามพนักงาน",
            words::WHY_CHANGE,
        )
    })
}

/// A title that is one long word, as an address is.
const LONG_TITLE: &str = "https://example.com/reports/2026/december/branches/north/sales-by-month-and-branch";

pub fn ask_title() -> Shown {
    asking(Question {
        title: Some(LONG_TITLE.into()),
        ..question("mkdir -p ~/Waja/ยอดขาย", "~/Waja", words::WHY_CHANGE)
    })
}

pub fn ask_secret() -> Shown {
    asking(Question {
        whole_turn: false,
        ..question("cat .env", "~/Waja", words::WHY_SECRET)
    })
}

/// The user has called the keyboard to it.
pub fn ask_called() -> Shown {
    Shown {
        called: true,
        ..ask_short()
    }
}

pub fn say() -> Shown {
    let card = Card::Say(Said {
        slot: 1,
        title: "กราฟยอดขายธันวา".into(),
        named: false,
        good: true,
        stopped: false,
        head: words::DONE,
        text: "ทำกราฟเสร็จแล้ว บางนาขายได้ 412,000 บาท สูงสุดในเดือนธันวา รองลงมาคือลาดพร้าว".into(),
        again: None,
    });
    shown(Island::Say { slot: 1 }, card)
}

pub fn say_failed() -> Shown {
    let card = Card::Say(Said {
        slot: 1,
        title: "กราฟยอดขายธันวา".into(),
        named: false,
        good: false,
        stopped: false,
        head: words::BROKE,
        text: words::DIED.into(),
        again: Some((words::GO_ON, Again::GoOn)),
    });
    shown(Island::Say { slot: 1 }, card)
}

pub fn panel() -> Shown {
    let card = Card::Panel(Panel {
        title: words::NEW_CHAT.into(),
        folder: "~/Waja".into(),
        new: true,
        queues: false,
        missing: None,
        works: vec![],
        waits: vec![],
        more: 0,
    });
    shown(Island::Panel, card)
}

/// With a title, a folder and a reason that are too long for a line.
pub fn panel_title() -> Shown {
    let mut shown = panel_busy();
    if let Card::Panel(panel) = &mut shown.card {
        panel.title = LONG_TITLE.into();
        panel.folder = "~/Projects/shop/packages/reports/2026/december/branches/north/ลาดพร้าว".into();
        panel.works[0].title = LONG_TITLE.into();
        panel.works[1].doing = format!(
            "{} litellm cannot be reached at http://127.0.0.1:4000",
            words::PROVIDER_WAITS
        );
        panel.works[1].stuck = true;
        panel.waits[0].title = LONG_TITLE.into();
    }
    shown
}

/// Something has to be set before anything can be sent.
pub fn panel_setup() -> Shown {
    let mut shown = panel();
    if let Card::Panel(panel) = &mut shown.card {
        panel.missing = Some(words::NO_MODEL.into());
    }
    shown
}

pub fn panel_busy() -> Shown {
    let waits = Waits {
        ask: 8,
        title: "อีเมลที่ต้องตอบวันนี้".into(),
        text: "open ~/Documents/ใบเสนอราคา.pdf".into(),
    };
    let card = Card::Panel(Panel {
        title: graph().title,
        folder: "~/Waja".into(),
        new: false,
        queues: true,
        missing: None,
        works: vec![graph(), tests()],
        waits: vec![waits],
        more: 0,
    });
    shown(Island::Panel, card)
}

/// The island with this in it, and with the text in its field that the last picture has.
pub fn screen(shown: Shown) -> IslandScreen {
    let mut s = IslandScreen::new(NOTCH, true, Box::new(|_| {})).of_a_picture();
    if matches!(&shown.card, Card::Panel(panel) if panel.queues) {
        s.draft.replace_text("เพิ่มเส้นค่าเฉลี่ยในกราฟด้วย");
    }
    (s.now, s.card, s.ready) = (shown.now, shown.card, shown.ready);
    s.steer = Some(Box::new(|_| {}));
    s.called = shown.called;
    s
}

/// A screen of a Mac with the island on it.
pub fn desk(s: &IslandScreen, look: &Look, dark: bool, cx: &mut Cx<IslandScreen>) -> El {
    let on = &look.window;
    let (sky, bar) = if dark {
        (Color::srgb(0x17323f), Color::srgb(0xe8f1f2))
    } else {
        (Color::srgb(0x9fd6e4), Color::srgb(0x12262c))
    };
    let word = |says: &str| text(says).font(look::SMALL).color(bar);
    let strong = |says: &str| text(says).font(look::strong(look::SMALL)).color(bar);
    let menus = row()
        .w_full()
        .h(NOTCH.1)
        .px(16.0)
        .gap(18.0)
        .items_center()
        .child(strong("Numbers"))
        .children(["ไฟล์", "แก้ไข", "แทรก", "ตาราง", "จัดระเบียบ", "มุมมอง"].map(word))
        .child(el().grow(1.0))
        .children(["พุธ 18 ธ.ค.", "9:41"].map(word));
    let line = |part: f32| el().w(560.0 * part).h(10.0).radius(5.0).fill(on.line);
    let window = col()
        .absolute(280.0, 92.0)
        .size(720.0, 560.0)
        .radius(12.0)
        .fill(on.paper)
        .shadow(18.0, 50.0, Color::BLACK.alpha(0.3))
        .padding(40.0)
        .gap(22.0)
        .children(
            [
                0.5, 1.0, 0.9, 0.96, 0.7, 1.0, 0.92, 0.4, 0.88, 1.0, 0.94, 0.6, 0.97, 0.3,
            ]
            .map(line),
        );
    // the real one is in front of everything too
    let notch = el()
        .absolute((1280.0 - NOTCH.0) / 2.0, 0.0)
        .size(NOTCH.0, NOTCH.1)
        .corners([0.0, 0.0, 10.0, 10.0])
        .fill(Color::BLACK);
    let island = el().absolute(0.0, 0.0).w_full().h_full().child(island::view(s, cx));
    el().w_full()
        .h_full()
        .fill(sky)
        .child(menus)
        .child(window)
        .child(island)
        .child(notch)
}
