//! Every word on a screen.

use waja_protocol::keeper::Ceiling;

pub const TITLE: &str = "Waja";
/// The name of the place where a command stands, for a screen reader.
pub const COMMAND: &str = "คำสั่ง";

// Why something of `waja` did not work, where it does not say so itself.
pub const WAJA_NOT_STARTED: &str = "เปิดโปรแกรม waja ไม่ได้";
pub const WAJA_SAID_NOTHING: &str = "waja จบการทำงานโดยไม่บอกเหตุผล";
pub const WAJA_TOO_SLOW: &str = "waja ไม่ตอบภายในเวลาที่กำหนด";
pub const CANNOT_CONNECT: &str = "เชื่อมแอปจากที่นี่ไม่ได้";
/// The server of an app gave no address of the web to sign in at.
pub const ODD_SIGN_IN: &str = "แอปบอกหน้าสำหรับเข้าสู่ระบบมาไม่ถูกต้อง จึงไม่ได้เปิด";
pub const WAJA_NOT_UNDERSTOOD: &str = "อ่านคำตอบของ waja ไม่ได้";
pub const ONE_LINE: &str = "ข้อความนี้ต้องอยู่ในบรรทัดเดียว";
pub const FOLDER_NOT_THERE: &str = "เปิดโฟลเดอร์ที่จะทำงานไม่ได้";
pub const TITLE_TOO_LONG: &str = "ชื่อแชทยาวได้ไม่เกิน 80 ตัวอักษร";
pub const TITLE_EMPTY: &str = "ชื่อแชทว่างไม่ได้";

// What works, and how long.
pub const STARTS: &str = "กำลังเริ่ม";
pub const THINKS: &str = "รอคำตอบจากโมเดล";
/// In a chat, below what was done: it goes on when the user has said yes, or has answered.
pub const WAITS_APPROVAL: &str = "กำลังรอการอนุมัติ";
pub const WAITS_ANSWER: &str = "กำลังรอคำตอบของคุณ";
/// While the model tells what it thinks, and once it has.
pub const THINKING: &str = "กำลังคิด";
pub const THOUGHT: &str = "ความคิด";
pub const STOPS: &str = "กำลังหยุด";
/// In front of the reason that `waja` gives.
pub const PROVIDER_WAITS: &str = "กำลังลองติดต่อผู้ให้บริการใหม่:";
pub const NEEDS_YOU: &str = "รอคุณตอบ";
pub const HOURS: &str = "ชม.";
pub const MINUTES: &str = "นาที";
pub fn works(count: usize) -> String {
    format!("{count} งาน")
}
/// Which of the requests is shown: the first one.
pub fn one_of(count: usize) -> String {
    format!("1 จาก {count}")
}
pub fn waits(count: usize) -> String {
    format!("{count} รอ")
}

// A question of `waja`.
pub const WHY_CHANGE: &str = "จะเปลี่ยนแปลงอะไรบางอย่าง";
pub const WHY_CRITICAL: &str = "คำสั่งสำคัญ อาจลบข้อมูล เปลี่ยนสิทธิ์ หรือเผยแพร่งาน";
pub const WHY_EXTERNAL: &str = "เข้าถึงนอกโฟลเดอร์งาน";
pub const WHY_SCRIPT: &str = "Python แก้ไขไฟล์ในโปรเจกต์ เลือกอนุญาตจนจบงานนี้เพื่อลดการถามซ้ำ สิทธิ์สิ้นสุดเมื่อจบงานหรือมีคำสั่งใหม่";
pub const WHY_REVIEW: &str = "ต้องตรวจคำสั่งนี้ก่อนอนุญาตเป็นรายครั้ง";
pub const WHY_SECRET: &str = "อาจเผยข้อมูลลับจากไฟล์หรือตัวแปรระบบ";
pub const WHY_INPUT: &str = "พิมพ์เข้าโปรแกรมที่รันอยู่";
pub const WHY_EVERY: &str = "ตั้งไว้ให้ถามทุกคำสั่ง";
pub fn app_asks(app: &str, tool: &str) -> String {
    format!("แอป {app} ขอใช้ {tool}")
}
pub const WHY_APP: &str = "ตั้งไว้ให้ถามก่อนใช้เครื่องมือนี้ของแอป";
pub const WHY_UNKNOWN: &str = "แอพรุ่นนี้ไม่รู้จักเหตุผล";
pub const RUNS: &str = "คำสั่งที่จะรัน";
pub const TYPES: &str = "ข้อความที่จะพิมพ์เข้าโปรแกรม";
pub const NOTE_RESET: &str = "ปิดเทอร์มินัลเดิมกับทุกอย่างที่รันอยู่ในนั้นก่อน";
pub const NOTE_BACKGROUND: &str = "รันต่ออยู่เบื้องหลัง";

pub const MAY_IT_RUN: &str = "ให้รันคำสั่งนี้ไหม";
pub const MAY_IT: &str = "ให้ทำสิ่งนี้ไหม";
pub const FOLDER: &str = "โฟลเดอร์";
pub const FOLDER_UNKNOWN: &str = "ไม่รู้ว่าจะรันในโฟลเดอร์ไหน";
pub const WHY: &str = "เหตุผล";
pub const ALSO: &str = "หมายเหตุ";
pub const CHAT: &str = "แชท";
pub const ALLOW_ONCE: &str = "อนุญาตครั้งเดียว";
pub const ALLOW_TURN: &str = "อนุญาตจนจบงานนี้";
pub const REFUSE: &str = "ปฏิเสธ";
/// The list of the other ways to say yes.
pub const ALLOW_OTHERS: &str = "ตัวเลือกการอนุญาต";
pub const SKIP_QUESTION: &str = "ข้ามคำถาม";
/// The questions of the model in the conversation.
pub const QUESTIONS: &str = "คำถาม";
pub const QUESTION_SKIPPED: &str = "ละทิ้งคำถามแล้ว";
pub const NO_ANSWER: &str = "(ไม่มีคำตอบ)";
/// From one of several questions to the others.
pub const NEXT: &str = "ถัดไป";
pub const QUESTION_BEFORE: &str = "คำถามก่อนหน้า";
pub const QUESTION_AFTER: &str = "คำถามถัดไป";
pub const FOLD_QUESTION: &str = "ย่อคำถาม";
pub const UNFOLD_QUESTION: &str = "คืนค่าคำถาม";
pub const ANSWER_FIRST: &str = "ตอบคำถามนี้ก่อนไปต่อ";
pub const ANSWER_TOO_LONG: &str = "พิมพ์ได้สูงสุด 4,000 ตัวอักษร";
/// How a question is answered with the keyboard, once that is with it.
pub const TAB_CHOOSES: &str = "กด Tab เพื่อเลือกคำตอบ";

/// An answer that was given, by the name of its button, until `waja` has it.
pub fn answered(name: &str) -> String {
    format!("ตอบแล้ว: {name}")
}

// The end of a turn.
pub const DONE: &str = "เสร็จแล้ว";
pub const DONE_WITHOUT_WORDS: &str = "งานจบแล้วโดยไม่มีข้อความตอบ";
pub const FAILED: &str = "ไม่สำเร็จ";
pub const BROKE: &str = "หยุดกลางคัน";
pub const DIED: &str = "Waja หยุดกลางคัน งานที่ทำไปแล้วไม่ถูกย้อน";
pub const INTERRUPTED: &str = "งานถูกหยุดก่อนเสร็จ";
pub const NOT_SENT: &str = "ข้อความยังไม่ถูกส่ง";
pub const OPEN_ELSEWHERE: &str = "แชทนี้เปิดอยู่ในเทอร์มินัล";
pub const GO_ON: &str = "ทำต่อ";
pub const AGAIN: &str = "ลองอีกครั้ง";

// Where a message goes, and why it cannot yet.
/// The name of a chat that has none, and the button that begins one.
pub const NEW_CHAT: &str = "แชทใหม่";
pub const NO_PROVIDER: &str = "ยังไม่ได้เลือกผู้ให้บริการ";
pub const NO_KEY: &str = "ยังไม่ได้ใส่ key ของผู้ให้บริการ";
pub const NO_MODEL: &str = "ยังไม่ได้เลือกโมเดล";
pub const NO_FOLDER: &str = "ยังไม่ได้ยืนยันโฟลเดอร์ทำงาน";
pub const NOT_READY: &str = "ยังตั้งค่าไม่ครบ";

// The island.
pub const WORKS: &str = "กำลังทำงาน";
pub const NOTHING_WORKS: &str = "ว่าง";

/// How many skills an agent was given.
pub fn skills(count: usize) -> String {
    format!("{count} ทักษะ")
}

// The marketplace.
/// How many agents have an app.
pub fn use_it(count: usize) -> String {
    format!("{count} ตัวใช้อยู่")
}
pub fn app_is_connected(name: &str) -> String {
    format!("เชื่อม {name} แล้ว")
}
/// Said over the tools of an app that only read.
pub fn changes_nothing(name: &str) -> String {
    format!("ไม่เปลี่ยนข้อมูลใน {name}")
}
pub fn guide_of(name: &str) -> String {
    format!("คู่มือของ {name}")
}
/// Asks before an app goes, and names the agents that have it.
pub fn disconnects_app(name: &str) -> String {
    format!("เลิกเชื่อม {name} ไหม")
}
pub fn app_is_used_by(names: &str) -> String {
    format!("เอเจนต์ที่ใช้อยู่: {names}")
}
/// That a package was added.
pub fn is_added(name: &str) -> String {
    format!("เพิ่ม {name} แล้ว")
}
/// The source of a package has a newer one.
pub fn has_newer(version: &str) -> String {
    format!("มีรุ่นใหม่ {version}")
}
/// The names in one line, with `last` before the last of them.
pub fn joined(names: &[String], last: &str) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [first @ .., end] => format!("{}{last}{end}", first.join(", ")),
    }
}
/// The apps that an agent needs.
pub fn needs_apps(apps: &[String]) -> String {
    if apps.is_empty() {
        "ไม่ต้องใช้แอป".into()
    } else {
        format!("ต้องใช้ {}", joined(apps, " และ "))
    }
}
pub fn version_of(version: &str) -> String {
    format!("รุ่น {version}")
}
/// How many files of a package can run.
pub fn has_scripts(count: usize) -> String {
    format!("มีสคริปต์ {count} ไฟล์ อ่านก่อนเพิ่ม")
}
pub fn deletes_skill(name: &str) -> String {
    format!("ลบทักษะ {name} ไหม")
}
/// Where what the user had is kept.
pub fn copy_is_at(folder: &str) -> String {
    format!("สำเนาอยู่ที่ {folder}")
}
/// The server of an app did not tell its tools, so those of the last time are shown.
pub fn not_refreshed(why: &str) -> String {
    format!("อ่านเครื่องมือล่าสุดจากแอปไม่ได้: {why}")
}

/// How many questions of the chats of an agent wait for the user.
pub fn needs_approval(count: usize) -> String {
    format!("รอคุณอนุมัติ {count} เรื่อง")
}
/// In a notification: how many questions wait, and how many chats are done.
pub fn wait_for_you(count: u64) -> String {
    format!("{count} เรื่องรอคุณอนุมัติ")
}
pub fn are_done(count: u64) -> String {
    format!("{count} งานเสร็จแล้ว")
}
pub const READY: &str = "พร้อม";
pub const CLICK_TO_TYPE: &str = "คลิกเพื่อพิมพ์";
/// In front of the number of steps.
pub const STEP: &str = "ขั้นที่";
pub const STEP_RUNS: &str = "กำลังทำ";
pub const STEP_WAITS: &str = "รออนุญาต";
/// The head of steps of which none has run.
pub const UPDATES: &str = "การอัปเดต";
pub const STEP_DONE: &str = "เสร็จ";
/// The plan of the model where it has no name, and how far a step of it is.
pub const PLAN: &str = "แผนงาน";
pub const PLAN_PENDING: &str = "รอทำ";
pub const PLAN_CANCELLED: &str = "ไม่ทำแล้ว";
pub const STEP_PARTIAL: &str = "สำเร็จบางส่วน";
pub const STEP_SKIPPED: &str = "ข้าม";
pub const STEP_BLOCKED: &str = "ถูกบล็อก";
pub const STEP_STOPPED: &str = "หยุดแล้ว";
pub const STEP_FAILED: &str = "ล้มเหลว";
pub const STEP_OPEN: &str = "ทำต่ออยู่เบื้องหลัง";
/// What became of a file.
pub const CREATED: &str = "สร้าง";
pub const DELETED: &str = "ลบ";
/// Below a turn that changed files.
pub const CHANGES: &str = "การเปลี่ยนแปลง";
pub const VIEW_CHANGES: &str = "ดูการเปลี่ยนแปลง";
pub const UNDO: &str = "ย้อนกลับ";
pub const REDO: &str = "นำกลับมา";
pub const MORE_CHANGES: &str = "อาจมีการเปลี่ยนแปลงที่ไม่ได้แสดงไว้";
pub const STOP: &str = "หยุด";
pub const TELL_MORE: &str = "บอกเพิ่ม";
pub const TYPE_MORE: &str = "พิมพ์ต่อ";
pub const SEE_CHAT: &str = "ดูในแชท";
pub const TELL: &str = "บอกงาน";
pub const TELL_HINT: &str = "บอกงานที่อยากให้ทำ";
pub const SEND: &str = "ส่ง";
/// In front of the folder of a chat.
pub const IN: &str = "ใน";
pub const THIS_TASK: &str = "งานนี้";
pub const NEW_MESSAGES: &str = "ข้อความใหม่";
pub fn permission_modes(active: &str, future: &str) -> String {
    if active == future {
        format!("งานนี้และข้อความใหม่ใช้ {active}")
    } else {
        format!("งานนี้ใช้ {active} · ข้อความใหม่ใช้ {future}")
    }
}
pub const QUEUES: &str = "แชทนี้กำลังทำงาน ข้อความจะเข้าคิว";
pub const SET_UP: &str = "ตั้งค่า";
pub const QUICK_PANEL: &str = "แผงด่วน";
pub const OPEN_APP: &str = "เปิดแอพใหญ่";
pub fn more(count: usize) -> String {
    format!("และอีก {count} เรื่อง")
}

// The window: its menu and the list of chats.
pub const MENU: &str = "เมนู";
pub const CHATS: &str = "แชทล่าสุด";
pub const ALL_CHATS: &str = "แชททั้งหมด";
pub const BACK: &str = "กลับไปที่แชท";
pub const IN_TERMINAL: &str = "เปิดอยู่ในเทอร์มินัล";
pub fn needs(count: usize) -> String {
    format!("{NEEDS_YOU} {count} เรื่อง")
}

// The page of everything that waits for an answer.
pub const NOTHING_WAITS: &str = "ไม่มีเรื่องค้าง";
pub const NOTHING_WAITS_MEANS: &str = "เมื่อ Waja ต้องขออนุญาต เรื่องจะขึ้นที่นี่และบนเกาะ";
pub fn waits_means(count: usize) -> String {
    format!("{count} เรื่อง ที่รอนานที่สุดอยู่บนสุด ตอบที่นี่หรือในแชทก็ได้")
}
/// What a screen reader says of the name of a chat that leads there.
pub const OPENS_CHAT: &str = "เปิดแชทนี้";

// The first use and the settings. Nobody has to know a terminal to understand them.
pub const FIRST_USE: &str = "เริ่มใช้ Waja";
pub const FIRST_USE_MEANS: &str = "ตั้งค่าครั้งแรกทีละขั้น ครบแล้วเริ่มสั่งงานได้";
pub const SETUP_IS_READ: &str = "กำลังอ่านการตั้งค่า";
pub const SAVES: &str = "กำลังบันทึก";

pub const PROVIDER: &str = "ผู้ให้บริการ";
pub const PROVIDER_MEANS: &str = "ผู้ให้บริการคือที่ที่ AI ทำงานอยู่ อาจเป็นบริษัทหรือเครื่องของคุณเอง Waja จะส่งข้อความของคุณไปที่นั่น";
pub const PROVIDER_HELP: &str = "ไม่แน่ใจให้เลือก LiteLLM ถ้าบริษัทมีให้ใช้ หรือ Ollama ถ้าใช้โมเดลในเครื่องตัวเอง นอกนั้นเลือกเจ้าที่คุณมีบัญชี";
pub const PROVIDER_KEY: &str = "key ขอได้จากหน้าเว็บของผู้ให้บริการเจ้านั้น";
pub const CHANGE_PROVIDER: &str = "เปลี่ยนผู้ให้บริการ";
pub const SEARCH_PROVIDER: &str = "ค้นหาผู้ให้บริการ";
/// For a provider that the user signs in to: in place of what is said of a key.
pub const SIGNED_IN: &str = "ล็อกอินแล้ว";
pub const ACCOUNT: &str = "บัญชี";
pub const CHANGE_ACCOUNT: &str = "จัดการบัญชี";
pub const NO_ACCOUNT: &str = "ยังไม่ได้ล็อกอิน";
pub const SIGN_IN_REFUSED: &str = "ล็อกอินนี้ใช้ไม่ได้แล้ว ล็อกอินใหม่";
pub const SIGN_OUT: &str = "ออกจากระบบ";
pub const HAS_KEY: &str = "มี key แล้ว";
pub const NEEDS_NO_KEY: &str = "ไม่ต้องใช้ key";
/// What tells a provider from the others. One that is not among them is told in the words of `waja`.
pub fn about_provider(name: &str) -> Option<&'static str> {
    Some(match name {
        "litellm" => "พร็อกซี LiteLLM ของคุณเอง ใช้ได้ทุกโมเดลที่ตั้งไว้ในนั้น",
        "alibaba" => "โมเดล Qwen จ่ายตามที่ใช้",
        "anthropic" => "โมเดล Claude จ่ายตามที่ใช้",
        "chatgpt" => "โมเดลในแผน ChatGPT ของคุณ ล็อกอินแทนการใช้ key",
        "cerebras" => "โมเดลเปิด ตอบเร็วมาก",
        "deepinfra" => "โมเดลเปิด ราคาถูก",
        "deepseek" => "โมเดล DeepSeek จ่ายตามที่ใช้",
        "fireworks" | "together" => "โมเดลเปิดบนคลาวด์",
        "gemini" => "โมเดล Gemini ผ่าน Google AI Studio",
        "groq" | "sambanova" => "โมเดลเปิด ตอบเร็ว",
        "huggingface" => "โมเดลเปิดผ่าน Hugging Face",
        "llamacpp" => "โมเดลในเครื่องของคุณ รันด้วย llama.cpp",
        "lmstudio" => "โมเดลในเครื่องของคุณ รันด้วย LM Studio",
        "ollama" => "โมเดลในเครื่องของคุณ รันด้วย Ollama",
        "vllm" => "โมเดลที่คุณรันเองด้วย vLLM",
        "minimax" => "โมเดล MiniMax จ่ายตามที่ใช้",
        "mistral" => "โมเดล Mistral จ่ายตามที่ใช้",
        "moonshot" => "โมเดล Kimi จ่ายตามที่ใช้",
        "nvidia" => "โมเดลเปิดของ NVIDIA",
        "openai" => "โมเดลของ OpenAI จ่ายตามที่ใช้",
        "waja-zen" => "เชื่อม Waja กับบริการโมเดล Zen ภายนอก",
        "waja-go" => "โมเดลเปิดสำหรับเขียนโค้ด แบบสมัครสมาชิก",
        "openrouter" => "ที่เดียวใช้ได้หลายร้อยโมเดลจากหลายเจ้า",
        "vercel" => "ที่เดียวใช้ได้โมเดลจากหลายเจ้า",
        "venice" => "โมเดลที่เน้นความเป็นส่วนตัว ไม่กรองเนื้อหา",
        "xai" => "โมเดล Grok จ่ายตามที่ใช้",
        "zai" => "โมเดล GLM จ่ายตามที่ใช้",
        "custom" => "ที่อยู่อื่นที่ใช้รูปแบบเดียวกับ OpenAI",
        _ => return None,
    })
}
pub fn use_provider(title: &str) -> String {
    format!("ใช้ {title}")
}

pub fn address_of(title: &str) -> String {
    format!("ที่อยู่ของ {title}")
}
pub const ADDRESS_HINT: &str = "http://localhost:4000";
pub const ADDRESS_EMPTY: &str = "ใส่ที่อยู่ก่อน";
pub const ADDRESS_SCHEME: &str = "ที่อยู่ต้องขึ้นต้นด้วย http:// หรือ https:// แล้วตามด้วยชื่อเครื่อง";
pub const ADDRESS_USER: &str = "ที่อยู่ต้องไม่มีชื่อผู้ใช้หรือรหัสผ่าน ส่วน key ใส่ได้ในขั้นถัดไป";
pub const ADDRESS_ODD: &str = "ที่อยู่ต้องไม่มีช่องว่าง เครื่องหมาย ? # หรือ \\";
pub const ADDRESS_HIDDEN: &str = "[hidden] คือส่วนที่ Waja ซ่อนไว้ ถ้าจะเปลี่ยน ให้ใส่ที่อยู่ใหม่ทั้งหมด";
pub const ADDRESS_OPEN: &str =
    "ที่อยู่นี้เป็น http:// และอยู่นอกเครือข่ายของคุณ key กับข้อความจะถูกส่งโดยไม่เข้ารหัส คนระหว่างทางอ่านได้ ถ้ามี https:// ให้ใช้แทน";

pub const KEY: &str = "key";
pub const KEY_MEANS: &str = "key คือรหัสลับที่ผู้ให้บริการออกให้คุณ เพื่อให้รู้ว่าใครเป็นคนใช้";
pub const KEY_SEEN: &str = "คำสั่งที่ Waja รันมองเห็น key นี้ได้";
/// For who has a server of their own.
pub const KEY_ANY: &str = "ถ้าเซิร์ฟเวอร์ของคุณไม่ได้ตั้ง key ไว้ ใส่คำอะไรก็ได้";
pub const KEY_HINT: &str = "วาง key ที่นี่";
pub const KEY_ODD: &str = "key ต้องเป็นบรรทัดเดียวและไม่มีช่องว่าง คัดลอกใหม่แล้ววางอีกครั้ง";
pub const KEY_LETTERS: &str = "key มีตัวอักษรที่ไม่ใช่ภาษาอังกฤษ ลองดูแป้นพิมพ์";
pub const KEY_REFUSED: &str = "ผู้ให้บริการไม่รับ key นี้";
pub const KEY_IS_SET: &str = "ตั้งไว้แล้ว";
pub const SAVE_KEY: &str = "บันทึก key";
pub const CHANGE_KEY: &str = "เปลี่ยน key";
pub fn key_of(title: &str) -> String {
    format!("key ของ {title}")
}

/// A key that is set would go to another place. Both are named, and it is the user who decides.
pub fn key_moves(title: &str, from: &str, to: &str) -> String {
    if from.is_empty() {
        format!("{title} มี key อยู่แล้ว\nที่อยู่ใหม่คือ {to}\nจะส่ง key ไหนไปที่นั่น")
    } else {
        format!("key ของ {title} ใส่ไว้สำหรับ {from}\nที่อยู่ใหม่คือ {to}\nจะส่ง key ไหนไปที่นั่น")
    }
}
pub const OLD_KEY: &str = "ใช้ key เดิมกับที่อยู่ใหม่";
pub const NEW_KEY: &str = "ใส่ key ใหม่";

pub const MODEL: &str = "โมเดล";
pub const MODEL_MEANS: &str = "โมเดลคือตัว AI ที่อ่านข้อความแล้วตอบ แต่ละตัวเก่งและคิดราคาไม่เท่ากัน";
pub const CHANGE_MODEL: &str = "เปลี่ยนโมเดล";
pub const SEARCH_MODEL: &str = "ค้นหาโมเดล";
pub const NO_MATCH: &str = "ไม่มีชื่อที่ตรงกัน";
pub const MODELS_NONE: &str = "ผู้ให้บริการไม่ได้บอกว่ามีโมเดลอะไร พิมพ์ชื่อโมเดลเองได้";
pub const MODELS_FAILED: &str = "ขอรายชื่อโมเดลไม่ได้ ที่อยู่หรือ key อาจไม่ถูกต้อง แก้ได้ที่ขั้นด้านบน";
pub const NOT_REACHED: &str = "โปรแกรมที่ที่อยู่นี้อาจยังไม่ได้เปิด";
pub const TYPE_MODEL: &str = "ถ้ารู้ชื่อโมเดลอยู่แล้ว พิมพ์เองที่นี่ได้";
pub fn asks_models(title: &str) -> String {
    format!("กำลังขอรายชื่อโมเดลจาก {title}")
}
pub fn models_told(count: usize) -> String {
    format!("ติดต่อได้ มี {count} โมเดลให้เลือก")
}
pub fn use_model(id: &str) -> String {
    format!("ใช้ {id}")
}

pub const WORK_FOLDER: &str = "โฟลเดอร์ทำงาน";
pub const FOLDER_MEANS: &str = "Waja ทำงานและเก็บไฟล์ไว้ในโฟลเดอร์นี้ ถ้ายังไม่มี จะสร้างให้เมื่อคุณกดยืนยัน";
pub const CHANGE_FOLDER: &str = "เปลี่ยนโฟลเดอร์";
pub const USE_FOLDER: &str = "ใช้โฟลเดอร์นี้";
pub const OTHER_FOLDER: &str = "เลือกโฟลเดอร์อื่น";
pub const FOLDER_NOT_MADE: &str = "สร้างโฟลเดอร์ไม่ได้";
pub const FOLDER_NOT_WRITTEN: &str = "สร้างไฟล์ในโฟลเดอร์นี้ไม่ได้";

pub const ASKS: &str = "การขออนุญาต";
pub const ASKS_EVERY: &str = "ถามทุกคำสั่ง";
pub const ASKS_QUIET_REQUIRED: &str = "การตั้งค่า permissions.denyInsteadOfPrompting กำหนดให้ปฏิเสธขั้นตอนที่ต้องขออนุญาต";
pub const ASKS_REQUIRED: &str = "การตั้งค่า permissions.alwaysAsk กำหนดให้ถามก่อนรันคำสั่ง แม้เลือก Auto";
pub const ASKS_LIVE: &str = "Full access จะใช้กับงานนี้และข้อความใหม่ในทุกแชท งานอื่นที่กำลังทำอยู่จะใช้สิทธิ์เดิม";
pub const ASKS_REVOKE: &str = "งานนี้ใช้ Full access หากเลือกโหมดอื่น งานนี้จะกลับไปใช้ Auto และข้อความใหม่จะใช้โหมดที่เลือก";
pub const ASKS_UPDATING: &str = "กำลังเปลี่ยนสิทธิ์ของงานนี้…";
pub const ASKS_FROM_NOW: &str = "ใช้กับข้อความใหม่ในทุกแชท งานที่กำลังทำอยู่จะใช้สิทธิ์เดิมจนจบ";

// The app itself: whether it can be used, and its end.
pub const WAJA_BROKEN: &str = "ไฟล์ของแอพไม่ครบหรือคนละรุ่น ติดตั้ง Waja ใหม่";
pub const WAJA_DOES_NOT_START: &str = "ยังเริ่ม Waja ไม่ได้";
pub const QUIT: &str = "ออกจาก Waja";
pub const QUIT_NOW: &str = "ปิด";
pub const QUIT_NOT: &str = "กลับไป";
pub fn at_work(working: usize) -> String {
    format!("มี {working} งานกำลังทำ")
}

// What goes on when the app is gone.
pub const APP_GONE_STOPS: &str = "ปิดแอพแล้วงานจะหยุด";
pub const GO_ON_BEHIND: &str = "ทำต่อเบื้องหลัง";
pub const STOP_ALL: &str = "หยุดทั้งหมด";
pub const STOP_ALL_CLOSES: &str = "มีโปรแกรมที่เปิดไว้ หยุดทั้งหมดจะปิดโปรแกรมนั้นด้วย";
pub const STOP_ALL_SCHEDULES: &str = "หยุดทั้งหมดจะหยุดงานตามเวลาด้วย จนกว่าจะเปิด Waja อีกครั้ง";
pub const STILL_OPEN: &str = "มีโปรแกรมที่เปิดไว้ยังทำงานอยู่";
pub const KEEP_ANSWER: &str = "จำคำตอบนี้";
pub const SYSTEM_ASKS_TITLE: &str = "ให้ Waja แจ้งเตือนไหม";
pub const SYSTEM_ASKS: &str = "ตอบคำถามของ macOS ก่อน แล้ว Waja จะปิดเอง งานทำต่อเบื้องหลัง";
pub const SCHEDULES_GO_ON: &str = "งานตามเวลายังทำต่อหลังปิด Waja";
pub const CLOSE_WAJA: &str = "ปิด Waja";
pub fn lost(working: u64) -> String {
    format!("มี {working} งานเดินอยู่ แต่ Waja ยืนยันตัวกับงานเหล่านั้นไม่ได้")
}
pub const LOST_GOES_ON: &str = "Waja ดูหรือตอบงานเหล่านี้ไม่ได้ จนกว่างานจะจบหรือถูกหยุด";
pub const LOST_WAITS: &str = "Waja ยืนยันตัวกับตัวดูแลงานไม่ได้";
pub const WAIT_FOR_END: &str = "รอจนจบ";
pub const STOP_ALL_ASKS: &str = "หยุดงานทั้งหมดไหม";
pub const STOPS_LOST: &str = "งานที่เดินอยู่จะหยุดกลางทาง โปรแกรมที่งานเปิดไว้จะปิดด้วย";
pub const STOP_ALL_NOW: &str = "หยุดเลย";
pub const WHEN_QUITTING: &str = "เมื่อออกจาก Waja";
pub const WHEN_QUITTING_MEANS: &str = "ใช้เมื่อมีงานกำลังทำ";
pub const ASK_EACH_TIME: &str = "ถามทุกครั้ง";
pub const BEGIN_WITH_COMPUTER: &str = "เริ่มพร้อมเครื่อง";
pub const BEGIN_WITH_COMPUTER_MEANS: &str = "งานตามเวลาทำต่อหลังเปิดเครื่องใหม่ โดยไม่ต้องเปิดแอพ";
pub const ALLOW_IN_SYSTEM: &str = "macOS ยังไม่อนุญาต เปิดสิทธิ์ให้ Waja ที่ System Settings › General › Login Items";
pub const LOGIN_NOT_KNOWN: &str = "ถาม macOS เรื่องนี้ไม่ได้ เปิดหน้านี้ใหม่เพื่อลองอีกครั้ง";
pub const STAY_AWAKE: &str = "กันเครื่องหลับเมื่อเสียบปลั๊ก";
pub const STAY_AWAKE_MEANS: &str = "เฉพาะตอนมีงานเบื้องหลัง ถ้าใช้แบตเตอรี่ เครื่องหลับตามปกติ";
pub const CEILINGS: &str = "เพดานต่อหนึ่งคำขอ ใช้เฉพาะตอนปิดแอพ";
pub const TIME_CEILING: &str = "เพดานเวลา";
pub const TIME_CEILING_MEANS: &str = "หยุดงานเมื่อทำนานถึงเพดาน ไม่นับเวลาที่รอคำตอบ";
pub const TOKEN_CEILING: &str = "เพดานโทเคน";
pub const TOKEN_CEILING_MEANS: &str = "หยุดงานเมื่อใช้โทเคนถึงเพดาน รวมของผู้ช่วยทุกตัว";
pub const TOKENS: &str = "โทเคน";
pub const WRONG_CEILING: &str = "ใส่จำนวนเต็มตั้งแต่ 1 ขึ้นไป";
pub const ONLY_SIGNED: &str = "Waja ชุดนี้ทำงานต่อหลังปิดแอพไม่ได้ เพราะไม่ได้เซ็นด้วยใบรับรอง งานจะหยุดเมื่อปิดแอพ";
pub const NO_ROOMS: &str = "Waja ชุดนี้ใช้ห้องไม่ได้";
pub const ROOMS_AFTER_OLDER: &str = "ห้องใช้ได้เมื่องานที่ค้างจากรุ่นก่อนเสร็จ";
pub const ROOMS_BEGIN: &str = "ตัวดูแลงานกำลังเริ่ม ลองอีกครั้งในอีกสักครู่";
pub const THREAD_UNSURE: &str = "ไม่รู้ว่าเธรดเริ่มแล้วหรือยัง ดูการ์ดของเธรดก่อนเริ่มใหม่";
pub const THREAD_NEEDS_SETUP: &str = "ตั้งค่า Waja ให้พร้อมก่อน แล้วเริ่มเธรดอีกครั้ง";
pub const NO_KEEPER: &str = "เริ่มตัวดูแลงานไม่ได้ งานจะหยุดเมื่อปิดแอพ เปิด Waja ใหม่เพื่อลองอีกครั้ง";
/// Why a turn ended while no app was there. The number is missing when the user has taken the ceiling away
/// since.
pub fn ceiling(why: Ceiling, most: Option<u64>) -> String {
    match (why, most.map(whole)) {
        (Ceiling::Time, Some(most)) => format!("หยุดเพราะถึงเพดาน {most} นาที"),
        (Ceiling::Tokens, Some(most)) => format!("หยุดเพราะถึงเพดาน {most} โทเคน"),
        (Ceiling::Time, None) => "หยุดเพราะถึงเพดานเวลา".into(),
        (Ceiling::Tokens, None) => "หยุดเพราะถึงเพดานโทเคน".into(),
    }
}

// ---- work at a set time ----

pub const SCHEDULED_WORK: &str = "งานตามเวลา";
pub const SCHEDULE_WORK: &str = "ตั้งงานตามเวลา";
pub const SCHEDULE_IT: &str = "ตั้งเวลา";
pub const NOTHING_SCHEDULED: &str = "ยังไม่มีงานตามเวลา";
pub const SCHEDULED_ALREADY: &str = "งานที่ตั้งไว้";
pub const SCHEDULED: &str = "ตั้งเวลาแล้ว";
pub const UNSCHEDULED: &str = "เอางานตามเวลาออกแล้ว";
pub const SCHEDULE_TEXT: &str = "ข้อความที่จะส่ง";
pub const SCHEDULE_KIND: &str = "ส่งเมื่อไร";
pub const SCHEDULE_UNIT: &str = "หน่วยเวลา";
pub const TIME: &str = "เวลา";
pub const EVERY: &str = "ทุก";
pub const NEXT_ROUND: &str = "รอบถัดไป";
/// On a message that nobody has typed when it was sent.
pub const BY_TIME: &str = "ตามเวลา";
pub const SCHEDULE_MODE: &str = "ใช้โหมดล่าสุดของแชทนี้:";
pub const SCHEDULE_NEW_MODE: &str = "ใช้โหมดของแชทใหม่:";
/// Without a keeper nobody keeps the mode of a chat.
pub const SCHEDULE_NOW_MODE: &str = "ใช้โหมดของ Waja ตอนถึงรอบ ตอนนี้:";
pub const SCHEDULE_ASKS: &str = "ถามก่อนแก้ จนกว่าคุณส่งข้อความในแชทนั้นด้วยโหมดอื่น";
pub const SCHEDULE_ROOM_MODE: &str = "ใช้สิทธิ์ของข้อความล่าสุดที่คุณส่งในห้องนี้ และไม่เกินที่คุณอนุญาตตอนนี้";
pub const ONLY_WHILE_OPEN: &str = "ทำเฉพาะตอนเปิด Waja";
pub const MISSED_TERMINAL: &str = "แชทเปิดอยู่ในเทอร์มินัล";
pub const MISSED_LATE: &str = "เลยเวลาเกิน 12 ชั่วโมง";
pub const SCHEDULE_NO_TEXT: &str = "พิมพ์ข้อความก่อน";
pub const SCHEDULE_COMMAND: &str = "ข้อความขึ้นต้นด้วย / ไม่ได้";
pub const SCHEDULE_TOO_LONG: &str = "ข้อความยาวเกินไป";
pub const SCHEDULE_CLOCK: &str = "ใส่เวลา 00:00 ถึง 23:59";
pub const SCHEDULE_COUNT: &str = "ใส่ได้ตั้งแต่ 1 นาที ถึง 30 วัน";
pub const SCHEDULE_ENDED: &str = "โปรแกรมของแชทนี้ปิดไปก่อน ลองอีกครั้ง";

/// A number with a comma after each thousand.
pub(crate) fn whole(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (at, digit) in digits.chars().enumerate() {
        if at > 0 && (digits.len() - at).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

pub const SHORTCUT: &str = "ปุ่มลัด";
pub const SHORTCUT_WORKS: &str = "กด Option+Space เพื่อเปิดเกาะจากโปรแกรมไหนก็ได้";
pub const SHORTCUT_FAILED: &str = "ใช้ Option+Space ไม่ได้ โปรแกรมอื่นอาจใช้อยู่ คลิกที่เกาะแทนได้";

// What can be done with a chat.
pub const CHAT_MENU: &str = "เมนูของแชท";
pub const RENAME: &str = "เปลี่ยนชื่อ";
pub const NAME: &str = "ชื่อแชท";
pub const SAVE: &str = "บันทึก";
pub const CANCEL: &str = "ยกเลิก";
pub const DELETE: &str = "ลบแชท";
pub const DELETE_ASKS: &str = "ลบแชทนี้ไหม";
pub const DELETE_MEANS: &str = "ข้อความทั้งหมดในแชทนี้จะหายไป และกู้คืนไม่ได้";
/// What the user is told before a program of `waja` ends with what it has left running.
pub const OPEN_STOPS: &str = "มีโปรแกรมที่เปิดไว้ ปิดแล้วจะหยุด";
pub const THREADS_WORK: &str = "หยุดงานในเธรดของแชทนี้ก่อนลบ";
pub const DELETE_STOPS: &str = "งานที่กำลังทำอยู่จะหยุดด้วย";
pub const IS_DELETED: &str = "กำลังลบแชทนี้";
pub const TO_TERMINAL: &str = "เปิดในเทอร์มินัล";
pub const TERMINAL_ASKS: &str = "ไปต่อในเทอร์มินัลไหม";
pub const TERMINAL_MEANS: &str = "ในเทอร์มินัล Waja รันคำสั่งโดยไม่ถาม";
pub const TERMINAL_COPIES: &str = "แอพจะคัดลอกคำสั่งที่เปิดแชทนี้ ให้คุณวางในเทอร์มินัล";
pub const TERMINAL_STOPS: &str = "แชทนี้กำลังทำงาน งานจะหยุดก่อน";
pub const COPY_COMMAND: &str = "คัดลอกคำสั่ง";
pub const STOP_AND_COPY: &str = "หยุดงานแล้วคัดลอก";
pub const CLOSES_FOR_TERMINAL: &str = "กำลังปิดแชทนี้เพื่อไปต่อในเทอร์มินัล";
pub const COPIED: &str = "คัดลอกคำสั่งแล้ว วางในเทอร์มินัลเพื่อคุยต่อที่นั่น";

// The conversation.
pub const TALK: &str = "บทสนทนา";
pub const EMPTY_ASKS: &str = "วันนี้ให้ช่วยอะไรดี";
pub const IS_READ: &str = "กำลังอ่านแชท";
pub const QUEUED: &str = "รอดำเนินการ";
pub const LOST: &str = "ไม่ได้ส่ง";
pub const SEND_AGAIN: &str = "ส่งอีกครั้ง";
pub const TO_END: &str = "ไปที่ล่าสุด";
pub const READ_MORE: &str = "อ่านเพิ่มเติม";
pub const SHOW_LESS: &str = "แสดงน้อยลง";
pub const COPY: &str = "คัดลอก";
pub const COPY_SAID: &str = "คัดลอกข้อความ";
pub const COPY_ANSWER: &str = "คัดลอกคำตอบ";
pub const COPY_OUTPUT: &str = "คัดลอกเอาต์พุต";
pub const WAS_COPIED: &str = "คัดลอกแล้ว!";
/// How a step ended that nobody kept.
pub const STEP_UNKNOWN: &str = "ไม่มีบันทึกว่าจบอย่างไร";
pub const ONLY_THE_BEGINNING: &str = "แสดงแค่ส่วนต้น เพราะยาวเกินไป";
pub fn commands(count: usize) -> String {
    format!("{count} คำสั่ง")
}
/// How many questions were answered.
pub fn answered_questions(count: usize) -> String {
    format!("ตอบแล้ว {count} ข้อ")
}
/// One of several questions, by its number.
pub fn question_number(n: usize) -> String {
    format!("คำถาม {n}")
}
pub fn question_of(n: usize, all: usize) -> String {
    format!("{n} จาก {all} คำถาม")
}
pub fn first_lines(shown: usize, all: usize) -> String {
    format!("แสดง {shown} บรรทัดแรก จาก {all} บรรทัด")
}
/// How a command ended that failed.
pub fn exited(code: u32) -> String {
    format!("ออกด้วยรหัส {code}")
}
/// How long a step took.
pub fn took(seconds: f64) -> String {
    match seconds.clamp(0.0, 1e9) as u64 {
        0..10 => format!("{:.1} วินาที", seconds.max(0.0)),
        whole => lasted(whole),
    }
}
/// How long the model thought.
pub fn lasted(seconds: u64) -> String {
    match (seconds / 3600, seconds / 60 % 60, seconds % 60) {
        (0, 0, seconds) => format!("{seconds} วินาที"),
        (0, minutes, seconds) => format!("{minutes} {MINUTES} {seconds} วินาที"),
        (hours, minutes, _) => format!("{hours} {HOURS} {minutes} {MINUTES}"),
    }
}
/// What a screen reader is told at the first press of a link.
pub fn link_goes(address: &str) -> String {
    format!("ลิงก์นี้ไปที่ {address} กดอีกครั้งเพื่อเปิด")
}

pub const LINK_NOT_OPENED: &str = "เปิดลิงก์นี้ไม่ได้";

// The field, and what stands around it.
pub const MESSAGE: &str = "ข้อความ";
pub const MESSAGE_HINT: &str = "ถามอะไรก็ได้…";
pub const MESSAGE_HINT_BUSY: &str = "เพิ่มข้อความติดตาม…";
pub const LOOK_AGAIN: &str = "ดูอีกครั้ง";
pub const OLD_SETTINGS: &str = "แชทนี้ยังใช้การตั้งค่าเดิม เพราะมีโปรแกรมที่เปิดไว้รันอยู่";
pub const RENEW: &str = "ใช้ค่าใหม่";
pub const RENEW_ENDS: &str = "กดแล้วโปรแกรมนั้นจะหยุด";

// The folder of a chat.
pub const CHOOSE_FOLDER: &str = "เลือกโฟลเดอร์";
pub const FOLDER_TOO_LATE: &str = "แชทนี้เริ่มไปแล้ว จึงยังทำงานในโฟลเดอร์เดิม";
pub const TRUST_ASKS: &str = "จะใช้ไฟล์ของโปรเจกต์นี้ไหม";
pub const TRUST_MEANS: &str =
    "ถ้าเชื่อ Waja จะทำตาม AGENTS.md และ .waja ในโฟลเดอร์นั้น ซึ่งรันโปรแกรมและเปลี่ยนการตั้งค่าได้ รวมถึงที่อยู่ที่ key ของคุณถูกส่งไป";
pub const TRUST: &str = "เชื่อ";
pub const DISTRUST: &str = "ไม่ใช้";
pub fn trust(folder: &str) -> String {
    format!("{TRUST} {folder}")
}
pub fn distrust(folder: &str) -> String {
    format!("{DISTRUST} {folder}")
}

/// What Rune itself writes into the menus of texts and fields.
pub fn of_rune(label: rune::Label<'_>) -> Option<String> {
    let word = match label {
        rune::Label::Cut => "ตัด",
        rune::Label::Copy => "คัดลอก",
        rune::Label::Paste => "วาง",
        rune::Label::SelectAll => "เลือกทั้งหมด",
        rune::Label::Undo => "เลิกทำ",
        rune::Label::Redo => "ทำอีกครั้ง",
        // the menu bar, while the window is open
        rune::Label::About(app) => return Some(format!("เกี่ยวกับ {app}")),
        rune::Label::Services => "บริการ",
        rune::Label::Hide(app) => return Some(format!("ซ่อน {app}")),
        rune::Label::HideOthers => "ซ่อนแอพอื่น",
        rune::Label::ShowAll => "แสดงทั้งหมด",
        rune::Label::Quit(_) => QUIT,
        rune::Label::Menu("Edit") => "แก้ไข",
        rune::Label::Menu("Window") => "หน้าต่าง",
        rune::Label::Minimize => "ย่อลง Dock",
        rune::Label::Zoom => "ขยาย",
        rune::Label::Close => "ปิดหน้าต่าง",
        rune::Label::BringAllToFront => "นำทั้งหมดมาไว้ด้านหน้า",
        _ => return None,
    };
    Some(word.into())
}

/// The sheet with every part. Only its pictures are looked at, by the people who make the app.
pub mod sheet {
    pub const TYPE: &str = "ตัวอักษร";
    /// Every way a vowel and a tone mark stand above and below a letter.
    pub const THAI: &str = "ปั้น น้ำ ผู้ใหญ่ ที่นี่ กตัญญู ฏิ";
    pub const WINDOW: &str = "หน้าต่าง";
    pub const PANEL: &str = "เมนูและการ์ด";
    pub const ASKING: &str = "กล่องพิมพ์";
    pub const ISLAND: &str = "เกาะ";
    pub const REST: &str = "ปกติ";
    pub const OVER: &str = "ชี้อยู่";
    pub const PRESSED: &str = "กดอยู่";
    pub const FOCUS: &str = "มีคีย์บอร์ด";
    pub const OFF: &str = "กดไม่ได้";
    pub const OTHERS: &str = "ปุ่มเล็ก ปุ่มกลม ไอคอน ตรา";
    pub const LONG: &str = "คำสั่งยาว เลื่อนได้";
    pub const WAITS: &str = "1 รอ";
    pub const DONE: &str = "เสร็จแล้ว";
    pub const FAILED: &str = "ไม่สำเร็จ";
    pub const NEW: &str = "แชทใหม่";
    pub const AGAIN: &str = "ลองอีกครั้ง";
    pub const MORE: &str = "เมนูของแชท";
    pub const CLOSE: &str = "ปิด";
    pub const FIRST: &str = "ส่ง";
    pub const ANSWER: &str = "อนุญาต";
    pub const PLAIN: &str = "หยุด";
    pub const DANGER: &str = "ลบแชท";
    pub const WHY: &str = "จะเปลี่ยนแปลงอะไรบางอย่าง ในโฟลเดอร์ ~/Waja";
    pub const ALLOW: &str = "อนุญาตครั้งเดียว";
    pub const REFUSE: &str = "ปฏิเสธ";
    pub const HINT: &str = "http://127.0.0.1:11434";
    pub const FIELD: &str = "ที่อยู่";
    pub const TYPED: &str = "ข้อความ";
    pub const CARD: &str = "ที่อยู่ของผู้ให้บริการ";
    pub const EXPLAINED: &str = "ขึ้นต้นด้วย http:// หรือ https://";
    pub const MESSAGE: &str = "อ่าน **14 ฉบับ** แล้ว เหลือ [ใบเสนอราคา](https://example.com) ที่ต้องตอบก่อน `17:00`\n\n- นัดตรวจงานของสาขาลาดพร้าว\n- คำถามของผู้ใหญ่เรื่องน้ำรั่ว";
}
