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
