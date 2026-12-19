//! Every word on a screen.

pub const TITLE: &str = "Waja";
pub const EMPTY: &str = "ยังไม่มีอะไรให้ดู";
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
