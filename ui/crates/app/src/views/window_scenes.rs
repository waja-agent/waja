//! The states of the window as their pictures show them. Each is played through the shell, as `waja`
//! and the user would bring it about. The words in them are content, not words of the screens.

pub mod plans;
pub mod rooms;
pub mod rules;

use waja_protocol::keeper::Ceiling;
use waja_protocol::{
    AgentDetail, AgentItem, AgentNote, AgentSettings, Allow, AppDetail, AppItem, AppState, AppTool, Asks, Change,
    ChatItem, Checked, FoundFile, How, KeyState, Kind, LastRound, Level, LibraryItem, Look, Missed, Query,
    ScheduleItem, Setup, SignIn, Sketch, SkillItem, Source, decode_from, encode_query,
};

use super::agents::{Form, Page as AgentPage};
use super::dashboard::Stage;
use super::market::{Form as SkillForm, Market};
use super::setup::Moves;
use super::studio::View;
use super::sure::{Place, Sure};
use super::unfit::Unfit;
use super::window::{Screen, TeamView};
use crate::chat::{From, Item, Slot};
use crate::port::{Call, ConnectApp, Incoming, Secret, Tie, Tied};
use crate::shell::{Action, Effect, Event, Page, Settings, Shell, Step, Wanted};
use crate::words;

const HOME: &str = "/Users/me";
const FOLDER: &str = "/Users/me/Waja";

/// The app around a screen, as far as a picture needs it.
struct Play<'a> {
    s: &'a mut Screen,
    slot: Slot,
}

fn play(s: &mut Screen) -> Play<'_> {
    let chats = [
        ("c1", "กราฟยอดขายธันวา", false),
        ("c2", "อีเมลที่ต้องตอบวันนี้", false),
        ("c3", "เทสต์ที่ไม่ผ่าน", true),
        ("c4", "สรุปประชุมสาขาลาดพร้าว", false),
        ("c5", "", false),
    ];
    let chats = chats.map(|(id, title, open)| kept(id, title, FOLDER, open));
    begin(s, chats.into())
}

fn kept(id: &str, title: &str, cwd: &str, open: bool) -> ChatItem {
    ChatItem {
        id: id.into(),
        title: title.into(),
        cwd: cwd.into(),
        updated: 1_800_000_000,
        open,
        agent: None,
        holder: None,
        mode: None,
        threads: vec![],
    }
}

fn begin(s: &mut Screen, chats: Vec<ChatItem>) -> Play<'_> {
    let settings = Settings {
        language: crate::language::Language::Thai,
        folder: FOLDER.into(),
        compact_at: None,
        efforts: Default::default(),
        background: Default::default(),
        every: false,
        allow_all_full_access: false,
        knows_apps: false,
        permissions: Default::default(),
        made: true,
    };
    *s = Screen::new(Shell::new(settings, "/waja".into()), HOME.into(), None);
    let mut play = Play { s, slot: 0 };
    let effects = play.on(Event::Started);
    let setup =
        r#"{"setup":{"provider":"litellm","model":"gpt-5","url":"http://localhost:4000/v1","key":"set","ready":true}}"#;
    play.answer(&effects, "setup", setup);
    play.answer(&effects, "chats", &encode_query(&Query::Chats(chats)));
    super::crew::ready(play.s);
    play
}

/// An agent as `waja` tells of it. `more` is what else stands in its file, as JSON.
fn agent(id: &str, name: &str, job: &str, look: [&str; 2], more: &str) -> AgentItem {
    let [face, color] = look;
    let file = format!(r#"{{"v":1,"name":"{name}","job":"{job}","look":{{"face":"{face}","color":"{color}"}}{more}}}"#);
    let read = serde_json::from_str(&file).map(|file| AgentSettings::checked(&file));
    let Ok(Ok(settings)) = read else { unreachable!("{file}") };
    AgentItem {
        id: id.into(),
        settings,
        builtin: !["sales", "writer"].contains(&id),
        edited: false,
        hidden: false,
        waiting: 0,
        broken: None,
    }
}

/// The six that come with Waja, and two of the user.
fn agents() -> Vec<AgentItem> {
    let reads = r#","files":"read","skills":["check","sum"]"#;
    vec![
        agent(
            "analyst",
            "นักวิเคราะห์",
            "แยกเป้าหมาย ขอบเขต และข้อกำหนดทางธุรกิจ",
            ["rabbit", "brick"],
            "",
        ),
        agent("lead", "หัวหน้าทีม", "วางลำดับงาน แบ่งหน้าที่ และสรุปผล", ["rabbit", "blue"], ""),
        agent(
            "reviewer",
            "ผู้ตรวจสอบ",
            "ตรวจความถูกต้อง ความเสี่ยง และกรณีพิเศษ",
            ["fox", "slate"],
            reads,
        ),
        agent(
            "developer",
            "นักพัฒนา",
            "เขียนโค้ด แก้บั๊ก และทดสอบการทำงาน",
            ["cat", "sky"],
            "",
        ),
        agent(
            "researcher",
            "นักวิจัย",
            "รวบรวมข้อมูล เปรียบเทียบหลักฐาน และระบุที่มา",
            ["bear", "violet"],
            "",
        ),
        agent(
            "designer",
            "นักออกแบบ",
            "ออกแบบหน้าจอและลำดับการใช้งาน",
            ["fox", "teal"],
            "",
        ),
        agent(
            "sales",
            "เลขายอดขาย",
            "สรุปยอดรายสาขาและบอกสาขาที่ต่ำกว่าเป้า",
            ["rabbit", "leaf"],
            r#","files":"read","skills":["sum"],"model":{"id":"claude-sonnet-5-5"}"#,
        ),
        agent(
            "writer",
            "คนเขียน",
            "ร่างอีเมล ประกาศ และเอกสารภาษาไทย",
            ["cat", "orange"],
            r#","skills":["mail","words"]"#,
        ),
    ]
}

impl Play<'_> {
    fn on(&mut self, event: Event) -> Vec<Effect> {
        self.s.shell.on(event, 0.0)
    }

    fn act(&mut self, action: Action) -> Vec<Effect> {
        self.on(Event::User(action))
    }

    /// Answers the question that stands among the effects. Gives what comes of it.
    fn answer(&mut self, effects: &[Effect], question: &str, answer: &str) -> Vec<Effect> {
        self.told(effects, question, Ok(answer))
    }

    fn told(&mut self, effects: &[Effect], question: &str, told: Result<&str, &str>) -> Vec<Effect> {
        let call = effects.iter().find_map(|effect| match effect {
            Effect::Call {
                call,
                what: Call::Query { what },
                ..
            } if what == question => Some(*call),
            Effect::Call {
                call,
                what: Call::Rules { .. },
                ..
            } if question == "permissions" => Some(*call),
            _ => None,
        });
        let result = told.map(str::to_string).map_err(str::to_string);
        call.map_or_else(Vec::new, |call| self.on(Event::Called { call, result }))
    }

    /// `waja` tells of the apps, and all of the first of them.
    fn told_apps(&mut self) {
        let asks = self.act(Action::LoadApps);
        self.answer(&asks, "apps", &encode_query(&Query::Apps(apps())));
        let (id, fresh) = ("notion".to_owned(), false);
        let asks = self.act(Action::LoadApp { id, fresh });
        let whole = encode_query(&Query::App(Box::new(notion())));
        self.answer(&asks, "app notion", &whole);
        self.act(Action::KnowApps);
    }

    /// `waja` tells of these agents.
    fn knows(&mut self, agents: Vec<AgentItem>) -> Vec<Effect> {
        let asks = self.act(Action::LoadAgents);
        self.answer(&asks, "agents", &encode_query(&Query::Agents(agents)))
    }

    /// The one command among the effects does not work.
    fn fails(&mut self, effects: &[Effect], why: &str) {
        for effect in effects {
            if let Effect::Call { call, .. } = effect {
                let (call, result) = (*call, Err(why.to_string()));
                self.on(Event::Called { call, result });
            }
        }
    }

    /// Shows a saved chat, in which these lines of a transcript stand.
    fn pick(&mut self, id: &str, items: &str) {
        let effects = self.act(Action::Pick { chat: id.into() });
        let listed = self.s.shell.list().iter().find(|item| item.id == id);
        let (title, cwd) = listed
            .map(|item| (item.title.clone(), item.cwd.clone()))
            .unwrap_or_default();
        let items: Vec<&str> = items.lines().map(str::trim).filter(|line| !line.is_empty()).collect();
        let items = items.join(",");
        let chat = format!(r#"{{"chat":{{"id":"{id}","title":"{title}","cwd":"{cwd}","items":[{items}]}}}}"#);
        self.answer(&effects, &format!("chat {id}"), &chat);
        self.slot = self.s.shell.shown().unwrap_or_default();
    }

    fn send(&mut self, text: &str) {
        let slot = Some(self.slot);
        self.act(Action::Type {
            slot,
            text: text.into(),
        });
        self.act(Action::Send { from: From::Window });
    }

    /// The program of the chat says these lines.
    fn says(&mut self, lines: &str) {
        self.says_at(lines, 0.0);
    }

    fn says_at(&mut self, lines: &str, now: f64) {
        let slot = self.slot;
        for line in lines.lines().map(str::trim).filter(|line| !line.is_empty()) {
            if let Ok(message) = decode_from(line) {
                let what = Incoming::Message(message);
                self.s.shell.on(Event::Incoming { slot, what }, now);
            }
        }
    }

    fn gone(&mut self) {
        let slot = self.slot;
        let what = Incoming::Gone { said: None };
        self.on(Event::Incoming { slot, what });
    }

    /// The first chat, with a message that is sent and a turn that runs.
    fn turn(&mut self, text: &str) {
        self.pick("c1", SALES);
        self.send(text);
        self.says(
            r#"{"session":{"id":"c1","protocol":2,"features":["approve","queue","turn_access"]}}
               {"turn":{"why":"message"}}"#,
        );
    }
}

/// What was said in the first chat before.
const SALES: &str = r#"
{"user":{"text":"เดือนที่แล้วสาขาไหนขายดีสุด"}}
{"step":{"tool":"terminal","text":"ls ~/Waja/ยอดขาย","output":"พฤศจิกา.csv\nธันวา.csv"}}
{"step":{"tool":"terminal","text":"head -n 3 พฤศจิกา.csv","output":"สาขา,บาท\nบางนา,398000\nลาดพร้าว,341000"}}
{"assistant":{"text":"บางนา **398,000 บาท** รองลงมาคือลาดพร้าว 341,000 บาท"}}
"#;

const STEPS: &str = r#"
{"step":{"id":1,"state":"running","tool":"terminal","text":"ls -la ~/Waja/ยอดขาย"}}
{"step":{"id":1,"state":"ok","took":0.11,"output":"total 16\n-rw-r--r--  1 me  staff  2210 Dec 18 09:41 ธันวา.csv\n-rw-r--r--  1 me  staff  2154 Nov 30 18:02 พฤศจิกา.csv"}}
{"step":{"id":2,"state":"running","tool":"terminal","text":"python3 graph.py --month 12"}}
{"step":{"id":2,"state":"failed","took":2.4,"output":"Traceback (most recent call last):\n  File \"graph.py\", line 1, in <module>\n    import matplotlib\nModuleNotFoundError: No module named 'matplotlib'\n[exit code 1]"}}
{"step":{"id":3,"state":"running","tool":"terminal","text":"python3 -m http.server 8000"}}
{"step":{"id":3,"state":"open","output":"[Running in the background] Serving HTTP on :: port 8000"}}
"#;

const GRAPH: &str = r###"{"usage":{}}
{"assistant":{"text":"## ยอดขายธันวา\n\nบางนาขายได้มากที่สุด **412,000 บาท** เพิ่มจากเดือนก่อน *3.5%* ดูกราฟได้ที่ [หน้ากราฟ](http://127.0.0.1:8000/graph.html)\n\n| สาขา | พฤศจิกา | ธันวา |\n| --- | ---: | ---: |\n| บางนา | 398,000 | 412,000 |\n| ลาดพร้าว | 341,000 | 356,000 |\n| เชียงใหม่ | 280,000 | 291,000 |\n\n1. รวมยอดจาก `ธันวา.csv` แล้ว\n2. ยังไม่ได้นับสาขาที่เปิดใหม่\n\n```python\ntotal = sum(row[\"บาท\"] for row in rows)\nprint(total)\n```"}}
{"done":{}}"###;

fn ask(command: &str, reason: &str) -> String {
    format!(
        r#"{{"step":{{"id":9,"state":"running","tool":"terminal","text":"{command}"}}}}
           {{"ask":{{"id":9,"step":9,"tool":"terminal","args":{{"command":"{command}"}},"cwd":"{FOLDER}","reason":"{reason}"}}}}"#
    )
}

pub fn new(s: &mut Screen) {
    let mut p = play(s);
    let from = From::Window;
    p.act(Action::NewChat { from, cwd: None });
}

pub fn picker(s: &mut Screen) {
    let mut p = play(s);
    p.act(Action::NewChat {
        from: From::Window,
        cwd: None,
    });
    let asks = p.act(Action::LoadModels);
    p.answer(
        &asks,
        "models",
        r#"{"models":["agilis-1","claude-opus-5-5","claude-sonnet-5-5","gpt-5"]}"#,
    );
    let mut options = p.s.shell.composer().clone();
    options.inference.model = Some("claude-opus-5-5".into());
    options.inference.effort = Some("high".into());
    p.act(Action::Compose {
        slot: p.s.shell.shown(),
        options,
    });
    s.studio.composer = Some(super::composer::Menu::Models(None));
    s.voice.available = true;
}

pub fn attachments(s: &mut Screen) {
    let mut p = play(s);
    p.act(Action::NewChat {
        from: From::Window,
        cwd: None,
    });
    let slot = p.s.shell.shown();
    p.act(Action::Compose {
        slot,
        options: waja_protocol::Compose {
            compact_at: None,
            questions: true,
            context_window: None,
            mode: waja_protocol::Mode::Plan,
            inference: Default::default(),
            files: vec!["/Users/me/รายงาน.csv".into(), "/Users/me/ตัวอย่าง.png".into()],
            request: None,
        },
    });
}

pub fn answer(s: &mut Screen) {
    let mut p = play(s);
    p.turn("ทำกราฟยอดขายเดือนธันวา แล้วเทียบกับเดือนก่อน");
    p.says(STEPS);
    p.says(GRAPH);
}

/// A link that says one thing and leads to another. `scripts/shots.sh` puts the pointer on it.
pub fn link(s: &mut Screen) {
    let mut p = play(s);
    p.turn("หน้าเข้าสู่ระบบของธนาคารอยู่ที่ไหน");
    let place = format!("{}.evil.example", ["accounts-of-a-bank-with-a-long-name"; 5].join("."));
    let says = format!("เข้าได้ที่ [หน้าเข้าสู่ระบบ](https://{place}/login?next=%2Faccounts%2Foverview) เลยครับ");
    p.says(&format!(r#"{{"assistant":{{"text":"{says}"}}}}{}"#, "\n{\"done\":{}}"));
}

pub fn steps(s: &mut Screen) {
    let mut p = play(s);
    p.turn("ทำกราฟยอดขายเดือนธันวา");
    p.says(STEPS);
    // a script with more calls than stand in the conversation, and one with few, of which one is repeated
    p.says(r#"{"step":{"id":50,"state":"running","tool":"execute","text":"execute"}}"#);
    for id in 51..63 {
        let (tool, text) = if id < 61 {
            ("read", "read สาขา.csv")
        } else {
            ("grep", "grep บางนา")
        };
        p.says(&format!(
            r#"{{"step":{{"id":{id},"state":"running","tool":"{tool}","text":"{text}","parent":50}}}}
            {{"step":{{"id":{id},"state":"ok","took":0.1,"output":""}}}}"#
        ));
    }
    p.says(
        r#"{"step":{"id":50,"state":"ok","took":1.4,"output":"12"}}
           {"step":{"id":70,"state":"running","tool":"execute","text":"execute"}}
           {"step":{"id":71,"state":"running","tool":"read","text":"read เป้าหมาย.csv","parent":70}}
           {"step":{"id":71,"state":"ok","took":0.1,"output":"400,000"}}
           {"step":{"id":72,"state":"running","tool":"read","text":"read เป้าหมาย.csv","parent":70,"again":true}}
           {"step":{"id":72,"state":"ok","took":0.1,"output":"400,000"}}
           {"step":{"id":73,"state":"running","tool":"search_tools","text":"search_tools chart","parent":70}}
           {"step":{"id":73,"state":"ok","took":0.0,"output":"plot"}}
           {"step":{"id":74,"state":"running","tool":"load_tools","text":"load_tools sheets","parent":70}}
           {"step":{"id":74,"state":"ok","took":0.3,"output":"read_range"}}
           {"step":{"id":70,"state":"ok","took":0.2,"output":"400000"}}"#,
    );
    p.says(
        r#"{"assistant":{"text":"เปิดหน้ากราฟไว้ที่พอร์ต 8000 แล้ว แต่ยังวาดไม่ได้ เพราะเครื่องนี้ไม่มี matplotlib"}}
           {"done":{}}"#,
    );
    let slot = p.slot;
    let chat = p.s.shell.chat(slot);
    let last = chat.and_then(|chat| {
        let is_step = |item: &Item| matches!(item, Item::Step { id: 1, .. });
        Some(chat.items.number(chat.items.iter().position(is_step)?))
    });
    p.s.unfolded.extend(last.map(|number| (slot, number)));
}

/// Chats of three agents: one works, one waits for the user, and one is done.
fn with_agents(s: &mut Screen) -> Play<'_> {
    let own = |id, title, agent: Option<&str>| ChatItem {
        agent: agent.map(Into::into),
        ..kept(id, title, FOLDER, false)
    };
    let chats = vec![
        own("c1", "ยอดขายสาขาบางนา", Some("researcher")),
        own("c2", "เทสต์ที่ไม่ผ่าน", Some("developer")),
        own("c3", "ร่างอีเมลแจ้งสาขา", Some("writer")),
        own("c4", "สรุปประชุมสาขาลาดพร้าว", None),
    ];
    let mut p = begin(s, chats);
    p.knows(agents());
    for (id, agent, text) in [
        ("c1", "researcher", "หาว่าทำไมยอดเดือนนี้ลดลง"),
        ("c2", "developer", "แก้เทสต์ที่ไม่ผ่าน"),
    ] {
        p.pick(id, "");
        p.send(text);
        p.says(&format!(
            r#"{{"session":{{"id":"{id}","protocol":2,"features":["approve","queue"],"agent":"{agent}"}}}}
               {{"turn":{{"why":"message"}}}}"#
        ));
    }
    p.says(&ask("rm -r target/old", "change"));
    p
}

/// An agent whose file was changed by hand.
fn broken() -> AgentItem {
    AgentItem {
        broken: Some("agent.json: skills: must be a list of names".into()),
        ..agent("stock", "ดูของคงคลัง", "", ["bear", "orange"], "")
    }
}

/// The page of the agents.
pub fn all_agents(s: &mut Screen) {
    let mut p = with_agents(s);
    let mut all = agents();
    all.push(broken());
    for agent in all.iter_mut().filter(|agent| agent.id == "designer") {
        agent.hidden = true;
    }
    p.knows(all);
    s.studio.page = Some(View::Agents);
}

/// The same page, after the user left the one of an agent that could not be hidden.
pub fn agents_refused(s: &mut Screen) {
    all_agents(s);
    s.studio.refused = Some("เลขายอดขาย: hidden.json was written by a newer Waja".into());
}

/// The same page when `waja` does not tell of them.
pub fn no_agents(s: &mut Screen) {
    let mut p = play(s);
    let asks = p.act(Action::LoadAgents);
    p.told(
        &asks,
        "agents",
        Err("waja ไม่ตอบ: No such file or directory (os error 2)"),
    );
    s.studio.page = Some(View::Agents);
}

/// A new agent, as far as the user has come with it.
fn new_agent(s: &mut Screen, name: &str) -> Form {
    let mut p = with_agents(s);
    let mut all = agents();
    all.retain(|agent| agent.id != "sales");
    p.knows(all);
    let asks = p.act(Action::LoadSkills);
    let skill = |n: usize| SkillItem {
        name: format!("skill-{n}"),
        title: if n == 0 {
            "วิเคราะห์ข้อมูล".into()
        } else {
            format!("ทักษะ {n}")
        },
        description: String::new(),
        yours: false,
    };
    p.answer(
        &asks,
        "skills",
        &encode_query(&Query::Skills((0..13).map(skill).collect())),
    );
    s.studio.page = Some(View::Agents);
    let made = agent(
        "sales",
        name,
        "สรุปยอดรายสาขาและบอกสาขาที่ต่ำกว่าเป้า",
        ["rabbit", "leaf"],
        r#","skills":["skill-0"],"approve":"default""#,
    );
    Form::picture(made.settings, TOLD)
}

const TOLD: &str = "อ่านไฟล์ยอดขายล่าสุดในโฟลเดอร์งาน แล้วสรุปยอดของแต่ละสาขาเทียบกับเป้า\n\n\
                    เรียงสาขาที่ต่ำกว่าเป้ามากที่สุดขึ้นก่อน บอกตัวเลขพร้อมชื่อไฟล์ที่ใช้ทุกครั้ง\n\n\
                    ถ้าข้อมูลของสาขาไหนขาด ให้บอกว่าขาด ห้ามเดาตัวเลข";

/// The form in which an agent is made.
pub fn agent_new(s: &mut Screen) {
    let form = new_agent(s, "เลขายอดขาย");
    s.studio.form = Some(form);
}

/// The form of an agent that works with Claude Code, which the user has not allowed yet.
pub fn agent_claude(s: &mut Screen) {
    let form = new_agent(s, "เลขายอดขาย");
    s.studio.form = Some(form.with_claude());
    let slot = Slot::default();
    let mut p = Play { s, slot };
    let asks = p.act(Action::ReadQuota);
    p.answer(&asks, "quota", plans::NOTHING);
}

/// The same with a name that another one has.
pub fn agent_wrong(s: &mut Screen) {
    let form = new_agent(s, "นักวิจัย");
    s.studio.form = Some(form.wrong_name(s.shell.settings().language));
}

/// The apps that come with Waja, of which three are connected, and one of the user.
fn apps() -> Vec<AppItem> {
    let app = |id: &str, title: &str, says: &str, group: &str, host: &str| AppItem {
        id: id.into(),
        title: title.into(),
        says: says.into(),
        english: None,
        host: host.into(),
        group: group.into(),
        builtin: group != "yours",
        sign_in: if id == "github" { SignIn::Key } else { SignIn::Browser },
        state: AppState::Off,
        why: None,
        asks: None,
        agents: vec![],
    };
    let mut all = vec![
        app("notion", "Notion", "ค้นและแก้หน้า", "work", "mcp.notion.com"),
        app("linear", "Linear", "งานและรอบการทำงาน", "work", "mcp.linear.app"),
        app(
            "atlassian",
            "Atlassian",
            "Jira และ Confluence",
            "work",
            "mcp.atlassian.com",
        ),
        app("monday", "monday", "บอร์ดและรายการงาน", "work", "mcp.monday.com"),
        app("clickup", "ClickUp", "งาน เอกสาร และเวลา", "work", "mcp.clickup.com"),
        app("intercom", "Intercom", "บทสนทนากับลูกค้า", "work", "mcp.intercom.com"),
        app("stripe", "Stripe", "การชำระเงินและลูกค้า", "work", "mcp.stripe.com"),
        app(
            "github",
            "GitHub",
            "โค้ด issue และ pull request",
            "code",
            "api.githubcopilot.com",
        ),
        app("sentry", "Sentry", "ข้อผิดพลาดของระบบ", "code", "mcp.sentry.dev"),
        app("supabase", "Supabase", "ฐานข้อมูลและฟังก์ชัน", "code", "mcp.supabase.com"),
        app(
            "context7",
            "Context7",
            "เอกสารของไลบรารีรุ่นล่าสุด",
            "code",
            "mcp.context7.com",
        ),
        app("stock", "คลังสินค้า", "", "yours", "stock.example.com"),
    ];
    let sets = [
        ("notion", AppState::Ready, Asks::Writes, &["analyst", "sales"][..]),
        ("sentry", AppState::SignIn, Asks::Reads, &["developer"][..]),
        (
            "context7",
            AppState::Ready,
            Asks::Nothing,
            &["developer", "lead", "sales"][..],
        ),
        ("stock", AppState::Ready, Asks::All, &[][..]),
    ];
    for (id, state, asks, agents) in sets {
        for app in all.iter_mut().filter(|app| app.id == id) {
            (app.state, app.asks) = (state, Some(asks));
            app.agents = agents.iter().map(ToString::to_string).collect();
        }
    }
    all
}

/// Everything about Notion.
fn notion() -> AppDetail {
    let tool = |name: &str, title: &str, reads: bool, level: Level| AppTool {
        name: name.into(),
        title: title.into(),
        says: String::new(),
        reads,
        level,
    };
    AppDetail {
        item: apps().swap_remove(0),
        tools: vec![
            tool("notion-search", "ค้นหาในเวิร์กสเปซ", true, Level::Allow),
            tool("notion-fetch", "อ่านหน้าและฐานข้อมูล", true, Level::Allow),
            tool("notion-get-comments", "อ่านความคิดเห็น", true, Level::Allow),
            tool("notion-create-pages", "สร้างหน้า", false, Level::Ask),
            tool("notion-update-page", "แก้หน้า", false, Level::Ask),
            tool("notion-move-pages", "ย้ายหน้า", false, Level::Off),
        ],
        other: Level::Ask,
        seen: Some(1_800_000_000),
        help: Some("https://developers.notion.com/docs/mcp".into()),
    }
}

/// A window whose `waja` has told of the agents, and of the apps, with that of Notion whole.
fn with_apps(s: &mut Screen) -> Play<'_> {
    let mut p = with_agents(s);
    p.knows(agents());
    p.told_apps();
    p
}

pub fn market_apps(s: &mut Screen) {
    with_apps(s);
    s.studio.page = Some(View::Market);
}

pub fn market_app(s: &mut Screen) {
    with_apps(s);
    s.studio.page = Some(View::App);
    s.studio.market = Market::shows("notion");
}

/// The user signs in in the browser.
pub fn market_connecting(s: &mut Screen) {
    let mut p = with_apps(s);
    let id = Some("linear".to_owned());
    let begins = p.act(Action::ConnectApp(ConnectApp {
        id,
        ..Default::default()
    }));
    for effect in begins {
        if let Effect::ConnectApp { call, .. } = effect {
            let url = "https://mcp.linear.app/authorize".into();
            p.on(Event::Visit { call, url });
        }
    }
    s.studio.page = Some(View::App);
    s.studio.market = Market::shows("linear");
}

/// An app that is opened with a key, after what was typed was none.
pub fn market_key(s: &mut Screen) {
    with_apps(s);
    s.studio.page = Some(View::App);
    s.studio.market = Market::asks_key("github");
}

pub fn market_add_app(s: &mut Screen) {
    with_apps(s);
    s.studio.page = Some(View::Market);
    s.studio.market = Market::adds("ระบบขาย", "https://sales.example.com/mcp");
}

const LINK: &str = "https://github.com/example/skills/tree/main/pdf";

fn on_github(folder: &str) -> Source {
    Source::Git {
        url: "https://github.com/example/skills".into(),
        branch: None,
        folder: folder.into(),
        commit: "5b26318d7b0e4f2f9a1c3d5e7f9b1d3f5a7c9e1b".into(),
    }
}

/// The skills that come with Waja, and two of somebody else that are installed.
fn packages() -> Vec<LibraryItem> {
    let ours = [
        (
            "meeting-tasks",
            "สรุปงานจากประชุม",
            "ดึงข้อตกลง งาน ผู้รับผิดชอบ และกำหนดส่งจากบันทึกประชุม",
            "general",
        ),
        (
            "project-plan",
            "วางแผนโปรเจกต์",
            "แบ่งเป้าหมายเป็นขั้นตอน ลำดับ ความเสี่ยง และสิ่งที่ต้องทำก่อน",
            "general",
        ),
        (
            "summarize-documents",
            "สรุปเอกสาร",
            "สรุปเอกสารยาวให้ตัดสินใจได้โดยไม่ต้องอ่านทั้งหมด",
            "general",
        ),
        (
            "compare-sources",
            "ค้นคว้าและเทียบแหล่งข้อมูล",
            "ค้นหลายแหล่ง เทียบสิ่งที่ต่างกัน และบอกว่าแน่ใจแค่ไหน",
            "general",
        ),
        (
            "find-root-cause",
            "หาต้นเหตุของปัญหา",
            "หาให้เจอว่าโปรแกรมพังเพราะอะไรก่อนลงมือแก้",
            "code",
        ),
        ("write-tests", "เขียนเทสต์", "เขียนเทสต์ที่ล้มเมื่อโปรแกรมทำงานผิดจริง", "code"),
    ];
    let item = |name: &str, title: &str, says: &str, group: &str, source| LibraryItem {
        id: format!("skill/{name}"),
        kind: Kind::Skill,
        name: name.into(),
        title: title.into(),
        says: says.into(),
        english: None,
        group: group.into(),
        version: "1".into(),
        source,
        installed: group == "yours",
        edited: name == "sheets",
        newer: (name == "pdf").then(|| "1.4.0".into()),
        failed: None,
        agent: None,
    };
    let ours = ours.map(|(name, title, says, group)| {
        let id = format!("skill/{name}");
        item(name, title, says, group, Source::Waja { id })
    });
    let theirs = ["pdf", "sheets"].map(|name| item(name, name, "", "yours", on_github(name)));
    ours.into_iter().chain(theirs).collect()
}

/// Those of the agents.
fn whole_agents() -> Vec<LibraryItem> {
    let one = |id: &str, title: &str, says: &str, group: &str, look: [&str; 2], skills, apps: &[&str]| LibraryItem {
        id: format!("agent/{id}"),
        kind: Kind::Agent,
        name: id.into(),
        title: title.into(),
        says: says.into(),
        english: None,
        group: group.into(),
        version: "1".into(),
        source: Source::Waja {
            id: format!("agent/{id}"),
        },
        installed: false,
        edited: false,
        newer: None,
        failed: None,
        agent: Some(Sketch {
            look: Look {
                face: look[0].into(),
                color: look[1].into(),
            },
            skills,
            apps: apps.iter().map(ToString::to_string).collect(),
        }),
    };
    let there = |id: &str, title: &str, says: &str, edited| LibraryItem {
        installed: true,
        edited,
        newer: Some("9c1b2d3".into()),
        source: on_github(id),
        agent: None,
        ..one(id, title, says, "yours", ["", ""], 0, &[])
    };
    vec![
        there("writer", "คนเขียน", "เขียนและเรียบเรียงข้อความ", true),
        there("sales", "เลขายอดขาย", "สรุปยอดรายสาขา", false),
        one(
            "meeting-helper",
            "ผู้ช่วยประชุม",
            "เปลี่ยนบันทึกประชุมเป็นรายการงาน พร้อมชื่อคนรับและกำหนดส่ง",
            "suggested",
            ["rabbit", "blue"],
            0,
            &[],
        ),
        one(
            "tester",
            "คนทดสอบ",
            "ลองใช้งานตามขั้นตอนจริง แล้วรายงานจุดที่พัง พร้อมวิธีทำซ้ำ",
            "suggested",
            ["bear", "sky"],
            0,
            &[],
        ),
        one(
            "translator",
            "นักแปล",
            "แปลไทยและอังกฤษโดยรักษาความหมายเดิม",
            "documents",
            ["fox", "leaf"],
            0,
            &[],
        ),
    ]
}

/// The agent that is behind a link.
fn bills() -> Checked {
    let settings = r#"{"v": 1, "name": "ผู้ช่วยบัญชี", "job": "อ่านใบแจ้งหนี้และจดยอดลงตาราง", "files": "edit",
        "approve": "default", "look": {"face": "cat", "color": "teal"}, "apps": {"notion": {}, "linear": {}}}"#;
    let settings = AgentSettings::checked(&serde_json::from_str(settings).unwrap()).unwrap();
    let file = |path: &str, size| FoundFile {
        path: path.into(),
        size,
        runs: path.ends_with(".py"),
        text: Some("Read every bill.\n".into()),
        unused: path == "README.md",
    };
    Checked {
        kind: Kind::Agent,
        name: "bills".into(),
        title: settings.name.clone(),
        says: settings.job.clone(),
        version: "5b26318".into(),
        source: on_github("bills"),
        files: vec![
            file("AGENT.md", 1_640),
            file("README.md", 902),
            file("agent.json", 268),
            file("skills/bills/SKILL.md", 2_310),
            file("skills/bills/scripts/sum.py", 1_204),
        ],
        apps: vec!["linear".into(), "notion".into()],
        settings: Some(settings),
        ..pdf()
    }
}

/// What is behind [`LINK`].
fn pdf() -> Checked {
    let file = |path: &str, size, text: Option<&str>| FoundFile {
        path: path.into(),
        size,
        runs: path.ends_with(".py"),
        text: text.map(Into::into),
        unused: false,
    };
    let script = "import sys\n\nfrom pypdf import PdfReader\n\n\ndef pages(path):\n    \"\"\"The text of every page.\"\"\"\n    \
                  for page in PdfReader(path).pages:\n        yield page.extract_text()\n\n\nfor text in pages(sys.argv[1]):\n    \
                  print(text)\n";
    Checked {
        number: "0123456789abcdef".into(),
        hash: "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08".into(),
        kind: Kind::Skill,
        name: "pdf".into(),
        title: "PDF".into(),
        says: "Read, split and fill in PDF files. Use when the user gives a PDF or wants one.".into(),
        version: "1.4.0".into(),
        source: on_github("pdf"),
        files: vec![
            file("SKILL.md", 3_480, Some("# PDF\n")),
            file("references/forms.md", 6_210, Some("# Forms\n")),
            file("scripts/fill_form.py", 2_904, Some(script)),
            file("scripts/read_pages.py", 268, Some(script)),
        ],
        apps: vec![],
        settings: None,
        replaces: None,
        changes: vec![],
        edited: false,
        same: None,
    }
}

fn with_skills(s: &mut Screen) -> Play<'_> {
    let mut p = with_apps(s);
    let skill = |name: &str, title: &str, says: &str| SkillItem {
        name: name.into(),
        title: title.into(),
        description: says.into(),
        yours: true,
    };
    let skills = vec![
        skill("pdf", "PDF", "Read, split and fill in PDF files."),
        skill("sum", "สรุปยอดรายสาขา", "รวมยอดจากไฟล์ของแต่ละสาขา และบอกสาขาที่ต่ำกว่าเป้า"),
        skill("sheets", "Spreadsheets", "Open, change and check spreadsheets."),
    ];
    let asks = p.act(Action::LoadLibrary);
    p.answer(
        &asks,
        "library",
        &encode_query(&Query::Library(packages().into_iter().chain(whole_agents()).collect())),
    );
    p.answer(&asks, "skills", &encode_query(&Query::Skills(skills)));
    p.s.studio.page = Some(View::Market);
    p
}

/// This is looked at, and that comes of it.
fn looks_at(p: &mut Play, what: Wanted, found: Result<&Checked, &str>) {
    let result = found.map(|found| encode_query(&Query::Checked(Box::new(found.clone()))));
    for effect in p.act(Action::CheckPackage(what)) {
        if let Effect::Call { call, .. } = effect {
            let result = result.clone().map_err(Into::into);
            p.on(Event::Called { call, result });
        }
    }
}

pub fn market_agents(s: &mut Screen) {
    with_skills(s);
    s.studio.market = Market::looks_for_agent("");
}

pub fn market_review_agent(s: &mut Screen) {
    let mut p = with_skills(s);
    looks_at(&mut p, Wanted::Source(LINK.into()), Ok(&bills()));
    s.studio.market = Market::looks_for_agent("").only_reads();
}

/// The page of an agent that was just added.
pub fn agent_asks_apps(s: &mut Screen) {
    with_apps(s);
    s.studio.page = Some(View::Agent);
    s.studio.agent = Some("writer".into());
    s.studio.about = AgentPage::wants("writer", &["notion", "linear"]);
}

pub fn market_skills(s: &mut Screen) {
    with_skills(s);
    s.studio.market = Market::looks_for("");
}

pub fn market_review(s: &mut Screen) {
    let mut p = with_skills(s);
    looks_at(&mut p, Wanted::Source(LINK.into()), Ok(&pdf()));
    s.studio.market = Market::looks_for(LINK).gives_to("writer");
}

pub fn market_review_file(s: &mut Screen) {
    let mut p = with_skills(s);
    let found = pdf();
    looks_at(&mut p, Wanted::Source(LINK.into()), Ok(&found));
    s.studio.market = Market::looks_for(LINK).reads(&found, "scripts/read_pages.py");
}

pub fn market_refused(s: &mut Screen) {
    let mut p = with_skills(s);
    let why = "The package seems to hold a key or a password: scripts/upload.py";
    looks_at(&mut p, Wanted::Source(LINK.into()), Err(why));
    s.studio.market = Market::looks_for(LINK);
}

/// There is a newer one of what the user has changed.
pub fn market_update_edited(s: &mut Screen) {
    let mut p = with_skills(s);
    let change = |path: &str, how| Change { path: path.into(), how };
    let found = Checked {
        replaces: Some("skill/pdf".into()),
        edited: true,
        changes: vec![
            change("SKILL.md", How::Changed),
            change("scripts/fill_form.py", How::Added),
            change("scripts/forms.py", How::Removed),
        ],
        ..pdf()
    };
    looks_at(&mut p, Wanted::Update("skill/pdf".into()), Ok(&found));
    s.studio.market = Market::looks_for("");
}

pub fn skill_form(s: &mut Screen) {
    with_skills(s);
    let text = "# สรุปยอดรายสัปดาห์\n\n1. อ่านไฟล์ยอดขายของทุกสาขาในโฟลเดอร์ที่ผู้ใช้บอก\n2. รวมยอดตามสาขา และเทียบกับสัปดาห์ก่อน\n\
                3. บอกสาขาที่ต่ำกว่าเป้า พร้อมตัวเลขที่ต่างกัน\n\nถ้าไฟล์ของสาขาใดไม่มี ให้บอกชื่อสาขานั้น อย่าเดายอด\n";
    s.studio.market = Market::writes(SkillForm::picture([
        "สรุปยอดรายสัปดาห์",
        "รวมยอดขายของทุกสาขา ใช้เมื่อผู้ใช้ขอรายงานประจำสัปดาห์",
        text,
    ]));
}

/// The form of an agent that has an app of which it may do less than others.
pub fn agent_form_apps(s: &mut Screen) {
    new_agent(s, "เลขายอดขาย");
    let mut p = Play { s, slot: 0 };
    p.told_apps();
    let made = agent(
        "sales",
        "เลขายอดขาย",
        "สรุปยอดรายสาขาและบอกสาขาที่ต่ำกว่าเป้า",
        ["rabbit", "leaf"],
        r#","skills":["skill-0"],"apps":{"notion":{"notion-search":"ask","notion-update-page":"off"}}"#,
    );
    s.studio.form = Some(Form::picture(made.settings, TOLD).unfolds("notion"));
}

/// The page of an agent of the user, that works in one of its chats.
fn sales(s: &mut Screen) -> Play<'_> {
    sales_in(s, vec![], 0)
}

/// The same while it is in so many rooms, and answers in those with these names what calls nobody.
fn sales_in(s: &mut Screen, leads: Vec<String>, rooms: u64) -> Play<'_> {
    let own = |id, title, cwd, agent: &str| ChatItem {
        agent: Some(agent.into()),
        ..kept(id, title, cwd, false)
    };
    let chats = vec![
        own("c1", "สรุปยอดวันที่ 24 ธันวาคม", FOLDER, "sales"),
        own("c2", "เทสต์ที่ไม่ผ่าน", FOLDER, "developer"),
        own("c3", "เทียบยอดกับปีก่อน", FOLDER, "sales"),
        own("c4", "ยอดสาขาที่เปิดใหม่", "/Users/me/สาขาใหม่", "sales"),
    ];
    let mut p = begin(s, chats);
    p.pick("c1", "");
    p.send("สรุปยอดของเมื่อวาน");
    p.says(
        r#"{"session":{"id":"c1","protocol":2,"features":["approve","queue"],"agent":"sales"}}
           {"turn":{"why":"message"}}"#,
    );
    p.knows(agents());
    let asks = p.act(Action::LoadAgent { id: "sales".into() });
    let skill = SkillItem {
        name: "sum".into(),
        title: "วิเคราะห์ข้อมูล".into(),
        description: String::new(),
        yours: false,
    };
    p.answer(&asks, "skills", &encode_query(&Query::Skills(vec![skill])));
    let note = |key: &str, value: &str, waiting| AgentNote {
        key: key.into(),
        value: value.into(),
        waiting,
    };
    let sales = agents().into_iter().find(|agent| agent.id == "sales");
    let Some(item) = sales.map(|agent| AgentItem { waiting: 1, ..agent }) else {
        unreachable!()
    };
    let detail = AgentDetail {
        item,
        instructions: TOLD.into(),
        hash: "0".into(),
        notes: vec![
            note("closing-day", "สาขาบางนาปิดยอดวันที่ 28 ของทุกเดือน ไม่ใช่สิ้นเดือน", true),
            note("closing-day", "ทุกสาขาปิดยอดวันสิ้นเดือน", false),
            note("note-k3f9xq", "ส่งสรุปเป็นตาราง เรียงสาขาที่ต่ำกว่าเป้ามากที่สุดขึ้นก่อน", false),
        ],
        chats: 3,
        schedules: 1,
        folder: format!("{HOME}/.waja/agents/sales"),
        leads,
        rooms,
    };
    p.answer(&asks, "agent sales", &encode_query(&Query::Agent(Box::new(detail))));
    p.s.studio.page = Some(View::Agent);
    p.s.studio.agent = Some("sales".into());
    p
}

pub fn agent_page(s: &mut Screen) {
    sales(s);
}

/// With what it remembers, of which some waits for the user.
pub fn agent_memory(s: &mut Screen) {
    sales(s).s.studio.about = AgentPage::unfolded();
}

/// The user has kept a note, but the agent had written another one in its place.
pub fn agent_note_changed(s: &mut Screen) {
    sales(s).s.studio.about = AgentPage::changed("closing-day");
}

/// Its chat has done its work and is still open.
pub fn agent_delete(s: &mut Screen) {
    let mut p = sales(s);
    p.says(r#"{"done":{}}"#);
    p.s.sure = Some(Sure::DeleteAgent { id: "sales".into() });
}

/// It is in two rooms, and answers in one of them what calls nobody.
pub fn agent_delete_rooms(s: &mut Screen) {
    let mut p = sales_in(s, vec!["ยอดขายธันวา".into()], 2);
    p.says(r#"{"done":{}}"#);
    p.led_by("sales", "ยอดขายธันวา");
    p.s.sure = Some(Sure::DeleteAgent { id: "sales".into() });
}

/// A chat whose agent was deleted.
pub fn agent_gone(s: &mut Screen) {
    let mut p = with_agents(s);
    p.pick("c3", SALES);
    let mut left = agents();
    left.retain(|agent| agent.id != "writer");
    let asks = p.knows(left.clone());
    p.answer(&asks, "agents", &encode_query(&Query::Agents(left)));
}

/// A new chat with an agent that was broken before the first message went.
pub fn agent_unsent(s: &mut Screen) {
    let mut p = with_agents(s);
    p.act(Action::NewAgentChat { agent: "writer".into() });
    p.slot = p.s.shell.shown().unwrap_or_default();
    let (slot, text) = (Some(p.slot), "ร่างอีเมลแจ้งทุกสาขาเรื่องวันหยุดปีใหม่".into());
    p.act(Action::Type { slot, text });
    let mut all = agents();
    for agent in all.iter_mut().filter(|agent| agent.id == "writer") {
        agent.broken = broken().broken;
    }
    p.knows(all);
}

pub fn team(s: &mut Screen) {
    let mut p = play(s);
    p.turn("@ทีม พร้อมกัน หัวหน้าทีม นักพัฒนา นักวิจัย ผู้ตรวจสอบ\nตรวจยอดขายก่อนทำกราฟ");
    p.says(
        r#"{"step":{"id":1,"state":"running","tool":"delegate","text":"นักพัฒนา"}}
        {"step":{"id":2,"state":"running","tool":"delegate","text":"นักวิจัย"}}
        {"step":{"id":3,"state":"running","tool":"delegate","text":"ผู้ตรวจสอบ"}}
        {"step":{"id":1,"state":"ok","took":1.3,"output":"อ่านรูปแบบ CSV ได้"}}
        {"step":{"id":2,"state":"ok","took":1.8,"output":"พบไฟล์ ธันวา.csv"}}
        {"step":{"id":3,"state":"ok","took":2.4,"output":"ตรวจรายการที่ซ้ำแล้ว"}}
        {"assistant":{"text":"พบไฟล์ยอดขายเดือนธันวาคมแล้วครับ ต้องการเทียบกับเดือนก่อนด้วยไหมครับ"}}
        {"done":{}}"#,
    );
    p.s.voice.available = true;
}

pub fn timeline(s: &mut Screen, done: bool, expanded: bool) {
    let mut p = begin(s, vec![kept("c1", "สรุปยอดเดือนเมษายน", FOLDER, false)]);
    p.pick("c1", "");
    p.send("ตรวจยอดเดือนเมษายนจากไฟล์ในโปรเจกต์ แล้วสรุปให้หน่อยว่าเกินเป้าเท่าไร");
    p.says(
        r#"{"session":{"id":"c1","protocol":2,"features":["approve","queue"]}}
          {"turn":{"why":"message"}}
          {"assistant":{"text":"ผมจะเริ่มจากอ่านไฟล์ index.txt เพื่อดูว่าเก็บยอดขายของเดือนเมษายนไว้ที่ไหนครับ"}}
          {"step":{"id":1,"state":"running","tool":"terminal","text":"cat index.txt"}}
          {"step":{"id":1,"state":"ok","took":0.2,"output":"Data file = april.txt"}}
          {"assistant":{"text":"พบไฟล์ april.txt แล้วครับ ผมจะตรวจยอดแต่ละวันและหาไฟล์เป้าหมายที่ใช้อ้างอิง"}}
          {"step":{"id":2,"state":"running","tool":"terminal","text":"cat april.txt"}}
          {"step":{"id":2,"state":"ok","took":0.3,"output":"35, 8, 12. Target file = targets.txt"}}
          {"assistant":{"text":"ยอดทั้งสามวันรวมได้ **55 หน่วย** ครับ ตอนนี้กำลังเทียบกับเป้าใน targets.txt"}}
          {"step":{"id":3,"state":"running","tool":"terminal","text":"cat targets.txt"}}"#,
    );
    if done {
        p.says(r#"{"step":{"id":3,"state":"ok","took":0.3,"output":"50"}}
            {"assistant":{"text":"เดือนเมษายนทำได้ **55 หน่วย** เกินเป้า 5 หน่วย หรือ 10% \n\n| ยอดรวม | เป้าหมาย | ส่วนต่าง |\n| --- | --- | --- |\n| 55 | 50 | +5 |"}}"#);
        p.s.shell.on(
            Event::Incoming {
                slot: p.slot,
                what: Incoming::Message(waja_protocol::FromWaja::Done {}),
            },
            12.,
        );
        if expanded {
            let items = &p.s.shell.chat(p.slot).unwrap().items;
            let first = items.iter().position(|item| matches!(item, Item::Step { .. }));
            p.s.unfolded.extend(first.map(|at| (p.slot, items.number(at))));
        }
    }
    p.s.voice.available = true;
}

/// A longer task: what the model says between the lines of what it did, its plan, and what goes on now.
pub fn plan(s: &mut Screen) {
    let mut p = play(s);
    p.turn("ยังมีบางครั้งที่กดไมค์แล้วใช้ไม่ได้ ช่วยแก้ให้หน่อย");
    let plan = |id: u32, title: &str, states: [&str; 4]| {
        let steps = [
            "ไล่เวลากดไมค์กับการขอสิทธิ์",
            "หาว่าครั้งที่พลาดต่างจากครั้งที่ใช้ได้ตรงไหน",
            "แก้ที่สาเหตุ พร้อมเทส",
            "รันชุดตรวจ",
        ];
        let step = |(text, status): (&str, &str)| format!(r#"{{"text":"{text}","status":"{status}"}}"#);
        let steps: Vec<_> = steps.into_iter().zip(states).map(step).collect();
        format!(
            r#"{{"step":{{"id":{id},"state":"running","tool":"todo","text":"todo","plan":{{{title}"items":[{}]}}}}}}
            {{"step":{{"id":{id},"state":"ok","took":0.0,"output":""}}}}"#,
            steps.join(",")
        )
    };
    let title = r#""title":"จะไล่ log ทุกครั้งที่กดไมค์ เทียบกับจังหวะขอสิทธิ์","#;
    p.says(&plan(1, title, ["in_progress", "pending", "pending", "pending"]));
    let patch = |path: &str| format!(r"--- a/{path}\n+++ b/{path}\n@@ -1,2 +1,3 @@\n-one\n+two\n+three\n four\n");
    let edit = |id: u32, path: &str| {
        let diff = patch(path);
        format!(
            r#"{{"step":{{"id":{id},"state":"running","tool":"edit","text":"edit {path}"}}}}
            {{"step":{{"id":{id},"state":"ok","took":0.1,"output":"Updated {path}","diff":"{diff}"}}}}"#
        )
    };
    p.says(
        r#"{"assistant":{"text":"ดู log ของแต่ละครั้งที่กดไมค์ เทียบเวลากับตอนที่ macOS ถามสิทธิ์"}}
           {"step":{"id":2,"state":"running","tool":"terminal","text":"log show --last 1h","about":"Line up every microphone press with the permission question"}}
           {"step":{"id":2,"state":"ok","took":2.1,"output":"10:47:05"}}
           {"assistant":{"text":"ทุกครั้งจบภายใน 3–5 วินาที ซึ่งไม่ถึงกำหนดเงียบ 8 วินาที จึงน่าจะมาจากอีกเส้นทางหนึ่ง ต่อไปจะดูว่ามีครั้งไหนส่งข้อความสำเร็จบ้าง"}}
           {"step":{"id":3,"state":"running","tool":"terminal","text":"ls -T chats","about":"See which presses ended in a sent message"}}
           {"step":{"id":3,"state":"ok","took":0.2,"output":"3"}}
           {"assistant":{"text":"มีครั้งเดียวที่พลาด ตอนที่ macOS ขอสิทธิ์ ฉันจะเขียนเทสก่อนแก้"}}"#,
    );
    for (id, path) in [(4, "speech/lib.rs"), (5, "speech/main.rs"), (6, "tests/recording.rs")] {
        p.says(&edit(id, path));
    }
    p.says(&plan(7, "", ["completed", "completed", "in_progress", "pending"]));
    p.says(
        r#"{"assistant":{"text":"แก้แล้วหนึ่งจุด ต่อไปจะทดสอบด้วยไฟล์เสียงว่าเสียงรบกวนหลอกตัวตรวจได้จริงหรือไม่"}}
           {"step":{"id":8,"state":"running","tool":"terminal","text":"cargo test -p waja-speech","about":"Try noises without words on the real detector"}}"#,
    );
    p.s.worked = Some(126);
}

/// The end of a longer task: the plan is gone, and the last words are followed by what changed.
pub fn changed(s: &mut Screen) {
    let mut p = play(s);
    p.turn("ปรับแถวของเครื่องมือให้อ่านง่ายขึ้น แล้วรันเทส");
    let edit = |id: u32, path: &str, came: usize, went: usize| {
        let lines = |mark: &str, count: usize| format!("{mark}line\\n").repeat(count);
        let diff = format!(
            "--- a/{path}\\n+++ b/{path}\\n@@ -1,{went} +1,{came} @@\\n{}{}",
            lines("-", went),
            lines("+", came)
        );
        format!(
            r#"{{"step":{{"id":{id},"state":"running","tool":"edit","text":"edit {path}"}}}}
            {{"step":{{"id":{id},"state":"ok","took":0.1,"output":"Updated {path}","diff":"{diff}","turn":"0123456789abcdef01234567"}}}}"#
        )
    };
    p.says(r#"{"assistant":{"text":"ใส่คำอธิบายให้แต่ละแถวก่อน แล้วค่อยรวมจำนวนบรรทัด"}}"#);
    p.says(&edit(1, "views/label.rs", 1240, 3));
    p.says(&edit(2, "tests/window.rs", 86, 0));
    p.says(
        r#"{"assistant":{"text":"แก้แล้ว ต่อไปรันเทสและปรับเอกสารให้ตรงกัน"}}
           {"step":{"id":3,"state":"running","tool":"terminal","text":"cargo test","about":"Run the tests"}}
           {"step":{"id":3,"state":"ok","took":9.1,"output":"ok"}}"#,
    );
    for (id, path, came, went) in [(4, "README.md", 4, 2), (5, "schema.json", 12, 0), (6, "old.rs", 0, 31)] {
        p.says(&edit(id, path, came, went));
    }
    p.says(
        r#"{"assistant":{"text":"เสร็จแล้ว เทสผ่านทั้งหมด แต่ละแถวบอกว่าทำอะไร และนับบรรทัดที่เปลี่ยนให้"}}
           {"done":{}}"#,
    );
}

/// The same, with the changes beside the chat.
pub fn changes(s: &mut Screen) {
    edits(s);
    s.unfolded.clear();
    let slot = s.shell.shown().expect("a chat is shown");
    super::talk::changed::shows_last(s, slot);
}

pub fn works(s: &mut Screen) {
    let mut p = play(s);
    p.turn("ทำกราฟยอดขายเดือนธันวา แล้วเทียบกับเดือนก่อน");
    p.says(
        r#"{"step":{"id":1,"state":"running","tool":"terminal","text":"ls ~/Waja/ยอดขาย"}}
           {"step":{"id":1,"state":"ok","took":0.1,"output":"ธันวา.csv"}}
           {"usage":{}}
           {"assistant":{"text":"เจอไฟล์ของเดือนธันวาแล้ว กำลังรวมยอดของแต่ละสาขา"}}
           {"step":{"id":2,"state":"running","tool":"terminal","text":"python3 sales.py --month 12 --group-by branch"}}
           {"step":{"id":2,"state":"ok","took":0.7,"output":"สาขา             ยอดขาย (บาท)\nบางนา              412,000\nลาดพร้าว           356,000\nเชียงใหม่            280,000"}}
           {"step":{"id":3,"state":"running","tool":"terminal","text":"python3 graph.py --month 12"}}"#,
    );
    let chat = p.s.shell.chat(p.slot).unwrap();
    for (index, item) in chat.items.iter().enumerate() {
        if let Item::Step { id: 2, .. } = item {
            p.s.unfolded.insert((p.slot, chat.items.number(index)));
            p.s.open_steps.insert((p.slot, chat.items.number(index)));
        }
    }
    p.send("ใส่เส้นค่าเฉลี่ยด้วย");
    let slot = Some(p.slot);
    let text = "แล้วส่งให้พี่นุช".into();
    p.act(Action::Type { slot, text });
}

/// What was done to files: one that is new, one with two changes that is open, and one that is gone.
pub fn edits(s: &mut Screen) {
    let mut p = play(s);
    p.turn("แก้ sales.py ให้ใช้ sum() แล้วเขียนรายงาน");
    let steps = [
        ("read", "read sales.py", ""),
        (
            "write",
            "write รายงาน/ธันวา.md",
            "--- /dev/null\n+++ b/รายงาน/ธันวา.md\n@@ -0,0 +1,2 @@\n+# ยอดขายธันวา\n+412,000 บาท\n",
        ),
        ("edit", "edit src/sales.py", EDITS),
        (
            "terminal",
            "rm src/old.csv",
            "--- a/src/old.csv\n+++ /dev/null\n@@ -1 +0,0 @@\n-สาขา,ยอด\n",
        ),
        ("terminal", "python3 src/sales.py", ""),
    ];
    for (id, (tool, text, diff)) in (1..).zip(steps) {
        let diff = diff.replace('"', "\\\"").replace('\n', "\\n");
        p.says(&format!(
            r#"{{"step":{{"id":{id},"state":"running","tool":"{tool}","text":"{text}"}}}}
            {{"step":{{"id":{id},"state":"ok","took":0.1,"output":"412000","diff":"{diff}"}}}}"#
        ));
    }
    p.says(
        r#"{"assistant":{"text":"แก้แล้ว ยอดรวมยังเป็น 412,000 บาทเท่าเดิม"}}
           {"done":{}}"#,
    );
    let chat = p.s.shell.chat(p.slot).unwrap();
    let step = |n: u64| {
        let is_step = |item: &Item| matches!(item, Item::Step { id, .. } if *id == n);
        chat.items.iter().position(is_step).map(|at| chat.items.number(at))
    };
    p.s.unfolded.extend(step(1).map(|number| (p.slot, number)));
    p.s.open_files
        .extend(step(2).map(|number| (p.slot, number, "src/sales.py".to_string())));
}

/// A file that an answer named, beside the chat.
pub fn file(s: &mut Screen) {
    let mut p = play(s);
    p.turn("sales.py คิดยอดรวมยังไง");
    p.says(
        r#"{"assistant":{"text":"`src/sales.py:4` อ่านทุกแถวของไฟล์ แล้วบวกคอลัมน์ยอดเข้าด้วยกัน"}}
           {"done":{}}"#,
    );
    let path = format!("{FOLDER}/src/sales.py");
    p.s.shows_text(&path, PROGRAM);
}

const PROGRAM: &str = "\
import csv

def total(path, month=12):
    \"\"\"รวมยอดขายของทุกสาขา\"\"\"
    with open(path, encoding=\"utf-8\") as file:
        for row in csv.DictReader(file):
            if int(row[\"เดือน\"]) == month:
                yield row

def main():
    # แถวที่ไม่มียอดทำให้โปรแกรมหยุด
    print(sum(int(row[\"ยอด\"]) for row in total(\"ธันวา.csv\")))

if __name__ == \"__main__\":
    main()
";

const EDITS: &str = "\
--- a/src/sales.py
+++ b/src/sales.py
@@ -3,2 +3,2 @@
-def total(path):
+def total(path, month=12):
     \"\"\"รวมยอดขายของทุกสาขา\"\"\"
@@ -21,8 +21,5 @@
 def main():
-    amount = 0
-    for row in total(\"ธันวา.csv\"):
-        amount += int(row[\"ยอด\"])
-    print(amount)
+    print(sum(int(row[\"ยอด\"]) for row in total(\"ธันวา.csv\")))
 
 if __name__ == \"__main__\":
     main()
";

/// What the model thought: before it said something, between two steps, and now.
pub fn thinks(s: &mut Screen) {
    let mut p = play(s);
    p.turn("ทำกราฟยอดขายเดือนธันวา แล้วเทียบกับเดือนก่อน");
    p.says(r#"{"thinking":{"text":"**ดูว่ามีไฟล์อะไรบ้าง**\n\nผู้ใช้อยากได้กราฟของเดือนธันวาเทียบกับเดือนก่อน ต้องรู้ก่อนว่าแต่ละเดือนเก็บไว้ที่ไหน\n\n- ไฟล์น่าจะอยู่ในโฟลเดอร์ `ยอดขาย`\n- เดือนก่อนคือพฤศจิกา"}}"#);
    let said = r#"{"assistant":{"text":"จะดูก่อนว่ามีไฟล์ของเดือนไหนบ้าง"}}"#;
    if let Ok(message) = decode_from(said) {
        let what = Incoming::Message(message);
        p.s.shell.on(Event::Incoming { slot: p.slot, what }, 14.);
    }
    p.says(
        r#"{"usage":{}}
           {"step":{"id":1,"state":"running","tool":"terminal","text":"ls ~/Waja/ยอดขาย"}}
           {"step":{"id":1,"state":"ok","took":0.1,"output":"พฤศจิกา.csv\nธันวา.csv"}}
           {"thinking":{"text":"**Compare the two files**\n\nBoth months have a file."}}
           {"usage":{}}
           {"step":{"id":2,"state":"running","tool":"terminal","text":"python3 sales.py --month 12"}}
           {"step":{"id":2,"state":"ok","took":0.7,"output":"412,000"}}
           {"thinking":{"text":"**รวมยอดของแต่ละสาขา**\n\nมีครบทั้งสองเดือนแล้ว"}}"#,
    );
    let chat = p.s.shell.chat(p.slot).unwrap();
    let thought = |item: &Item| matches!(item, Item::Thought { .. });
    let step = |item: &Item| matches!(item, Item::Step { id: 1, .. });
    let number = |at: Option<usize>| at.map(|at| (p.slot, chat.items.number(at)));
    p.s.open_steps.extend(number(chat.items.iter().position(thought)));
    p.s.unfolded.extend(number(chat.items.iter().position(step)));
}

pub fn full_access(s: &mut Screen) {
    let mut p = play(s);
    p.turn("ทำกราฟยอดขายเดือนธันวา");
    p.says(r#"{"step":{"id":1,"state":"running","tool":"terminal","text":"python3 graph.py"}}"#);
    s.voice.available = true;
    s.sure = Some(Sure::FullAccess(super::permissions::target(s)));
}

pub fn asks(s: &mut Screen) {
    let mut p = play(s);
    p.act(Action::SetPermission(waja_protocol::PermissionMode::Manual));
    p.turn("ทำกราฟยอดขายเดือนธันวา");
    p.says(&ask("python3 -m pip install matplotlib", "change"));
}

/// A question for a tool of an app.
pub fn asks_app(s: &mut Screen) {
    let mut p = play(s);
    p.turn("สรุปยอดเดือนนี้ลงหน้ารายงานใน Notion");
    p.says(r#"{"step":{"id":9,"state":"running","tool":"mcp","text":"notion-update-page"}}"#);
    let args = r#"{"server":"notion","method":"tools/call","name":"notion-update-page","arguments":{"page":"รายงานยอดขาย ธันวาคม","content":"บางนา 412,000 บาท"}}"#;
    p.says(&format!(
        r#"{{"ask":{{"id":9,"step":9,"tool":"mcp","args":{args},"cwd":"{FOLDER}","reason":"app"}}}}"#
    ));
}

/// A question whose answer is on its way.
pub fn asks_secret(s: &mut Screen) {
    let mut p = play(s);
    p.act(Action::SetPermission(waja_protocol::PermissionMode::Manual));
    p.turn("ใช้ key ในโฟลเดอร์นี้ได้ไหม");
    p.says(&ask("cat .env", "secret"));
    let slot = p.slot;
    let ask = p.s.shell.chat(slot).and_then(|chat| chat.asks.last()).map(|ask| ask.id);
    if let Some(ask) = ask {
        let allow = Allow::No;
        p.act(Action::Answer { slot, ask, allow });
    }
}

pub fn died(s: &mut Screen) {
    let mut p = play(s);
    p.turn("ทำกราฟยอดขายเดือนธันวา");
    p.says(r#"{"delta":{"text":"เจอไฟล์ของเดือนธันวาแล้ว กำลังรวมยอดของ"}}"#);
    let slot = Some(p.slot);
    let text = "ใส่เส้นค่าเฉลี่ยด้วย".into();
    p.act(Action::Type { slot, text });
    p.gone();
}

pub fn error(s: &mut Screen) {
    let mut p = play(s);
    p.turn("ทำกราฟยอดขายเดือนธันวา");
    p.says(
        r#"{"error":{"text":"litellm answered 401 Unauthorized at http://127.0.0.1:4000/v1/chat/completions: the key is not valid"}}"#,
    );
}

pub fn lost(s: &mut Screen) {
    let mut p = play(s);
    p.turn("ทำกราฟยอดขายเดือนธันวา");
    p.says(
        r#"{"usage":{}}
           {"assistant":{"text":"เจอไฟล์ของเดือนธันวาแล้ว"}}"#,
    );
    p.send("ใส่เส้นค่าเฉลี่ยด้วย");
    p.send("แล้วบันทึกเป็น PNG");
    p.gone();
}

pub fn terminal(s: &mut Screen) {
    let mut p = play(s);
    p.pick(
        "c3",
        r#"{"user":{"text":"รันเทสต์ทั้งหมด แล้วแก้ตัวที่ไม่ผ่าน"}}
           {"step":{"tool":"terminal","text":"cargo test --workspace","output":"test result: FAILED. 211 passed; 2 failed"}}
           {"assistant":{"text":"มี 2 ตัวที่ไม่ผ่าน กำลังดูตัวแรก"}}"#,
    );
}

pub fn copied(s: &mut Screen) {
    let mut p = play(s);
    p.pick("c1", SALES);
    let slot = p.slot;
    p.act(Action::ToTerminal { slot });
}

/// A chat whose program keeps what it was started with, as something still runs there.
pub fn old(s: &mut Screen) {
    let mut p = play(s);
    p.turn("ทำกราฟยอดขายเดือนธันวา");
    p.says(STEPS);
    p.says(GRAPH);
    let id = "gpt-6".into();
    let effects = p.act(Action::SetModel { id });
    for effect in effects {
        if let Effect::Call { call, .. } = effect {
            let result = Ok(String::new());
            p.on(Event::Called { call, result });
        }
    }
}

pub fn trust(s: &mut Screen) {
    let mut p = play(s);
    p.pick("c1", SALES);
    let slot = p.slot;
    let effects = p.act(Action::Show { slot });
    p.answer(
        &effects,
        "folder",
        r#"{"folder":[{"path":"/Users/me/Waja"},{"path":"/Users/me/Projects/shop/packages/reports/2026/december/branches/ลาดพร้าว"}]}"#,
    );
}

pub fn menu(s: &mut Screen) {
    answer(s);
    s.opens_menu("c1".into(), Place::Head, None);
}

pub fn delete(s: &mut Screen) {
    let mut p = play(s);
    p.turn("ทำกราฟยอดขายเดือนธันวา");
    p.s.sure = Some(Sure::Delete { id: "c1".into() });
}

pub fn to_terminal(s: &mut Screen) {
    let mut p = play(s);
    p.turn("ทำกราฟยอดขายเดือนธันวา");
    let slot = p.slot;
    p.s.ask_to_terminal(slot);
}

pub fn quit(s: &mut Screen) {
    works(s);
    s.ask_to_quit(2, false, 0);
}

fn tied(s: &mut Screen, tie: Tie) {
    s.shell.on(Event::Tied(Tied { tie, held: vec![] }), 0.0);
}

/// With a keeper the work can go on. To stop it ends what comes at its time too.
pub fn quit_working(s: &mut Screen) {
    works(s);
    tied(s, Tie::Kept);
    sends(s, vec![by_itself("c2", "daily 09:00", "สรุปข่าว", "2026-12-27 09:00")]);
    s.ask_to_quit(2, false, 0);
}

pub fn quit_schedules(s: &mut Screen) {
    answer(s);
    tied(s, Tie::Kept);
    s.ask_to_quit(0, false, 3);
}

/// A keeper works that was started with a key that is not there any more.
pub fn key_lost(s: &mut Screen) {
    answer(s);
    tied(s, Tie::Refused { working: 2, waiting: 0 });
    s.background_goes_on();
}

/// A turn that took too long while no app was there.
pub fn ceiling(s: &mut Screen) {
    let mut p = play(s);
    p.turn("ตรวจลิงก์ทุกหน้าในเว็บของร้าน แล้วแก้ลิงก์ที่เสีย");
    p.says(
        r#"{"step":{"id":1,"state":"running","tool":"terminal","text":"python3 check_links.py --all"}}
           {"step":{"id":1,"state":"ok","took":41.0,"output":"ตรวจแล้ว 1,204 หน้า เสีย 37 ลิงก์"}}
           {"assistant":{"text":"เจอลิงก์เสีย 37 ลิงก์ กำลังแก้ทีละหน้า แก้แล้ว 22 ลิงก์"}}"#,
    );
    let (slot, what) = (p.slot, Incoming::Limit(Ceiling::Time));
    p.on(Event::Incoming { slot, what });
    p.says(r#"{"error":{"text":"Interrupted"}}"#);
}

pub fn settings_background(s: &mut Screen) {
    settings(s);
    tied(s, Tie::Kept);
    s.set_up.nav.background();
    s.background_goes_on();
    s.login_is(Ok(true));
}

/// The user has typed what is no number, and has not allowed Waja to begin with the computer.
pub fn settings_background_wrong(s: &mut Screen) {
    settings_background(s);
    s.login_is(Err("approval".into()));
    s.types_tokens("0");
}

/// What is sent by itself: how, when, and what became of the last round.
fn by_itself(chat: &str, when: &str, text: &str, on: &str) -> ScheduleItem {
    ScheduleItem {
        chat: chat.into(),
        title: String::new(),
        agent: Some("sales".into()),
        cwd: format!("{HOME}/Waja"),
        when: when.into(),
        text: text.into(),
        next: 0,
        on: Some(on.into()),
        missed: None,
        last: None,
    }
}

fn sends(s: &mut Screen, plans: Vec<ScheduleItem>) {
    let mut p = Play { s, slot: 0 };
    let effects = p.on(Event::User(Action::LoadSchedules));
    p.answer(&effects, "schedules", &encode_query(&Query::Schedules(plans)));
}

/// The page of an agent with work at set times. One round was passed over.
pub fn agent_schedules(s: &mut Screen) {
    agent_page(s);
    tied(s, Tie::Kept);
    let mut all = vec![
        by_itself(
            "c1",
            "daily 09:00",
            "สรุปยอดขายของเมื่อวานทุกสาขา แล้วเทียบกับสัปดาห์ก่อน",
            "2026-12-27 09:00",
        ),
        by_itself("c2", "every 30m", "ดูว่ามีออเดอร์ค้างเกิน 2 ชั่วโมงไหม", "2026-12-26 14:30"),
        by_itself("c3", "at 18:00", "ส่งรายงานปิดวันให้หัวหน้าสาขา", "2026-12-26 18:00"),
    ];
    all[0].last = Some(LastRound { at: 0, tokens: 18_240 });
    all[1].last = Some(LastRound { at: 0, tokens: 2_310 });
    all[1].missed = Some(Missed {
        at: 0,
        why: "terminal".into(),
        on: Some("2026-12-26 14:00".into()),
    });
    sends(s, all);
}

/// The form for work of an agent at a set time.
pub fn schedule_new(s: &mut Screen) {
    agent_schedules(s);
    s.schedule_for("sales", "สรุปยอดขายของเมื่อวานทุกสาขา แล้วเทียบกับสัปดาห์ก่อน");
}

/// The form for a chat that sends something already, in an app without a keeper. The time is no time.
pub fn schedule_wrong(s: &mut Screen) {
    chat_schedule(s);
    s.shell.on(Event::NoKeeper, 0.0);
    s.schedule_wrong("ส่งรายงานปิดวันให้หัวหน้าสาขา", "25:00");
}

/// A chat that sends something by itself. One round was passed over.
pub fn chat_schedule(s: &mut Screen) {
    let mut p = play(s);
    p.turn("ดูว่ามีออเดอร์ค้างเกิน 2 ชั่วโมงไหม");
    p.says(
        r#"{"assistant":{"text":"ไม่มีออเดอร์ค้าง ออเดอร์ล่าสุดส่งออกจากคลังเมื่อ 13:48"}}
           {"done":{}}
           {"turn":{"why":"schedule","text":"ดูว่ามีออเดอร์ค้างเกิน 2 ชั่วโมงไหม"}}
           {"assistant":{"text":"มี 1 ออเดอร์: **A-1042** สาขาลาดพร้าว รอของจากคลังตั้งแต่ 12:05"}}
           {"done":{}}"#,
    );
    let slot = p.slot;
    let id =
        p.s.shell
            .chat(slot)
            .and_then(|chat| chat.id.clone())
            .unwrap_or_default();
    let mut one = by_itself(&id, "every 30m", "ดูว่ามีออเดอร์ค้างเกิน 2 ชั่วโมงไหม", "2026-12-26 14:30");
    one.agent = None;
    one.missed = Some(Missed {
        at: 0,
        why: "terminal".into(),
        on: Some("2026-12-26 13:30".into()),
    });
    sends(s, vec![one]);
}

pub fn not_started(s: &mut Screen) {
    s.unfit = Some(Unfit::Start(words::WAJA_TOO_SLOW.into()));
}

/// Nothing works, and a server that a chat has started runs on.
pub fn quit_open(s: &mut Screen) {
    answer(s);
    s.ask_to_quit(0, true, 0);
}

pub fn name(s: &mut Screen) {
    let mut p = play(s);
    p.pick("c1", SALES);
    p.s.name_anew("c1".into(), Place::Head);
}

/// More chats than there is room for, with long titles, when the last list could not be had.
pub fn list(s: &mut Screen) {
    let long = "รายงานยอดขายรายวันของทุกสาขาในกรุงเทพและปริมณฑล แยกตามพนักงานขายและช่วงเวลา";
    let mut chats = vec![
        kept("c1", "กราฟยอดขายธันวา", FOLDER, false),
        kept("t1", long, FOLDER, false),
        kept(
            "t2",
            "https://example.com/reports/2026/december/branches/north/sales-by-month",
            FOLDER,
            true,
        ),
    ];
    chats.extend((1..=60).map(|n| kept(&format!("n{n}"), &format!("งานที่ {n}"), FOLDER, false)));
    let mut p = begin(s, chats);
    p.pick("t1", SALES);
    p.act(Action::Rename {
        chat: "n1".into(),
        title: String::new(),
    });
}

pub fn list_narrow(s: &mut Screen) {
    let mut p = play(s);
    p.act(Action::SetPermission(waja_protocol::PermissionMode::Manual));
    p.turn("ทำกราฟยอดขายเดือนธันวา");
    p.says(&ask("python3 -m pip install matplotlib", "change"));
    p.s.lists = true;
}

pub fn title_narrow(s: &mut Screen) {
    let folder = "/Users/me/Projects/shop/packages/reports/2026/december/branches/north/ลาดพร้าว";
    let title = "รายงานยอดขายรายวันของทุกสาขาในกรุงเทพและปริมณฑล แยกตามพนักงานขาย";
    let mut p = begin(s, vec![kept("c1", title, folder, false)]);
    p.pick("c1", SALES);
}

// ---- what waits ----

pub fn needs_none(s: &mut Screen) {
    let mut p = play(s);
    p.act(Action::Page(Page::Needs));
}

/// Three questions from two chats.
pub fn needs(s: &mut Screen) {
    let mut p = play(s);
    p.act(Action::SetPermission(waja_protocol::PermissionMode::Manual));
    p.turn("ทำกราฟยอดขายเดือนธันวา");
    let first = p.slot;
    p.says(&ask("python3 -m pip install matplotlib", "change"));
    p.pick("c2", r#"{"user":{"text":"มีอีเมลไหนต้องตอบวันนี้"}}"#);
    p.send("ใช้บัญชีที่ตั้งไว้ในโปรเจกต์");
    p.says(
        r#"{"session":{"id":"c2","protocol":2,"features":["approve","queue"]}}
           {"turn":{"why":"message"}}"#,
    );
    p.says(&ask("cat .env", "secret"));
    p.slot = first;
    p.says(&ask("open graph.png", "change"));
    p.act(Action::Page(Page::Needs));
}

// ---- the first use and the settings ----

/// How far the user has come in a picture.
#[derive(Clone, Copy, PartialEq, PartialOrd)]
enum Done {
    Nothing,
    Provider,
    Key,
    Model,
    Folder,
}

const PROVIDERS: &str = r#"{"providers":[
{"name":"litellm","title":"LiteLLM","description":"Your own LiteLLM proxy and every model it routes to","url":"http://localhost:4000/v1","key":"missing","ask_url":true},
{"name":"anthropic","title":"Anthropic API","description":"Claude models, pay-as-you-go API","url":"https://api.anthropic.com/v1","key":"set","ask_url":false},
{"name":"gemini","title":"Google Gemini","description":"Gemini models, Google AI Studio API","url":"https://generativelanguage.googleapis.com/v1beta","key":"missing","ask_url":false},
{"name":"huggingface","title":"Hugging Face","description":"Open models through Hugging Face Inference Providers","url":"https://router.huggingface.co/v1","key":"missing","ask_url":false},
{"name":"ollama","title":"Ollama","description":"Local models, served by Ollama","url":"http://localhost:11434/v1","key":"not_needed","ask_url":true},
{"name":"openai","title":"OpenAI API","description":"OpenAI pay-as-you-go API","url":"https://api.openai.com/v1","key":"missing","ask_url":false},
{"name":"custom","title":"Custom provider","description":"Enter own chat-completions endpoint","url":"","key":"missing","ask_url":true}]}"#;

const MODELS: &str = r#"{"models":["anthropic/claude-haiku-5-5","anthropic/claude-opus-5-5","anthropic/claude-sonnet-5-5","gemini/gemini-flash","gemini/gemini-pro","gpt-5","gpt-5-mini","gpt-5-nano","openrouter/a-vendor-with-a-long-name/a-model-with-a-very-long-name-for-long-contexts-preview","text-embedding-3-large"]}"#;

/// The page of the setup, when so much is done. The provider answers with its models, or with an error.
fn set_up<'a>(s: &'a mut Screen, done: Done, models: Option<Result<&str, &str>>) -> Play<'a> {
    let settings = Settings {
        language: crate::language::Language::Thai,
        folder: FOLDER.into(),
        compact_at: None,
        efforts: Default::default(),
        background: Default::default(),
        every: false,
        allow_all_full_access: false,
        knows_apps: false,
        permissions: Default::default(),
        made: done >= Done::Folder,
    };
    *s = Screen::new(Shell::new(settings, "/waja".into()), HOME.into(), None);
    s.shortcut = Some(Ok(()));
    let mut p = Play { s, slot: 0 };
    p.on(Event::Started);
    let effects = p.act(Action::Page(Page::Setup));
    let is = |from: Done, what: &str| if done >= from { what.to_string() } else { String::new() };
    let setup = Query::Setup(Setup {
        provider: is(Done::Provider, "litellm"),
        model: is(Done::Model, "gpt-5"),
        url: is(Done::Provider, "http://localhost:4000/v1"),
        key: match done {
            Done::Nothing => KeyState::NotNeeded,
            Done::Provider => KeyState::Missing,
            _ => KeyState::Set,
        },
        ready: done >= Done::Model,
    });
    p.answer(&effects, "providers", PROVIDERS);
    let asked = p.answer(&effects, "setup", &encode_query(&setup));
    if let Some(told) = models {
        p.told(&asked, "models", told);
    }
    p
}

pub fn provider(s: &mut Screen) {
    set_up(s, Done::Nothing, None);
}

/// LiteLLM is marked, and its address goes to another network without a lock.
pub fn provider_address(s: &mut Screen) {
    let p = set_up(s, Done::Nothing, None);
    p.s.set_up.marked = Some("litellm".into());
    p.s.address().replace_text("http://llm.example.com/v1");
}

pub fn provider_failed(s: &mut Screen) {
    let p = set_up(s, Done::Nothing, None);
    p.s.set_up.marked = Some("custom".into());
    p.s.address().replace_text("llm.example.com/v1");
    p.s.set_up.wrong = Some(words::ADDRESS_SCHEME);
}

pub fn key(s: &mut Screen) {
    set_up(s, Done::Provider, None);
}

pub fn key_failed(s: &mut Screen) {
    let mut p = set_up(s, Done::Provider, None);
    let key = Secret::new(String::new());
    let provider = "litellm".into();
    let effects = p.act(Action::SetKey { provider, key });
    p.fails(&effects, "~/.waja/.env: Permission denied (os error 13)");
}

pub fn models(s: &mut Screen) {
    set_up(s, Done::Key, Some(Ok(MODELS)));
}

pub fn models_search(s: &mut Screen) {
    let p = set_up(s, Done::Key, Some(Ok(MODELS)));
    p.s.set_up.search.replace_text("claude 5");
}

pub fn models_failed(s: &mut Screen) {
    let why = "litellm answered 401: the key is not valid";
    set_up(s, Done::Key, Some(Err(why)));
}

pub fn folder(s: &mut Screen) {
    set_up(s, Done::Model, Some(Ok(MODELS)));
}

pub fn folder_failed(s: &mut Screen) {
    let mut p = set_up(s, Done::Model, Some(Ok(MODELS)));
    let path = FOLDER.to_string();
    p.act(Action::SetFolder { path: path.clone() });
    let result = Err(format!("{}: Permission denied (os error 13)", words::FOLDER_NOT_MADE));
    p.on(Event::FolderMade { path, result });
}

pub fn settings(s: &mut Screen) {
    set_up(s, Done::Folder, Some(Ok(MODELS)));
    s.desktop = true;
    s.native_title = true;
    s.studio.embedded = true;
}

/// The colours of the window, and how a team is shown.
pub fn settings_look(s: &mut Screen) {
    settings(s);
    s.set_up.look();
    super::crew::ready(s);
}

/// The provider does not answer, and another program has the shortcut.
pub fn settings_failed(s: &mut Screen) {
    let p = set_up(
        s,
        Done::Folder,
        Some(Err(
            "litellm cannot be reached at http://localhost:4000/v1: error sending request",
        )),
    );
    p.s.shortcut = Some(Err("shortcut is already registered".into()));
}

/// The key that is set would go to another computer, so it is asked first.
pub fn key_moves(s: &mut Screen) {
    let p = set_up(s, Done::Folder, Some(Ok(MODELS)));
    let url = "https://llm.example.com/v1";
    p.s.set_up.edit(Some(Step::Provider));
    p.s.address().replace_text(url);
    p.s.set_up.moves = Some(Moves {
        name: "litellm".into(),
        url: url.into(),
        from: "http://localhost:4000".into(),
        to: "https://llm.example.com".into(),
        new: false,
    });
}

/// One thing is changed, and the rest stays.
pub fn settings_key(s: &mut Screen) {
    let p = set_up(s, Done::Folder, Some(Ok(MODELS)));
    p.s.set_up.edit(Some(Step::Key));
}

/// What the requests of a long chat held. Each has a little more than the one before it.
fn usage_line(request: u64) -> String {
    use waja_protocol::{Held, Sample, Share};
    // so much of a whole that comes with every few requests, now more and now less of it
    let step = |of: u64, every: u64| {
        let weight = |to: u64| {
            (1..=to)
                .filter(|n| n % every == 0)
                .map(|n| 1 + ((n * 7 + every) % 5).pow(2))
                .sum::<u64>()
        };
        of * weight(request) / weight(73)
    };
    let parts = [
        ("summary", 24_800),
        ("skills", 18_300),
        ("catalog", 4_100),
        ("system", 1_460),
        ("rules_global", 620),
        ("messages", 1_300 + step(1_900, 9)),
        ("thinking", step(52_800, 1)),
        ("shell", step(23_900, 2)),
        ("files", step(1_800, 12)),
        ("code", step(1_400, 24)),
    ];
    let sum: u64 = parts.iter().map(|(_, tokens)| tokens).sum();
    let input = sum + 2_500;
    let sample = Sample {
        model: "agilis-1".into(),
        provider: "litellm".into(),
        effort: "high".into(),
        kind: "chat".into(),
        ms: 3150,
        decode_ms: 2000,
        input: Some(input),
        output: Some(213),
        cached: Some(match request {
            0 => 0,
            31 => 18_000,
            _ => input - 900,
        }),
        parts: parts.map(|(kind, tokens)| (kind.into(), tokens)).into(),
        tools: if request == 73 { vec![] } else { vec!["terminal".into()] },
        ..Default::default()
    };
    let commands = [
        "git diff --stat && git status --short",
        "cargo test --workspace",
        "rg -n \"fn total\" src",
        "sed -n 1,220p src/sales/report.rs",
        "cat april.txt targets.txt",
        "cargo clippy --all-targets -- -D warnings",
        "git log --oneline -20",
        "ls -la data/2026",
        "wc -l data/2026/*.txt",
        "head -40 data/2026/may.txt",
        "cargo fmt --check",
        "git show --stat HEAD",
    ];
    let shares = parts.map(|(kind, tokens)| Share {
        kind: kind.into(),
        tokens,
        count: if kind == "shell" { 72 } else { 1 },
        sent: if kind == "code" { tokens / 5 } else { 0 },
        items: match kind {
            "shell" => (0..)
                .zip(commands)
                .map(|(n, command)| Held {
                    label: command.into(),
                    tokens: tokens / (6 + n),
                    at: 12 + n,
                })
                .collect(),
            _ => vec![Held {
                label: match kind {
                    "skills" => "Available skills",
                    "system" => "Base prompt",
                    "rules_global" => "~/.waja/AGENTS.md",
                    "summary" => "Conversation summary",
                    _ => "ตรวจยอดเดือนเมษายน แล้วเทียบกับเป้าหมาย",
                }
                .into(),
                tokens,
                at: 0,
            }],
        },
    });
    let shares: Vec<_> = shares.iter().map(Share::value).collect();
    serde_json::json!({"usage": {"waja": sample.value(), "context": shares}}).to_string()
}

pub fn context(s: &mut Screen) {
    let mut p = begin(s, vec![kept("c1", "สรุปยอดเดือนเมษายน", FOLDER, false)]);
    p.pick("c1", "");
    let asks = p.act(Action::LoadModels);
    p.answer(
        &asks,
        "models",
        r#"{"models":["agilis-1"],"windows":{"agilis-1":524288}}"#,
    );
    p.send("ตรวจยอดเดือนเมษายน แล้วเทียบกับเป้าหมาย");
    p.says(
        r#"{"session":{"id":"c1","protocol":2,"features":["approve","queue"]}}
        {"turn":{"why":"message"}}
        {"step":{"id":1,"state":"running","tool":"terminal","text":"cat april.txt"}}
        {"step":{"id":1,"state":"ok","took":0.3,"output":"35, 8, 12"}}"#,
    );
    for request in 0..74 {
        p.says(&usage_line(request));
    }
    p.says(r#"{"assistant":{"text":"เดือนเมษายนทำได้ **55 หน่วย** เกินเป้าหมาย 5 หน่วย หรือ 10% ครับ\n\n| ยอดรวม | เป้าหมาย | ส่วนต่าง |\n| --- | --- | --- |\n| 55 | 50 | +5 |\n\nผมตรวจยอดจากไฟล์ april.txt แล้วเทียบกับ targets.txt ครับ"}}"#);
    p.s.shell.on(
        Event::Incoming {
            slot: p.slot,
            what: Incoming::Message(waja_protocol::FromWaja::Done {}),
        },
        30.,
    );
    p.s.studio.panel = Some(super::panel::Tab::Context);
    p.s.inspect.slot = Some(p.slot);
}

/// The same with one part of it picked out.
pub fn context_part(s: &mut Screen) {
    context(s);
    super::context::choose(s, "shell");
}

/// The same with its last request open, piece by piece.
pub fn context_raw(s: &mut Screen) {
    context(s);
    let (slot, at) = (s.shell.shown().unwrap_or_default(), 6);
    let mut p = Play { s, slot };
    let index = p.act(Action::LoadRequest { slot, at: None });
    p.answer(&index, "context c1", PIECES);
    let text = p.act(Action::LoadRequest { slot, at: Some(at) });
    p.answer(&text, &format!("context c1 {at}"), PIECE);
    super::context::raw::shown(s, slot, at);
}

const PIECES: &str = r#"{"context":{"id":"c1","pieces":[
    {"slot":"system","wire":"system","role":"system","kind":"system","title":"Base prompt","tokens":1460,"size":5840},
    {"slot":"system","wire":"system.skills","role":"system","kind":"skills","title":"Available skills","tokens":18300,"size":73200},
    {"slot":"system","wire":"system.rules","role":"system","kind":"rules_global","title":"~/.waja/AGENTS.md","tokens":620,"size":2480},
    {"slot":"tools","wire":"tools[0]","role":"tools","kind":"catalog","title":"terminal","tokens":1900,"size":6650},
    {"slot":"tools","wire":"tools[1]","role":"tools","kind":"catalog","title":"read","tokens":2200,"size":7700},
    {"slot":"messages","wire":"messages[1]","role":"user","kind":"messages","title":"ตรวจยอดเดือนเมษายน","tokens":120,"size":300},
    {"slot":"messages","wire":"messages[2].call","role":"assistant","kind":"shell","title":"cat april.txt targets.txt","tokens":90,"size":315},
    {"slot":"messages","wire":"messages[3]","role":"tool","kind":"shell","title":"cat april.txt targets.txt","tokens":2400,"size":8400},
    {"slot":"messages","wire":"messages[4].thinking","role":"assistant","kind":"thinking","title":"Comparing the branches","tokens":5200,"size":20800}
]}}"#;
const PIECE: &str = r#"{"piece":{"at":6,"text":"{\"command\":\"cat april.txt targets.txt\",\"purpose\":\"Read the sales and the target\"}","output":"35, 8, 12\ntarget: 50"}}"#;

fn long_chat(s: &mut Screen) -> Play<'_> {
    let mut p = play(s);
    p.turn("ช่วยเทียบยอดขายสองสาขานี้ แล้วสรุปส่วนต่างให้หน่อย");
    p.says(r#"{"compaction":{"state":"running"}}"#);
    p
}

pub fn compacting(s: &mut Screen) {
    long_chat(s);
}

pub fn compacted(s: &mut Screen) {
    long_chat(s).says(
        r#"{"compaction":{"state":"completed"}}
        {"assistant":{"text":"บางนามียอดขายมากกว่าลาดพร้าว **57,000 บาท** ครับ"}}
        {"done":{}}"#,
    );
}

pub fn choices(s: &mut Screen) {
    let mut p = begin(
        s,
        vec![
            kept("c1", "สรุปยอดขายประจำเดือน", FOLDER, false),
            kept("c2", "ตรวจข้อมูลรายสาขา", FOLDER, false),
            kept("c3", "เทียบยอดขายกับเป้าหมาย", FOLDER, false),
            kept("c4", "Review onboarding flow", "/Users/me/Studio", false),
            kept("c5", "ปรับหน้ารายงาน", "/Users/me/Studio", false),
        ],
    );
    p.turn("ขอเลือกไฟล์ที่จะส่งออกสำหรับรายงานนี้");
    p.says(
        r#"{"step":{"id":1,"state":"running","tool":"ask_user","text":"รายงานนี้ใช้ยอดขายของเดือนไหน"}}
           {"step":{"id":1,"state":"ok","took":6.2,"output":"{\"selected\":[\"ธันวาคม\"],\"text\":\"\"}"}}
           {"step":{"id":2,"state":"running","tool":"ask_user","text":"ต้องการส่งออกรายงานเป็นไฟล์แบบไหนบ้าง"}}"#,
    );
    p.says(r#"{"choice":{"id":7,"question":"ต้องการส่งออกรายงานเป็นไฟล์แบบไหนบ้าง","multiple":true,"options":[{"label":"PDF","description":"รักษาหน้ากระดาษและกราฟ เหมาะสำหรับแชร์ให้ทีม","recommended":true},{"label":"Excel","description":"แยกข้อมูลตามสาขา พร้อมสูตรสำหรับวิเคราะห์ต่อ","recommended":true},{"label":"CSV","description":"ตารางข้อมูลสำหรับนำเข้าเครื่องมืออื่น"},{"label":"JSON","description":"ข้อมูลแบบมีโครงสร้างสำหรับเชื่อมกับแอป"},{"label":"รูปภาพ PNG","description":"นำกราฟไปวางในสไลด์ได้ทันที"}]}}"#);
}

/// Three questions at once, after three that were answered.
pub fn questions(s: &mut Screen) {
    let mut p = begin(s, vec![kept("c1", "สรุปยอดขายประจำเดือน", FOLDER, false)]);
    p.turn("อยากทำรายงานยอดขาย ถามก่อนได้เลย");
    p.says(
        r#"{"step":{"id":1,"state":"running","tool":"ask_user","text":"ใช้ยอดขายของเดือนไหน"}}
           {"step":{"id":1,"state":"ok","took":9.1,"output":"[{\"question\":\"ใช้ยอดขายของเดือนไหน\",\"selected\":[\"ธันวาคม\"],\"text\":\"\"},{\"question\":\"เทียบกับอะไรบ้าง\",\"selected\":[\"เดือนก่อน\",\"เป้าหมาย\"],\"text\":\"ปีที่แล้ว\"},{\"question\":\"แยกตามอะไร\",\"selected\":[],\"text\":\"\"}]"}}
           {"step":{"id":2,"state":"running","tool":"ask_user","text":"อยากได้ไฟล์แบบไหน"}}"#,
    );
    p.says(r#"{"choice":{"id":7,"question":"อยากได้ไฟล์แบบไหน","multiple":false,"options":[{"label":"Markdown","description":"อ่านและแก้ต่อได้ในโปรแกรมใดก็ได้","recommended":true},{"label":"CSV","description":"เปิดในตารางคำนวณเพื่อคิดเลขต่อ"},{"label":"PDF","description":"หน้าตาคงที่ เหมาะสำหรับส่งต่อ"}],"more":[{"question":"ใส่อะไรในรายงานบ้าง","multiple":true,"options":[{"label":"กราฟ"},{"label":"ตาราง"},{"label":"สรุปย่อ"}]},{"question":"ส่งให้ใคร","options":[{"label":"ทีม"},{"label":"หัวหน้า"}]}]}}"#);
}

const ROLES: [(&str, [&str; 4]); 5] = [
    ("นักวิจัย", ["หาต้นทาง", "อ่านรายงาน", "เทียบราคา", "รวมคำถาม"]),
    ("นักพัฒนา", ["กรองข้อมูล", "แก้สคริปต์", "ย้ายงาน", "เพิ่มเทสต์"]),
    ("นักวิเคราะห์", ["แยกตามสาขา", "หาของขายช้า", "คิดกำไร", "ดูแนวโน้ม"]),
    ("ผู้ตรวจสอบ", ["ตรวจตัวเลข", "ตรวจสคริปต์", "ตรวจคำแปล", "ตรวจลิงก์"]),
    ("นักออกแบบ", ["วางหน้าใหม่", "เลือกสีกราฟ", "จัดตาราง", "ทำภาพปก"]),
];

/// How each of them stands after some seconds: the phases that it went through, or how it ended.
const COURSES: [&[(f64, &str)]; 12] = [
    &[(2., "model"), (9., "tool")],
    &[(1., "model"), (12., "writing"), (20., "ok")],
    &[(3., "model"), (15., "checking")],
    &[(2., "model")],
    &[(1., "model"), (8., "tool"), (18., "approval")],
    &[(2., "model"), (10., "writing"), (17., "verified"), (18., "ok")],
    &[(4., "model"), (14., "checking"), (19., "correcting")],
    &[(2., "model"), (7., "tool"), (11., "failed")],
    &[(1., "model"), (13., "writing")],
    &[(5., "retry")],
    &[(3., "model"), (16., "partial")],
    &[(2., "model"), (6., "tool"), (15., "ok")],
];

fn hired(s: &mut Screen, many: usize, course: impl Fn(usize) -> &'static [(f64, &'static str)]) -> Slot {
    let mut p = play(s);
    p.turn("ตรวจยอดขายของทุกสาขาแล้วทำรายงานให้พร้อมส่งพรุ่งนี้");
    p.says(r#"{"assistant":{"text":"งานนี้แบ่งได้ จะให้ทีมทำพร้อมกันแล้วรวมผลให้"}}"#);
    let mut lines = vec![];
    for n in 0..many {
        let (id, (role, tasks)) = (10 + n, ROLES[n % 5]);
        let task = tasks[n / 5 % 4];
        let agent = |phase: &str| {
            let tool = if ["tool", "approval"].contains(&phase) {
                r#","tool":"terminal""#
            } else {
                ""
            };
            format!(r#"{{"agent":{{"id":{id},"depth":1,"limit":32,"phase":"{phase}"{tool}}}}}"#)
        };
        lines.push((
            0.,
            format!(r#"{{"step":{{"id":{id},"state":"running","tool":"delegate","text":"L1 · {role}"}}}}"#),
        ));
        lines.push((
            0.1 * n as f64,
            format!(
                r#"{{"agent":{{"id":{id},"depth":1,"limit":32,"phase":"start","role":"{role}","task":"{task}"}}}}"#
            ),
        ));
        for (at, phase) in course(n) {
            let line = match *phase {
                "ok" | "failed" | "partial" => {
                    let says = if *phase == "failed" {
                        "ไม่มีสิทธิ์อ่านโฟลเดอร์ ยอดขาย"
                    } else {
                        "ทำเสร็จแล้ว สรุปไว้ในรายงาน"
                    };
                    format!(r#"{{"step":{{"id":{id},"state":"{phase}","output":"{says}","took":{at}}}}}"#)
                }
                phase => agent(phase),
            };
            lines.push((at + 0.3 * (n % 7) as f64, line));
        }
    }
    lines.sort_by(|a, b| a.0.total_cmp(&b.0));
    for (at, line) in lines {
        p.says_at(&line, at);
    }
    p.slot
}

/// A team at work.
pub fn crew(s: &mut Screen, many: usize, view: TeamView) {
    let slot = hired(s, many, |n| COURSES[n % 12]);
    super::crew::stands(s, Some(slot), view);
}

/// The same team in the dashboard, while three of them need the user.
pub fn dashboard(s: &mut Screen, many: usize, stage: Stage) {
    let slot = hired(s, many, |n| COURSES[n % 12]);
    let mut p = Play { s, slot };
    for id in (0..many).filter(|n| n % 12 == 4).map(|n| 10 + n) {
        let ask =
            r#"{"ask":{"id":ID,"step":ID,"tool":"terminal","args":{"command":"ls"},"cwd":"/tmp","reason":"change"}}"#;
        p.says(&ask.replace("ID", &id.to_string()));
    }
    s.studio.page = Some(View::Dashboard);
    s.crew.stage = Some(stage);
    super::crew::stands(s, Some(slot), TeamView::Office);
}

/// The sample of the dashboard, whose workers gave work on.
pub fn dashboard_sample(s: &mut Screen, stage: Stage) {
    new(s);
    s.studio.page = Some(View::Dashboard);
    s.studio.dashboard.preview(s.shell.settings().language);
    s.crew.stage = Some(stage);
    super::crew::stands(s, None, TeamView::Office);
}

/// All are done, and the answer has come.
pub fn crew_over(s: &mut Screen) {
    let slot = hired(s, 8, |n| if n == 4 { COURSES[7] } else { COURSES[1] });
    let mut p = Play { s, slot };
    p.says(
        r#"{"assistant":{"text":"รายงานพร้อมส่งแล้ว เหลือหน้าปกที่ทำไม่ได้ เพราะไม่มีสิทธิ์อ่านโฟลเดอร์ `ยอดขาย`"}}
           {"done":{}}"#,
    );
    super::crew::stands(s, Some(slot), TeamView::Office);
}

/// A chat that was opened again: the team of an earlier turn is folded, and the last one is seen.
pub fn crew_kept(s: &mut Screen) {
    let team = |all: &[(&str, &str, f64, f64)]| {
        let members: Vec<String> = all
            .iter()
            .enumerate()
            .map(|(n, (role, task, began, took))| {
                format!(
                    r#"{{"id":{},"depth":1,"role":"{role}","task":"{task}","state":"ok","output":"ทำเสร็จแล้ว สรุปไว้ในรายงาน","began":{began},"took":{took},"did":[{{"phase":"model","at":0.6}},{{"phase":"tool","tool":"read","at":2.2}},{{"phase":"checking","at":{}}},{{"phase":"verified","at":{}}}]}}"#,
                    n + 2,
                    took - 2.4,
                    took - 0.2
                )
            })
            .collect();
        format!(r#"{{"team":{{"limit":6,"members":[{}]}}}}"#, members.join(","))
    };
    let first = team(&[
        ("นักวิจัย", "หาไฟล์ยอดขายของทุกสาขา", 0., 14.),
        ("นักวิจัย", "หาเป้าของแต่ละสาขา", 0.1, 11.),
        ("นักวิเคราะห์", "รวมยอดรายเดือน", 0.2, 18.),
    ]);
    let last = team(&[
        ("นักพัฒนา", "ทำตารางเทียบกับเป้า", 0., 21.),
        ("นักออกแบบ", "วางหน้ารายงาน", 0.1, 26.),
    ]);
    let mut p = play(s);
    p.pick(
        "c1",
        &format!(
            r#"{{"user":{{"text":"ให้ทีมรวมยอดขายของทุกสาขา"}}}}
            {first}
            {{"assistant":{{"text":"ได้ยอดครบ 12 สาขาแล้ว"}}}}
            {{"user":{{"text":"ให้ทีมทำรายงานต่อเลย"}}}}
            {last}
            {{"assistant":{{"text":"รายงานพร้อมส่งแล้ว มี 3 สาขาที่ต่ำกว่าเป้า"}}}}"#
        ),
    );
    let slot = p.slot;
    super::crew::stands(s, Some(slot), TeamView::Monitor);
}
