//! Every word on a screen.

pub const TITLE: &str = "Waja";
/// The name of the place where a command stands, for a screen reader.
pub const COMMAND: &str = "คำสั่ง";

// Why something of `waja` did not work, where it does not say so itself.
pub const WAJA_NOT_STARTED: &str = "เปิดโปรแกรม waja ไม่ได้";
pub const WAJA_SAID_NOTHING: &str = "waja จบการทำงานโดยไม่บอกเหตุผล";
pub const WAJA_TOO_SLOW: &str = "waja ไม่ตอบภายในเวลาที่กำหนด";
pub const WAJA_OTHER_VERSION: &str = "waja ที่มากับแอพเป็นคนละรุ่น";
pub const WAJA_NOT_UNDERSTOOD: &str = "อ่านคำตอบของ waja ไม่ได้";
pub const ONE_LINE: &str = "ข้อความนี้ต้องอยู่ในบรรทัดเดียว";
pub const FOLDER_NOT_THERE: &str = "เปิดโฟลเดอร์ที่จะทำงานไม่ได้";
pub const TITLE_TOO_LONG: &str = "ชื่อแชทยาวได้ไม่เกิน 80 ตัวอักษร";
pub const TITLE_EMPTY: &str = "ชื่อแชทว่างไม่ได้";

// What works, and how long.
pub const STARTS: &str = "กำลังเริ่ม";
pub const THINKS: &str = "รอคำตอบจากโมเดล";
pub const STOPS: &str = "กำลังหยุด";
/// In front of the reason that `waja` gives.
pub const PROVIDER_WAITS: &str = "กำลังลองติดต่อผู้ให้บริการใหม่:";
pub const NEEDS_YOU: &str = "รอคุณตอบ";
pub const HOURS: &str = "ชม.";
pub const MINUTES: &str = "น.";
pub fn works(count: usize) -> String {
    format!("{count} งาน")
}
pub fn waits(count: usize) -> String {
    format!("{count} รอ")
}

// A question of `waja`.
pub const WHY_CHANGE: &str = "จะเปลี่ยนแปลงอะไรบางอย่าง";
pub const WHY_SECRET: &str = "แตะไฟล์ความลับ";
pub const WHY_INPUT: &str = "พิมพ์เข้าโปรแกรมที่รันอยู่";
pub const WHY_EVERY: &str = "ตั้งไว้ให้ถามทุกคำสั่ง";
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
pub const ALLOW_ONCE: &str = "อนุญาตครั้งนี้";
pub const ALLOW_TURN: &str = "อนุญาตจนจบงานนี้";
pub const REFUSE: &str = "ไม่อนุญาต";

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
pub const NOT_READY: &str = "ยังตั้งค่าไม่ครบ";

// The island.
pub const WORKS: &str = "กำลังทำงาน";
pub const NOTHING_WORKS: &str = "ว่าง";
pub const READY: &str = "พร้อม";
pub const CLICK_TO_TYPE: &str = "คลิกเพื่อพิมพ์";
/// In front of the number of steps.
pub const STEP: &str = "ขั้นที่";
pub const STEP_RUNS: &str = "กำลังทำ";
pub const STEP_DONE: &str = "เสร็จ";
pub const STEP_FAILED: &str = "ไม่สำเร็จ";
pub const STEP_OPEN: &str = "ทำต่ออยู่เบื้องหลัง";
pub const STOP: &str = "หยุด";
pub const TELL_MORE: &str = "บอกเพิ่ม";
pub const TYPE_MORE: &str = "พิมพ์ต่อ";
pub const SEE_CHAT: &str = "ดูในแชท";
pub const TELL: &str = "บอกงาน";
pub const TELL_HINT: &str = "บอกงานที่อยากให้ทำ";
pub const SEND: &str = "ส่ง";
/// In front of the folder of a chat.
pub const IN: &str = "ใน";
pub const QUEUES: &str = "แชทนี้กำลังทำงาน ข้อความจะเข้าคิว";
pub const SET_UP: &str = "ตั้งค่า";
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
/// What stands on the pages that are still to be made.
pub const NEEDS_LATER: &str = "เรื่องที่ทุกแชทรอคำตอบจากคุณจะรวมอยู่ที่นี่ ตอนนี้ตอบได้ในแชทของแต่ละเรื่อง";
pub const SET_UP_LATER: &str = "ผู้ให้บริการ โมเดล และโฟลเดอร์ทำงานจะตั้งได้ที่นี่ ตอนนี้ตั้งได้ด้วย waja ในเทอร์มินัล";
pub fn needs(count: usize) -> String {
    format!("{NEEDS_YOU} {count} เรื่อง")
}

// What can be done with a chat.
pub const CHAT_MENU: &str = "เมนูของแชท";
pub const RENAME: &str = "เปลี่ยนชื่อ";
pub const NAME: &str = "ชื่อแชท";
pub const SAVE: &str = "บันทึก";
pub const CANCEL: &str = "ยกเลิก";
pub const DELETE: &str = "ลบแชท";
pub const DELETE_ASKS: &str = "ลบแชทนี้ไหม";
pub const DELETE_MEANS: &str = "ข้อความทั้งหมดในแชทนี้จะหายไป และกู้คืนไม่ได้";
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
pub const EMPTY_ASKS: &str = "อยากให้ทำอะไร";
pub const IS_READ: &str = "กำลังอ่านแชท";
pub const QUEUED: &str = "เข้าคิว จะอ่านในขั้นถัดไป";
pub const LOST: &str = "ไม่ได้ส่ง";
pub const SEND_AGAIN: &str = "ส่งอีกครั้ง";
pub const TO_END: &str = "ไปท้ายสุด";
/// How a step ended that nobody kept.
pub const STEP_UNKNOWN: &str = "ไม่มีบันทึกว่าจบอย่างไร";
pub const ONLY_THE_BEGINNING: &str = "แสดงแค่ส่วนต้น เพราะยาวเกินไป";
pub fn steps(count: usize) -> String {
    format!("ทำไป {count} ขั้น")
}
pub fn steps_failed(count: usize) -> String {
    format!("{STEP_FAILED} {count}")
}
pub fn steps_open(count: usize) -> String {
    format!("{STEP_OPEN} {count}")
}
pub fn first_lines(shown: usize, all: usize) -> String {
    format!("แสดง {shown} บรรทัดแรก จาก {all} บรรทัด")
}
/// How long a step took.
pub fn took(seconds: f64) -> String {
    let whole = seconds.clamp(0.0, 1e9) as u64;
    match (whole / 3600, whole / 60 % 60, whole % 60) {
        (0, 0, 0..10) => format!("{:.1} วิ", seconds.max(0.0)),
        (0, 0, seconds) => format!("{seconds} วิ"),
        (0, minutes, seconds) => format!("{minutes} {MINUTES} {seconds} วิ"),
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
pub const MESSAGE_HINT: &str = "พิมพ์ถึง Waja";
pub const MESSAGE_HINT_BUSY: &str = "บอกเพิ่มได้ระหว่างที่ทำอยู่";
pub const SEND_KEYS: &str = "Enter ส่ง, Shift+Enter ขึ้นบรรทัดใหม่";
pub const LOOK_AGAIN: &str = "ดูอีกครั้ง";
pub const OLD_SETTINGS: &str = "แชทนี้ยังใช้การตั้งค่าเดิม เพราะมีโปรแกรมที่เปิดไว้รันอยู่";
pub const RENEW: &str = "ใช้ค่าใหม่";
pub const RENEW_ENDS: &str = "กดแล้วโปรแกรมนั้นจะหยุด";

// The folder of a chat.
pub const CHOOSE_FOLDER: &str = "เลือกโฟลเดอร์";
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
    pub const ASKING: &str = "การ์ดที่รอคำตอบ";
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
    pub const ASKS: &str = "Waja ขออนุญาต";
    pub const WHY: &str = "จะเปลี่ยนแปลงอะไรบางอย่าง ในโฟลเดอร์ ~/Waja";
    pub const ALLOW: &str = "อนุญาตครั้งนี้";
    pub const REFUSE: &str = "ไม่อนุญาต";
    pub const HINT: &str = "http://127.0.0.1:11434";
    pub const FIELD: &str = "ที่อยู่";
    pub const TYPED: &str = "ข้อความ";
    pub const CARD: &str = "ที่อยู่ของผู้ให้บริการ";
    pub const EXPLAINED: &str = "ขึ้นต้นด้วย http:// หรือ https://";
    pub const MESSAGE: &str = "อ่าน **14 ฉบับ** แล้ว เหลือ [ใบเสนอราคา](https://example.com) ที่ต้องตอบก่อน `17:00`\n\n- นัดตรวจงานของสาขาลาดพร้าว\n- คำถามของผู้ใหญ่เรื่องน้ำรั่ว";
}
