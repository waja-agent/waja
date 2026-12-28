//! Language is part of each shell, shared by its window and island.
//! Only pass UI labels here, never chat content, paths or command output.
use waja_protocol::Level;
use waja_protocol::keeper::Ceiling;

use crate::words;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Hash)]
pub enum Language {
    #[default]
    English,
    Thai,
}

impl Language {
    pub fn code(self) -> &'static str {
        match self {
            Self::English => "en",
            Self::Thai => "th",
        }
    }
    pub fn english(self) -> bool {
        self == Self::English
    }
    pub fn text(self, label: &str) -> &str {
        if !self.english() {
            return label;
        }
        match label {
            words::COMMAND => "Command",
            words::SCHEDULED_WORK => "Scheduled work",
            words::SCHEDULE_WORK => "Schedule work",
            words::SCHEDULE_IT => "Schedule",
            words::NOTHING_SCHEDULED => "Nothing is scheduled",
            words::SCHEDULED_ALREADY => "Already scheduled",
            words::SCHEDULED => "Scheduled",
            words::UNSCHEDULED => "Scheduled work removed",
            words::SCHEDULE_TEXT => "Message to send",
            words::SCHEDULE_KIND => "When to send",
            words::SCHEDULE_UNIT => "Unit of time",
            words::TIME => "Time",
            words::EVERY => "Every",
            words::NEXT_ROUND => "Next round",
            words::BY_TIME => "Scheduled message",
            words::SCHEDULE_MODE => "Uses the last mode of this chat:",
            words::SCHEDULE_NEW_MODE => "Uses the mode of new chats:",
            words::SCHEDULE_NOW_MODE => "Uses the mode Waja has at that time, now:",
            words::SCHEDULE_ASKS => "Asks before changes until you send a message there in another mode",
            words::SCHEDULE_ROOM_MODE => {
                "Uses the rights of your last message in this room, and no more than you allow by then"
            }
            words::ONLY_WHILE_OPEN => "Runs only while Waja is open",
            words::MISSED_TERMINAL => "The chat was open in Terminal",
            words::MISSED_LATE => "More than 12 hours late",
            words::SCHEDULE_NO_TEXT => "Enter a message first",
            words::SCHEDULE_COMMAND => "The message can’t start with /",
            words::SCHEDULE_TOO_LONG => "The message is too long",
            words::SCHEDULE_CLOCK => "Enter a time from 00:00 to 23:59",
            words::SCHEDULE_COUNT => "Use 1 minute to 30 days",
            words::SCHEDULE_ENDED => "This chat’s program closed first. Try again",
            "ทุกวัน" => "Every day",
            "ทำซ้ำ" => "Repeat",
            "ครั้งเดียว" => "Once",
            "ชั่วโมง" => "hours",
            "วัน" => "days",
            words::WAJA_NOT_STARTED => "Couldn’t start waja",
            words::WAJA_SAID_NOTHING => "waja quit without an explanation",
            words::WAJA_TOO_SLOW => "waja took too long to respond",
            words::WAJA_NOT_UNDERSTOOD => "Couldn’t read the reply from waja",
            words::ONE_LINE => "Use a single line",
            words::FOLDER_NOT_THERE => "Couldn’t open the working folder",
            words::TITLE_TOO_LONG => "Chat titles can have up to 80 characters",
            words::TITLE_EMPTY => "Enter a chat title",
            words::STARTS => "Starting",
            words::THINKS => "Waiting for the model",
            words::THINKING => "Thinking",
            words::THOUGHT => "Thought",
            words::STOPS => "Stopping",
            words::PROVIDER_WAITS => "Reconnecting to provider",
            words::NEEDS_YOU => "Needs attention",
            words::HOURS => "h",
            words::MINUTES => "min",
            words::WHY_CHANGE => "May make changes",
            words::WHY_CRITICAL => "May delete data, change access or publish work",
            words::WHY_EXTERNAL => "Access outside the working folders",
            words::WHY_SCRIPT => {
                "Python can edit project files. Allow for this task covers routine steps until the task ends or you send a new request."
            }
            words::WHY_REVIEW => "Review this command and approve it only once",
            words::WHY_SECRET => "May expose secrets from files or environment variables",
            words::WHY_INPUT => "Sends input to a running program",
            words::WHY_EVERY => "Always ask is on",
            words::WHY_APP => "Set to ask before this tool of the app is used",
            words::WHY_UNKNOWN => "Unknown reason in this version",
            words::RUNS => "Command to run",
            words::TYPES => "Input to send",
            words::NOTE_RESET => "Closes the current terminal and stops all its processes first",
            words::NOTE_BACKGROUND => "Runs in the background",
            words::MAY_IT_RUN => "Run this command?",
            words::MAY_IT => "Allow this action?",
            words::FOLDER => "Folder",
            words::FOLDER_UNKNOWN => "The working folder is unknown",
            words::WHY => "Reason",
            words::ALSO => "Note",
            words::CHAT => "Chat",
            words::ALLOW_ONCE => "Allow once",
            words::ALLOW_TURN => "Allow for this task",
            words::WAITS_APPROVAL => "Waiting for approval",
            words::WAITS_ANSWER => "Waiting for your answer",
            words::ALLOW_OTHERS => "Approval options",
            words::SKIP_QUESTION => "Skip question",
            words::FOLD_QUESTION => "Minimize question",
            words::UNFOLD_QUESTION => "Restore question",
            words::ANSWER_FIRST => "Answer this question to continue",
            words::ANSWER_TOO_LONG => "Use up to 4,000 characters",
            words::REFUSE => "Deny",
            words::TAB_CHOOSES => "Press Tab to select a response",
            words::DONE => "Completed",
            words::DONE_WITHOUT_WORDS => "Finished without a reply",
            words::FAILED => "Failed",
            words::BROKE => "Stopped",
            words::DIED => "Waja stopped unexpectedly. Changes already made remain in place.",
            words::INTERRUPTED => "Stopped before completion",
            words::NOT_SENT => "Message not sent",
            words::OPEN_ELSEWHERE => "This chat is open in Terminal",
            words::GO_ON => "Continue",
            words::AGAIN => "Retry",
            words::NEW_CHAT => "New chat",
            words::NO_PROVIDER => "Choose a provider",
            words::NO_KEY => "Enter your provider key",
            words::NO_MODEL => "Choose a model",
            words::NO_FOLDER => "Confirm your working folder",
            words::NOT_READY => "Finish setup first",
            words::WORKS => "Working",
            words::NOTHING_WORKS => "Idle",
            words::READY => "Ready",
            words::CLICK_TO_TYPE => "Click to type",
            words::STEP => "Step",
            words::STEP_RUNS => "Running",
            words::STEP_WAITS => "Awaiting approval",
            words::QUESTIONS => "Questions",
            words::QUESTION_SKIPPED => "Questions dismissed",
            words::NO_ANSWER => "(no answer)",
            words::NEXT => "Next",
            words::QUESTION_BEFORE => "Previous question",
            words::QUESTION_AFTER => "Next question",
            words::UPDATES => "Updates",
            words::STEP_DONE => "Done",
            words::PLAN => "Plan",
            words::PLAN_PENDING => "To do",
            words::PLAN_CANCELLED => "Dropped",
            words::STEP_PARTIAL => "Partial",
            words::STEP_SKIPPED => "Skipped",
            words::STEP_BLOCKED => "Blocked",
            words::STEP_STOPPED => "Stopped",
            words::STEP_FAILED => "Failed",
            words::STEP_OPEN => "Running in background",
            words::CREATED => "Created",
            words::DELETED => "Deleted",
            words::CHANGES => "Changes",
            words::VIEW_CHANGES => "View changes",
            words::UNDO => "Undo",
            words::REDO => "Redo",
            words::MORE_CHANGES => "Some changes may not be listed.",
            words::STOP => "Stop",
            words::TELL_MORE => "Add instructions",
            words::TYPE_MORE => "Follow up",
            words::SEE_CHAT => "View chat",
            words::TELL => "New task",
            words::TELL_HINT => "Describe a task",
            words::SEND => "Send",
            words::IN => "in",
            words::THIS_TASK => "This task",
            words::NEW_MESSAGES => "New messages",
            words::QUEUES => "The next message will be queued",
            words::SET_UP => "Settings",
            words::QUICK_PANEL => "Quick panel",
            words::OPEN_APP => "Open Waja",
            words::MENU => "Menu",
            words::CHATS => "Recent chats",
            words::ALL_CHATS => "All chats",
            words::BACK => "Back to chat",
            words::IN_TERMINAL => "Open in Terminal",
            words::NOTHING_WAITS => "All caught up",
            words::NOTHING_WAITS_MEANS => "Requests for approval appear here and on the island.",
            words::OPENS_CHAT => "Open this chat",
            words::FIRST_USE => "Welcome to Waja",
            words::FIRST_USE_MEANS => "Choose a provider, a model and a folder to get started.",
            words::SETUP_IS_READ => "Loading settings",
            words::SAVES => "Saving",
            words::PROVIDER => "Provider",
            words::PROVIDER_MEANS => {
                "Your provider runs the AI model and receives your messages. It can be a service or a local server."
            }
            words::PROVIDER_HELP => {
                "Choose LiteLLM for a company gateway, Ollama for a local model, or a service you have an account with."
            }
            words::PROVIDER_KEY => "Get an API key from your provider.",
            words::CHANGE_PROVIDER => "Change provider",
            words::SEARCH_PROVIDER => "Search providers",
            words::SIGNED_IN => "Signed in",
            words::ACCOUNT => "Account",
            words::CHANGE_ACCOUNT => "Manage account",
            words::NO_ACCOUNT => "Not signed in",
            words::SIGN_IN_REFUSED => "This sign-in no longer works. Sign in again",
            words::SIGN_OUT => "Sign out",
            words::HAS_KEY => "Key saved",
            words::NEEDS_NO_KEY => "No key needed",
            words::ADDRESS_EMPTY => "Enter a server URL",
            words::ADDRESS_SCHEME => "Start with http:// or https:// followed by the server name.",
            words::ADDRESS_USER => "Remove the username and password from the URL. Enter the key in the next step.",
            words::ADDRESS_ODD => "Remove spaces and the characters ? # or \\ from the URL.",
            words::ADDRESS_HIDDEN => "Waja masks part of this URL with [hidden]. Enter the entire URL to change it.",
            words::ADDRESS_OPEN => {
                "This HTTP server is outside your network. Anyone on the connection could read your key and messages. Use HTTPS if available."
            }
            words::KEY => "API key",
            words::KEY_MEANS => "Your provider uses this secret key to identify your account.",
            words::KEY_SEEN => "Commands run by Waja can access this key.",
            words::KEY_ANY => "If your server does not require a key, enter any word.",
            words::KEY_HINT => "Paste your API key",
            words::KEY_ODD => "Use a single line without spaces. Copy and paste the key again.",
            words::KEY_LETTERS => "Use only ASCII characters in the key. Check your keyboard layout.",
            words::KEY_REFUSED => "The provider rejected this key.",
            words::KEY_IS_SET => "Key saved",
            words::SAVE_KEY => "Save key",
            words::CHANGE_KEY => "Change key",
            words::OLD_KEY => "Use existing key at new URL",
            words::NEW_KEY => "Enter a new key",
            words::MODEL => "Model",
            words::MODEL_MEANS => {
                "Models vary in capabilities and cost. Choose one to read and respond to your messages."
            }
            words::CHANGE_MODEL => "Change model",
            words::SEARCH_MODEL => "Search models",
            words::NO_MATCH => "No matches",
            words::MODELS_NONE => "No models listed. Enter a model name below.",
            words::MODELS_FAILED => "Couldn’t load models. Check the server URL and key above.",
            words::NOT_REACHED => "The server may be offline.",
            words::TYPE_MODEL => "You can also type a model name.",
            words::WORK_FOLDER => "Working folder",
            words::FOLDER_MEANS => "Waja works and saves files here. Confirm to create the folder if needed.",
            words::CHANGE_FOLDER => "Change folder",
            words::USE_FOLDER => "Use this folder",
            words::OTHER_FOLDER => "Choose another folder",
            words::FOLDER_NOT_MADE => "Couldn’t create the folder",
            words::FOLDER_NOT_WRITTEN => "Couldn’t write to this folder",
            words::ASKS => "Permissions",
            words::ASKS_EVERY => "Always ask",
            words::ASKS_QUIET_REQUIRED => {
                "The permissions.denyInsteadOfPrompting setting denies steps that need approval."
            }
            words::ASKS_REQUIRED => "The permissions.alwaysAsk setting requires approval even in Auto.",
            words::ASKS_LIVE => {
                "Full access applies to this task and new messages in all chats. Other running tasks keep their permissions."
            }
            words::ASKS_REVOKE => {
                "This task has Full access. Choosing another mode restores Auto for this task and sets the new mode for future messages."
            }
            words::ASKS_UPDATING => "Updating permissions for this task…",
            "เปิดสิทธิ์เต็มสำหรับงานนี้ไม่ได้ สิทธิ์เดิมยังคงอยู่" => {
                "Couldn’t turn on Full access for this task. Its permissions haven’t changed."
            }
            "ยังยกเลิกสิทธิ์เต็มสำหรับงานนี้ไม่ได้ โปรดหยุดงานหากต้องการระงับสิทธิ์ทันที" => {
                "Couldn’t turn off Full access for this task. Stop it to revoke access immediately."
            }
            words::ASKS_FROM_NOW => {
                "Applies to new messages in all chats. Running tasks keep their current permissions."
            }
            "แชทยังใช้สิทธิ์เดิม รอให้งานเบื้องหลังจบหรือเริ่มโปรแกรมใหม่ แล้วกดส่งอีกครั้ง" => {
                "This chat still uses its previous permissions. Wait for the background task to finish or restart the program, then retry."
            }
            words::WAJA_BROKEN => "Waja files are missing or incompatible. Reinstall Waja.",
            words::WAJA_DOES_NOT_START => "Couldn’t start Waja",
            words::QUIT => "Quit Waja",
            "ปิด" => "Close",
            words::QUIT_NOT => "Go back",
            words::APP_GONE_STOPS => "The work stops when the app is closed.",
            words::GO_ON_BEHIND => "Continue in background",
            words::STOP_ALL => "Stop everything",
            words::STOP_ALL_CLOSES => "A program was left open. Stopping everything closes it too.",
            words::STOP_ALL_SCHEDULES => "Stopping everything also stops scheduled work until you open Waja again.",
            words::STILL_OPEN => "A program that was left open is still running",
            words::KEEP_ANSWER => "Remember this answer",
            words::SYSTEM_ASKS_TITLE => "Let Waja notify you?",
            words::SYSTEM_ASKS => {
                "Answer the question from macOS first. Waja then quits by itself, and the work continues in the background."
            }
            words::SCHEDULES_GO_ON => "Scheduled work continues after you quit Waja",
            words::CLOSE_WAJA => "Quit Waja",
            words::LOST_GOES_ON => "You can’t see or answer this work until it ends or is stopped.",
            words::LOST_WAITS => "Waja can’t verify itself to its background keeper",
            words::WAIT_FOR_END => "Wait until it ends",
            words::STOP_ALL_ASKS => "Stop all work?",
            words::STOPS_LOST => "Running work stops partway. Programs it left open are closed too.",
            words::STOP_ALL_NOW => "Stop now",
            words::WHEN_QUITTING => "When you quit Waja",
            words::WHEN_QUITTING_MEANS => "Applies while something is running.",
            words::ASK_EACH_TIME => "Ask every time",
            words::BEGIN_WITH_COMPUTER => "Start at login",
            words::BEGIN_WITH_COMPUTER_MEANS => "Scheduled work continues after a restart, without opening the app.",
            words::ALLOW_IN_SYSTEM => {
                "macOS hasn’t allowed it yet. Turn on Waja in System Settings › General › Login Items."
            }
            words::LOGIN_NOT_KNOWN => "Couldn’t ask macOS about this. Open this page again to retry.",
            words::STAY_AWAKE => "Stay awake on power",
            words::STAY_AWAKE_MEANS => "Only while there is background work. On battery, the computer sleeps as usual.",
            words::CEILINGS => "Limits per request, only while the app is closed",
            words::TIME_CEILING => "Time limit",
            words::TIME_CEILING_MEANS => {
                "Stops work that takes this long. Time spent waiting for your answer doesn’t count."
            }
            words::TOKEN_CEILING => "Token limit",
            words::TOKEN_CEILING_MEANS => "Stops work that uses this many tokens, including those of all helpers.",
            words::TOKENS => "tokens",
            words::WRONG_CEILING => "Enter a whole number from 1 up",
            words::ONLY_SIGNED => {
                "This build of Waja can’t continue after you quit, because it isn’t signed with a certificate. Work stops when the app is closed."
            }
            words::NO_ROOMS => "This build of Waja has no rooms",
            "ห้อง" => "Rooms",
            "เธรด" => "Thread",
            "เป้าหมาย" => "Goal",
            "งาน" => "Tasks",
            "มอบงานให้" => "gave work to",
            "ส่งผลให้" => "reported to",
            "ปลุกคนรับให้ตอบ" => "wakes who gets it for an answer",
            "อ่านในรอบถัดไป ไม่ปลุก" => {
                "is read in the next turn and wakes nobody"
            }
            "ถามคนเดิมได้ 3 ครั้งต่องาน" => {
                "The same one can be asked 3 times in a task"
            }
            "หยุดงานในห้องของเอเจนต์นี้ก่อนลบ" => {
                "Stop the work in the rooms of this agent before you delete it"
            }
            "เริ่มเธรด" => "Start a thread",
            "เริ่มเธรดให้" => "started a thread for",
            "คุณเริ่มเธรดให้" => "You started a thread for",
            "ส่งผลจากเธรด" => "brought a result from the thread",
            "ปิดเธรด" => "Close thread",
            "หยุดเธรด" => "Stop thread",
            "กลับไปที่ห้อง" => "Back to the room",
            "เรื่อง" => "Title",
            "ให้ใครทำ" => "Who does it",
            "โจทย์" => "Task",
            "โจทย์จากคุณ" => "Task from you",
            "โจทย์ที่ได้รับจาก" => "Task from",
            "ชื่อเรื่องยาวเกิน 80 ตัวอักษร" => {
                "The title is longer than 80 characters"
            }
            "เริ่ม" => "Start",
            "รอคุณ" => "Needs you",
            "ตอบในเธรด" => "Reply in the thread",
            "เสร็จแล้วส่งผลกลับเข้าห้อง ข้อความในเธรดไม่ไปรบกวนตัวอื่น" => {
                "The result goes back to the room. What is said here disturbs nobody else."
            }
            "เสร็จแล้วส่งผลกลับเข้าแชท" => {
                "The result goes back to the chat"
            }
            "เอเจนต์ของเธรดนี้ถูกลบแล้ว อ่านได้อย่างเดียว" => {
                "The agent of this thread was deleted. You can only read here."
            }
            "ไฟล์ของเอเจนต์ของเธรดนี้ใช้ไม่ได้ อ่านได้อย่างเดียว" => {
                "The file of this thread’s agent cannot be used. You can only read here."
            }
            "เอเจนต์ของเธรดนี้ไม่อยู่ในห้องแล้ว อ่านได้อย่างเดียว" => {
                "The agent of this thread is not in the room any more. You can only read here."
            }
            words::THREAD_UNSURE => {
                "It is not known whether the thread has started. Look for its card before you start it again."
            }
            words::THREAD_NEEDS_SETUP => "Finish the setup of Waja first. Then start the thread again.",
            "สร้างห้อง" => "New room",
            "ตั้งค่าห้อง" => "Room settings",
            "เอเจนต์ในห้อง" => "Agents in the room",
            "สมาชิก" => "Members",
            "เพิ่มสมาชิก" => "Add member",
            "ตัวหลักของห้อง" => "Lead",
            "เอเจนต์ที่เพิ่มได้" => "Agents you can add",
            "เอเจนต์ทุกตัวอยู่ในห้องนี้แล้ว" => {
                "All of your agents are in this room"
            }
            "ห้องมีได้ไม่เกิน 8 ตัว" => "A room has 8 agents at most",
            "งานที่เอเจนต์นี้ทำหรือรอคำตอบอยู่ในห้องจะหยุด" => {
                "What this agent does or waits for in the room stops"
            }
            "เธรดของเอเจนต์นี้ในห้องหยุดด้วย" => {
                "Its threads in the room stop too"
            }
            "นำออก" => "Remove",
            "ลบห้อง" => "Delete room",
            "เริ่มบทสนทนาใหม่" => "Start a new conversation",
            "เอเจนต์ไม่รู้เรื่องที่คุยมาก่อนหน้า คุณยังเห็นข้อความเดิม คำสั่งที่ค้างในเทอร์มินัลของเอเจนต์หยุด" => {
                "The agents know nothing of what was said before. You still see it. Commands that still run in their terminals stop"
            }
            "คำสั่งที่ค้างในเทอร์มินัลของห้องนี้จะหยุด" => {
                "Commands that still run in the terminals of this room stop"
            }
            "แต่ละตัวเก็บสรุปสั้น ๆ แทนบทสนทนายาว ใช้โทเคนเพื่อสรุป" => {
                "Each agent keeps a short summary in place of its long conversation. Writing it uses tokens"
            }
            "ย่อ" => "Compact",
            "ลบประวัติ" => "Delete history",
            "ลบข้อความ บทสนทนาของเอเจนต์ และเธรดของห้องนี้" => {
                "Deletes the messages, the conversations of the agents and the threads of this room"
            }
            "ข้อความในห้องและบทสนทนาของเอเจนต์ถูกลบถาวร กู้คืนไม่ได้" => {
                "The messages in the room and the conversations of its agents are deleted for good. This cannot be undone"
            }
            "ห้อง ค่าที่ตั้งไว้ ความจำ งานตามเวลา สมาชิก และไฟล์ในโฟลเดอร์งานยังอยู่" => {
                "The room, its settings, its memory, its scheduled work, its members and the files in the working folder stay"
            }
            "ตัวดูแลงานที่เปิดอยู่เป็นรุ่นเก่า เปิด Waja ใหม่ก่อนจึงจะใช้ปุ่มเหล่านี้ได้" => {
                "The keeper that runs is an older one. Open Waja again to use these buttons"
            }
            "ห้องกำลังทำงาน หยุดห้องก่อนจึงจะใช้ปุ่มเหล่านี้ได้" => {
                "The room is at work. Stop it to use these buttons"
            }
            "บทสนทนาใหม่เริ่มตรงนี้" => "A new conversation begins here",
            "หยุดห้อง" => "Stop room",
            "กำลังลบห้อง" => "Deleting the room",
            "เมนูของห้อง" => "Room menu",
            "ไม่มีห้องนี้แล้ว" => "This room is gone",
            "มีบรรทัดใหม่" => "New lines",
            "งานที่ทำอยู่ในห้องจะหยุด" => "The work in the room stops",
            "บทสนทนาของเอเจนต์ในห้องและเธรดถูกลบด้วย ไฟล์ในโฟลเดอร์งานไม่ถูกแตะ" => {
                "The conversations of its agents and its threads are deleted too. Files in the working folder stay."
            }
            "ห้องหยุดอยู่ ข้อความล่าสุดของคุณยังไม่ได้คำตอบ" => {
                "The room has stopped. Your last message has no answer yet."
            }
            "ห้องหยุดเมื่อปิดแอป" => "The room stops when the app closes",
            "ไฟล์ของห้องนี้ใช้ไม่ได้ อ่านได้อย่างเดียว" => {
                "The file of this room cannot be used. You can only read here."
            }
            "ไม่มีเอเจนต์ในห้องแล้ว อ่านได้อย่างเดียว" => {
                "No agent is left in this room. You can only read here."
            }
            "ข้อความถึงห้อง" => "Message to the room",
            "ส่งถึงห้อง พิมพ์ @ เพื่อเลือกคนรับ" => {
                "Message the room. Type @ to choose who gets it."
            }
            "เลือกคนรับ" => "Who gets it",
            "ยังไม่มีใครพูดอะไรในห้องนี้" => {
                "Nobody has said anything here yet"
            }
            "ถาม" => "asks",
            "ตอบ" => "answers",
            "แจ้งไว้" => "tells",
            "รอคิว" => "Waiting for its turn",
            "ดูก่อนหน้านี้" => "Show earlier",
            "ชื่อห้อง" => "Room name",
            "เอเจนต์ (ไม่เกิน 8)" => "Agents (8 at most)",
            "ตอบเมื่อไม่ได้เรียกใคร" => "Answers when nobody is called",
            "เปลี่ยนโฟลเดอร์ของห้องที่สร้างแล้วไม่ได้" => {
                "The folder of a room cannot be changed once it is made"
            }
            "ห้องต้องมีชื่อ" => "A room needs a name",
            "กลับไปที่ตั้งค่าห้อง" => "Back to room settings",
            "เปลี่ยนรูปของห้อง" => "Change the picture of the room",
            "ใช้ใบหน้าของสมาชิก" => "Use the members’ faces",
            "คำอธิบายห้อง" => "Title",
            "ห้องนี้มีไว้ทำอะไร" => "What this room is for",
            "คำอธิบายยาวเกิน 80 ตัวอักษร" => {
                "The title is longer than 80 characters"
            }
            "คำสั่งของห้อง" => "Instructions",
            "ทุกตัวในห้องทำตาม เริ่มจากงานถัดไป" => {
                "Every agent here follows them, from its next turn on"
            }
            "เช่น ตอบเป็นภาษาไทย และบอกที่มาของตัวเลขเสมอ" => {
                "Such as: always say where a number comes from"
            }
            "คำสั่งของห้องยาวเกิน 8 KB" => {
                "The instructions are longer than 8 KB"
            }
            "เมื่อเอเจนต์ไม่ตอบ" => "No reply from an agent",
            "ไปต่อด้วยสิ่งที่มี" => "Go on without it",
            "ลองอีกครั้งแล้วรอฉัน" => "Retry, then wait for me",
            "รอฉัน" => "Wait for me",
            "ไปต่อโดยไม่รอ" => "Go on without it",
            "ทำพร้อมกัน" => "Agents at once",
            "ส่งต่องานต่อคำขอ" => "Handoffs per request",
            "ถึง" => "To",
            "ทุกตัว" => "Every agent",
            "เอเจนต์ที่อ่านอย่างเดียวไม่ได้ใช้เบราว์เซอร์" => {
                "Agents that only read do not get the browser"
            }
            "เฉพาะตัวหลัก" => "Only the lead",
            "ไม่ให้ใช้" => "Nobody",
            "เก็บความจำ" => "Keep memories",
            "เอเจนต์จดเรื่องที่ควรรู้ในครั้งต่อไป และคุณเลือกว่าจะเก็บข้อไหน" => {
                "The agents note what the next conversation should know, and you choose what is kept"
            }
            "ความจำของห้อง" => "Memory of the room",
            "ปิดอยู่ เอเจนต์ไม่อ่านและไม่จดความจำของห้อง ข้อที่มีอยู่ไม่หาย" => {
                "Off. The agents neither read nor add notes. Those that are here stay"
            }
            "ทุกตัวในห้องอ่านความจำนี้ แชทอื่นไม่เห็น อย่าใส่รหัสผ่านหรือข้อมูลลับ" => {
                "Every agent of the room reads this. Other chats do not. Put no passwords or secrets here"
            }
            "งานตามเวลาของห้อง" => "Scheduled work of the room",
            "ตัวดูแลงานที่เปิดอยู่เป็นรุ่นเก่า งานของห้องเริ่มหลังเปิด Waja ใหม่" => {
                "The keeper that runs now is an older one. The work of rooms begins once Waja is opened again"
            }
            "ถึงเวลาแล้วข้อความมาที่ห้องเหมือนคุณพิมพ์เอง ถ้าในห้องยังทำงานอยู่จะรอให้จบก่อน" => {
                "When the time comes, the message is sent to the room as if you had typed it. It waits while the room works"
            }
            "ตัวดูแลงานที่เปิดอยู่เป็นรุ่นเก่า ค่าเหล่านี้มีผลหลังเปิด Waja ใหม่" => {
                "The background keeper is from an earlier version. These settings count once Waja was reopened."
            }
            "โฟลเดอร์ของห้อง" => "Folders of the room",
            "โฟลเดอร์หลัก" => "Main folder",
            "โฟลเดอร์ที่เพิ่ม" => "Added folders",
            "เพิ่มโฟลเดอร์" => "Add folder",
            "โฟลเดอร์นี้อยู่ในห้องแล้ว" => {
                "This folder is in the room already"
            }
            "เอเจนต์รู้ว่ามีโฟลเดอร์เหล่านี้ให้ใช้ สิทธิ์ยังเหมือนเดิม สิ่งที่ต้องถามคุณก่อนก็ยังถาม" => {
                "The agents know that they can use these folders. Permissions stay as they are: what needs your approval still does."
            }
            "ชื่อห้องยาวเกิน 80 ตัวอักษร" => {
                "The name of the room is longer than 80 characters"
            }
            "เลือกเอเจนต์อย่างน้อยหนึ่งตัว" => {
                "Choose at least one agent"
            }
            words::ROOMS_AFTER_OLDER => "Rooms are back when the work left from the earlier version is done",
            words::ROOMS_BEGIN => "The background keeper is starting. Try again in a moment.",
            words::NO_KEEPER => {
                "Couldn’t start the background keeper. Work stops when the app is closed. Reopen Waja to try again."
            }
            words::SHORTCUT => "Keyboard shortcut",
            words::SHORTCUT_WORKS => "Tap Option+Space to speak. Hold it and release to send.",
            words::SHORTCUT_FAILED => "Option+Space is unavailable. Click the island instead.",
            words::CHAT_MENU => "Chat options",
            words::RENAME => "Rename",
            words::NAME => "Chat title",
            words::SAVE => "Save",
            words::CANCEL => "Cancel",
            words::DELETE => "Delete chat",
            words::DELETE_ASKS => "Delete this chat?",
            words::DELETE_MEANS => "All messages in this chat will be permanently deleted.",
            words::OPEN_STOPS => "Running programs will stop.",
            words::THREADS_WORK => "Stop the work in the threads of this chat before you delete it",
            words::DELETE_STOPS => "The current task will also stop.",
            words::IS_DELETED => "Deleting chat",
            words::TO_TERMINAL => "Open in Terminal",
            words::TERMINAL_ASKS => "Continue in Terminal?",
            words::TERMINAL_MEANS => "In Terminal, Waja runs commands without asking.",
            words::TERMINAL_COPIES => "Waja will copy a command. Paste it into Terminal to open this chat.",
            words::TERMINAL_STOPS => "The current task will stop first.",
            words::COPY_COMMAND => "Copy command",
            words::STOP_AND_COPY => "Stop and copy",
            words::CLOSES_FOR_TERMINAL => "Closing chat for Terminal",
            words::COPIED => "Command copied. Paste it into Terminal to continue.",
            words::TALK => "Conversation",
            words::EMPTY_ASKS => "What can I help with?",
            words::IS_READ => "Loading chat",
            words::QUEUED => "Pending",
            words::LOST => "Not sent",
            words::SEND_AGAIN => "Resend",
            words::TO_END => "Jump to latest",
            words::READ_MORE => "Read more",
            words::SHOW_LESS => "Show less",
            words::COPY => "Copy",
            words::COPY_SAID => "Copy message",
            words::COPY_ANSWER => "Copy response",
            words::COPY_OUTPUT => "Copy output",
            words::WAS_COPIED => "Copied",
            words::STEP_UNKNOWN => "No result recorded",
            words::ONLY_THE_BEGINNING => "Showing the beginning of a long result",
            words::LINK_NOT_OPENED => "Couldn’t open this link",
            words::CANNOT_CONNECT => "Apps can’t be connected from here",
            words::ODD_SIGN_IN => "The app gave a sign-in page that isn’t valid, so it wasn’t opened.",
            "เชื่อมบริการที่เอเจนต์ใช้ทำงาน" => {
                "Connect the services your agents work with"
            }
            "เชื่อมแล้ว" => "Connected",
            "งานประจำ" => "Everyday work",
            "ข้อมูลและโค้ด" => "Data and code",
            "เพิ่มเอง" => "Add your own",
            "เพิ่มแอปเอง" => "Add your own app",
            "กำลังโหลดแอป" => "Loading apps",
            "กำลังโหลดเครื่องมือ" => "Loading tools",
            "ปิดข้อความนี้" => "Dismiss this message",
            "Waja ถามก่อนใช้เครื่องมือของแอปทุกครั้งแล้ว เลือกตัวที่ไม่ต้องถามได้ในหน้าของแอป" => {
                "Waja now asks before every use of an app’s tools. Choose the ones that need no asking on the app’s page."
            }
            "กำลังเชื่อมต่อ" => "Connecting",
            "เข้าสู่ระบบหมดอายุ" => "Sign-in expired",
            "ปิดอยู่ใน config.json" => "Off in config.json",
            "ใช้ไม่ได้" => "Not working",
            "เชื่อมต่อ" => "Connect",
            "เชื่อมใหม่" => "Reconnect",
            "เลิกเชื่อม" => "Disconnect",
            "มากับ Waja" => "Comes with Waja",
            "คำแนะนำที่สอนเอเจนต์ให้ทำงานแบบหนึ่ง" => {
                "Guides that teach an agent one way to work"
            }
            "ค้นหาทักษะ หรือวางลิงก์ GitHub" => {
                "Search skills or paste a GitHub link"
            }
            "เอเจนต์สำเร็จรูป พร้อมคำสั่งและทักษะของตัวเอง" => {
                "Ready-made agents with their own instructions and skills"
            }
            "ค้นหาเอเจนต์ หรือวางลิงก์ GitHub" => {
                "Search agents or paste a GitHub link"
            }
            "มีรุ่นใหม่" => "Newer versions",
            "งานเอกสาร" => "Documents",
            "เพิ่มไว้แล้ว" => "Added",
            "สร้างเอง" => "Make your own",
            "ไม่พบเอเจนต์ที่ตรงกัน" => "No matching agent",
            "ดูสิ่งที่เปลี่ยน" => "See what changes",
            "ไม่ได้ใช้" => "Not used",
            "ทำอะไรได้" => "What it may do",
            "เพิ่มเอเจนต์" => "Add agent",
            "อัปเดตเอเจนต์" => "Update agent",
            "มีเอเจนต์นี้อยู่แล้ว" => "You have this agent already",
            "เพิ่มแล้วยังไม่ได้แอปใด เปิดให้ในหน้าของเอเจนต์" => {
                "It gets no app yet. Turn them on in the agent’s page"
            }
            "อัปเดตไม่เปลี่ยนสิทธิ์และแอปที่ตั้งไว้" => {
                "An update changes none of its rights and apps"
            }
            "เอเจนต์นี้บอกว่าต้องใช้แอป" => {
                "This agent says it needs apps"
            }
            "ยังไม่ได้แอปใดจนกว่าคุณจะเปิดให้" => {
                "It gets none of them until you turn it on"
            }
            "ไม่รู้จักแอปนี้" => "Waja does not know this app",
            "ผู้ช่วยประชุม" => "Meeting helper",
            "เปลี่ยนบันทึกประชุมเป็นรายการงาน พร้อมชื่อคนรับและกำหนดส่ง" => {
                "Turn meeting notes into tasks with owners and dates"
            }
            "คนทดสอบ" => "Tester",
            "ลองใช้งานตามขั้นตอนจริง แล้วรายงานจุดที่พัง พร้อมวิธีทำซ้ำ" => {
                "Try the real steps, then report what breaks and how to repeat it"
            }
            "นักแปล" => "Translator",
            "แปลไทยและอังกฤษโดยรักษาความหมายเดิม" => {
                "Translate Thai and English and keep the meaning"
            }
            "ตรวจลิงก์นี้" => "Check this link",
            "ดูว่ามีอะไรข้างในก่อน ยังไม่เพิ่มอะไร" => {
                "See what is inside first. Nothing is added yet"
            }
            "ทักษะของคุณ" => "Your skills",
            "งานทั่วไป" => "General",
            "พัฒนาโปรแกรม" => "Programming",
            "ภายนอก" => "External",
            "ที่มา" => "Source",
            "เขียนทักษะ" => "Write a skill",
            "ไม่พบทักษะที่ตรงกัน" => "No matching skill",
            "กำลังตรวจ" => "Checking",
            "เพิ่มไม่ได้:" => "Can’t be added:",
            "ดูรุ่นใหม่ไม่ได้" => "Couldn’t look for newer versions",
            "ยังไม่มีใครใช้" => "Nobody uses it",
            "อัปเดต" => "Update",
            "ภายนอก ยังไม่มีใครตรวจ" => "External, reviewed by nobody",
            "ไฟล์ที่จะเพิ่ม" => "Files to add",
            "ไฟล์ที่เหมือนเดิม" => "Unchanged files",
            "สิ่งที่เปลี่ยน" => "What changes",
            "แก้" => "Changed",
            "ดู" => "View",
            "รันโค้ดได้" => "Can run code",
            "ตรวจแล้ว" => "Checked",
            "ไม่พบคีย์หรือรหัสผ่านในไฟล์" => {
                "No keys or passwords found in the files"
            }
            "ไม่มีไฟล์ที่ชี้ออกนอกโฟลเดอร์" => {
                "No files that point outside the folder"
            }
            "บอกว่าต้องใช้" => "Says it needs",
            "ยังไม่ได้เชื่อม" => "Not connected",
            "ให้ใครใช้" => "Who gets it",
            "ได้อยู่แล้ว ใช้ทุกทักษะ" => {
                "Have it already, as they use every skill"
            }
            "ทักษะไม่ให้สิทธิ์ใหม่กับเอเจนต์" => {
                "A skill gives an agent no new rights"
            }
            "อัปเดตทักษะ" => "Update skill",
            "เก็บของฉัน" => "Keep mine",
            "ใช้ของใหม่" => "Use the new one",
            "คุณแก้ไว้" => "You changed it",
            "ถ้าใช้ของใหม่ ของเดิมจะถูกเก็บเป็นสำเนา" => {
                "If you use the new one, a copy of yours is kept"
            }
            "ตรวจใหม่" => "Check again",
            "มีทักษะนี้อยู่แล้ว" => "You have this skill already",
            "เป็นรุ่นล่าสุดแล้ว" => "This is the newest version",
            "เปิดไม่ได้ ไม่ใช่ข้อความหรือยาวเกิน 64 KB" => {
                "Can’t be shown. It is not text, or longer than 64 KB"
            }
            "ชื่อนี้มีอักขระที่ไฟล์เก็บไม่ได้" => {
                "This name has characters that the file can’t keep"
            }
            "คำอธิบายนี้มีอักขระที่ไฟล์เก็บไม่ได้" => {
                "This description has characters that the file can’t keep"
            }
            "คำอธิบายยาวได้ไม่เกิน 500 ตัวอักษร" => {
                "A description has at most 500 characters"
            }
            "คำแนะนำยาวเกิน 64 KB" => "The instructions are longer than 64 KB",
            "มีการแก้ทักษะนี้จากที่อื่น" => {
                "This skill was changed elsewhere"
            }
            "บันทึกทักษะแล้ว" => "Skill saved",
            "ลบทักษะแล้ว" => "Skill deleted",
            "ลบทักษะ" => "Delete skill",
            "ไฟล์ยังเหมือนตอนที่เพิ่ม เพิ่มใหม่ได้จากที่เดิม" => {
                "Its files are as they were added. You can add it again from the same place"
            }
            "เอเจนต์อ่านบรรทัดนี้เพื่อเลือกว่าจะใช้ทักษะเมื่อไร" => {
                "Agents read this line to choose when to use the skill"
            }
            "ขั้นตอนที่เอเจนต์ทำตามเมื่อใช้ทักษะนี้" => {
                "The steps an agent follows when it uses this skill"
            }
            "คำแนะนำ" => "Instructions",
            "คำอธิบาย" => "Description",
            "ทักษะนี้มาจากที่อื่น แก้ที่นี่ไม่ได้" => {
                "This skill comes from elsewhere and can’t be changed here"
            }
            "ไฟล์อื่นในทักษะ:" => "Other files of the skill:",
            "สิ่งที่พิมพ์ไว้ในฟอร์มของทักษะจะหายไป" => {
                "What you typed for the skill will be lost"
            }
            "ถามก่อนทุกอย่าง" => "Asks before everything",
            "ถามก่อนเขียน" => "Asks before writing",
            "ถามก่อนบางอย่าง" => "Asks before some things",
            "อ่านอย่างเดียว" => "Reads only",
            "ไม่ถาม" => "Doesn’t ask",
            "ปิดทุกเครื่องมือ" => "All tools off",
            "แอปไม่รับ key นี้ ตรวจว่า key ยังใช้ได้และมีสิทธิ์พอ" => {
                "The app doesn’t take this key. Check that it is still valid and may do enough."
            }
            "แอปนี้ต้องใช้ key" => "This app needs a key",
            "แอปนี้ต้องใช้ key หรือวิธีเข้าสู่ระบบที่ Waja ไม่รู้จัก ตั้งใน config.json ตามคู่มือข้อ 3" => {
                "This app needs a key, or a sign-in that Waja doesn’t know. Set it in config.json as chapter 3 of the guide tells."
            }
            "รอเข้าสู่ระบบนานเกินไป ลองเชื่อมต่ออีกครั้ง" => {
                "Signing in took too long. Try to connect again."
            }
            "ต้องมีที่อยู่" => "An address is needed",
            "ที่อยู่ต้องขึ้นต้นด้วย https://" => {
                "The address must begin with https://"
            }
            "ชื่อยาวได้ไม่เกิน 80 ตัวอักษร" => {
                "The name can have at most 80 characters"
            }
            "ที่อยู่ (https)" => "Address (https)",
            "ต่อกับบริการที่มีเซิร์ฟเวอร์ให้เอเจนต์ใช้ ที่อยู่อยู่ในเอกสารของบริการนั้น Waja ไม่รู้จักแอปนี้ จึงถามก่อนใช้ทุกเครื่องมือ" => {
                "Connects a service that has a server for agents. Its documentation gives the address. Waja doesn’t know this app, so it asks before every tool."
            }
            "เข้าสู่ระบบในเบราว์เซอร์ แล้วกลับมาที่นี่" => {
                "Sign in in the browser, then come back here"
            }
            "เปิดเบราว์เซอร์อีกครั้ง" => "Open the browser again",
            "ตามแอป" => "As the app",
            "อ่าน" => "Read",
            "เขียน" => "Write",
            "เครื่องมือที่ Waja ไม่รู้ว่าอ่านอย่างเดียว นับเป็นเขียนเสมอ" => {
                "Tools that Waja doesn’t know to only read always count as writing"
            }
            "เครื่องมือที่เพิ่มมาทีหลัง" => "Tools added later",
            "กำลังอ่านรายการเครื่องมือจากแอป" => {
                "Reading the tools from the app"
            }
            "แอปยังไม่ได้บอกว่ามีเครื่องมืออะไร" => {
                "The app hasn’t told which tools it has"
            }
            "ใครใช้ได้" => "Who can use it",
            "Waja ใช้ได้ทุกแอปที่เชื่อมไว้" => {
                "Waja itself can use every connected app"
            }
            "ยังไม่ได้ให้" => "Not given",
            "ตั้งไว้เข้มกว่าแอป" => "Stricter than the app",
            "กุญแจเข้าระบบเก็บในเครื่องนี้ โมเดลและเอเจนต์ไม่เห็น" => {
                "The sign-in key stays on this computer. Models and agents don’t see it."
            }
            "กุญแจเข้าระบบถูกลบจากเครื่องนี้ สิ่งที่ตั้งไว้ให้เครื่องมือยังอยู่ และกลับมาเมื่อเชื่อมใหม่" => {
                "The sign-in key is deleted from this computer. What you set for the tools stays and comes back when you connect again."
            }
            "สิ่งที่คุณเขียนเพิ่มไว้ใน config.json จะถูกปิดไว้ ไม่ถูกลบ" => {
                "What you added in config.json is switched off, not deleted."
            }
            "ยังไม่ได้เชื่อมแอป" => "No app is connected",
            "เปิด Marketplace" => "Open Marketplace",
            "ตั้งให้เข้มกว่า" => "Set stricter",
            "ไม่มีเครื่องมือที่เปิดอยู่" => "No tool is on",
            "ไม่มีแอป" => "No apps",
            "แอป" => "Apps",
            "ตัวอย่างงาน" => "Example tasks",
            words::MESSAGE => "Message",
            words::MESSAGE_HINT => "Ask anything…",
            words::MESSAGE_HINT_BUSY => "Add follow-up…",
            words::LOOK_AGAIN => "Refresh",
            words::OLD_SETTINGS => "A running program is keeping this chat on its previous settings.",
            words::RENEW => "Apply settings",
            words::RENEW_ENDS => "This stops the running program.",
            words::CHOOSE_FOLDER => "Choose folder",
            words::FOLDER_TOO_LATE => "This chat has started and will keep its current folder.",
            words::TRUST_ASKS => "Trust this project?",
            words::TRUST_MEANS => {
                "Waja will follow AGENTS.md and .waja in this folder. They can run programs and change settings, including the server that receives your key."
            }
            words::TRUST => "Trust",
            words::DISTRUST => "Don’t trust",
            "พิมพ์งานที่อยากทำ หรือกดไมค์แล้วพูด จบแล้วส่งอัตโนมัติ" => {
                "Type a task or tap the mic to send automatically when you finish speaking"
            }
            "เริ่มด้วยคำถาม เลือกโปรเจกต์ หรือเลือกบทบาทให้ Waja" => {
                "Ask a question, pick a project or choose an agent."
            }
            "เขียนโค้ด" => "Code",
            "ช่วยเขียนโค้ดสำหรับ " => "Help me write code for ",
            "เลือกเอเจนต์" => "Choose agent",
            "แสดงแถบซ้าย" => "Show sidebar",
            "ดูการทำงานของทีม" => "View team activity",
            "ไฟล์และเบราว์เซอร์" => "Files and browser",
            "แชทนี้ไม่พร้อมรับไฟล์" => "This chat can’t accept files",
            "ไม่สามารถอ่านชื่อไฟล์นี้ได้" => {
                "Couldn’t read the file name"
            }
            "แนบรูปภาพ" => "Attach image",
            "แนบไฟล์" => "Attach file",
            "รูปภาพ" => "Images",
            "เปลี่ยนแชทแล้ว กรุณาเลือกไฟล์อีกครั้ง" => {
                "Chat changed. Select the files again."
            }
            "เพิ่มเครื่องมือ" => "Add tools",
            "ส่งข้อความในไฟล์ หรืออ้างอิงไฟล์ไบนารีด้วยพาธ" => {
                "Include text files or reference binary files by path"
            }
            "ลงมือทำตามคำขอและสิทธิ์ที่อนุมัติ" => {
                "Work on the request within approved permissions"
            }
            "วางแผนอย่างเดียว ไม่รันคำสั่งหรือแก้ไฟล์" => {
                "Plan only, without running commands or editing files"
            }
            "ลงมือทำและเรียกโมเดลเพิ่มเพื่อตรวจผล" => {
                "Act and verify with additional model calls"
            }
            "ทีมเอเจนต์" => "Agent team",
            "เลือก สร้าง หรือแก้ไขเอเจนต์" => {
                "Choose, create or edit an agent"
            }
            "ตั้งค่า Swarm" => "Configure swarm",
            "เลือกสมาชิก จำนวนและความลึก" => {
                "Choose members, concurrency and depth"
            }
            "ใช้ Waja คนเดียว" => "Use Waja alone",
            "ยกเลิกทีมและเก็บข้อความไว้" => {
                "Remove the team and keep your message"
            }
            "วางเพื่อแนบไฟล์หรือรูปภาพ" => {
                "Drop files or images to attach"
            }
            "ซูมออก" => "Zoom out",
            "ซูมเข้า" => "Zoom in",
            "โฟกัส" => "Focus",
            "โฟกัสงานที่เลือก" => "Focus selected task",
            "พอดีจอ" => "Fit",
            "แสดงทั้งกราฟ" => "Fit graph to window",
            "ใช้เครื่องมือ" => "Using tool",
            "ใช้คำสั่ง" => "Running command",
            "กำลังตอบ" => "Writing",
            "รออนุมัติ" => "Approval",
            "วางแผนเปิดตัวหน้ารายงานยอดขาย" => {
                "Plan the sales dashboard rollout"
            }
            "ตรวจโครงสร้างข้อมูลรายสาขา" => {
                "Check the data structure for each branch"
            }
            "เตรียมตัวกรองเดือนและสาขา" => {
                "Prepare month and branch filters"
            }
            "ทดสอบการคำนวณยอดรวม" => "Test the total sales calculation",
            "เทียบยอดสุทธิกับรายการคืนสินค้าของสาขาบางนา" => {
                "Reconcile net sales with returns at Bang Na"
            }
            "ออกแบบมุมมองรายเดือน" => "Design a monthly view",
            "ตรวจการแสดงผลบนจอเล็ก" => "Check the layout on small screens",
            "รวบรวมข้อเสนอแนะจากผู้ใช้" => "Collect user feedback",
            "ไม่พบข้อมูลสาขาที่ระบุ" => "Branch information not found",
            "ตรวจสอบรายการตามขอบเขตที่ได้รับแล้ว" => {
                "Reviewed the assigned items"
            }
            "กลับแชท" => "Back to chat",
            "ปิดตัวอย่าง" => "Close preview",
            "มีคำขอรออนุมัติในแชท" => {
                "A request is waiting for approval in chat"
            }
            "รอหัวหน้าทีมมอบงานให้เอเจนต์" => {
                "Waiting for the team lead to assign tasks"
            }
            "เลือกทีมในแชทแล้วส่งงาน สถานะและสายการมอบงานจะแสดงที่นี่" => {
                "Select a team and send a task in chat to see progress and delegation here."
            }
            "ดูตัวอย่าง 32 ตัว" => "Preview 32 agents",
            "กลับไปดูทุกงาน" => "Back to all tasks",
            "ทั้งหมด" => "All",
            "รอ" => "Waiting",
            "รวม" => "All",
            "ไม่มีงานในสถานะนี้" => "No tasks with this status",
            "งานที่ได้รับ" => "Assignment",
            "เวลาที่ใช้" => "Time spent",
            "ผลลัพธ์" => "Result",
            "สายการมอบงาน" => "Delegation path",
            "กิจกรรมล่าสุด" => "Recent activity",
            "สำเนาทำงาน" => "Working copy",
            "ควบคุมหน้าจอ" => "Desktop control",
            "หยุดและส่ง" => "Stop and send",
            "พูด" => "Speak",
            "ไฟล์" => "Files",
            "เบราว์เซอร์" => "Browser",
            "ขยายเต็มหน้าต่าง" => "Expand to full window",
            "กลับไปมุมมองแยก" => "Restore split view",
            "ปรับความกว้างแถบซ้าย" => "Resize sidebar",
            "ปรับความกว้างแผงขวา" => "Resize panel",
            "ปิดแผง" => "Close panel",
            "เลือกไฟล์" => "Choose files",
            "กลับไปที่รายการไฟล์" => "Back to files",
            "แสดงในโฟลเดอร์" => "Show in folder",
            "กำลังอ่านไฟล์…" => "Reading the file…",
            "ไฟล์นี้ว่างเปล่า" => "This file is empty",
            "ไม่พบไฟล์นี้แล้ว หรือเปิดอ่านไม่ได้" => {
                "This file is gone or cannot be read"
            }
            "ไฟล์นี้ใหญ่เกินกว่าจะแสดงที่นี่" => {
                "This file is too large to show here"
            }
            "ไฟล์นี้ไม่ใช่ข้อความ จึงแสดงที่นี่ไม่ได้" => {
                "This file is not text, so it cannot be shown here"
            }
            "มีหลายไฟล์ที่ใช้ชื่อนี้ เลือกไฟล์ที่จะดู" => {
                "Several files have this name. Choose one to view."
            }
            "เอาออกจากรายการ" => "Remove from list",
            "เลือกชื่อไฟล์เพื่อใส่พาธในข้อความก่อนส่ง" => {
                "Choose a file to add its path to the message."
            }
            "ที่อยู่เว็บ" => "Web address",
            "เปิดในเบราว์เซอร์" => "Open in browser",
            "ใส่ URL แล้วกด Enter เพื่อเปิดในเบราว์เซอร์ของเครื่อง" => {
                "Enter a URL and press Return to open your browser."
            }
            "เปิดด้วยเบราว์เซอร์ของเครื่อง" => {
                "Open in default browser"
            }
            "กรอกที่อยู่แบบ https:// หรือ http:// ให้ครบ" => {
                "Enter a complete https:// or http:// URL."
            }
            "ขอ Priority จากผู้ให้บริการที่รองรับ อาจมีค่าใช้จ่ายเพิ่ม" => {
                "Request priority processing where available. Extra charges may apply."
            }
            "กำลังโหลดโมเดล…" => "Loading models…",
            "โหลดรายชื่อไม่ได้ · ลองใหม่เมื่อเปิด" => {
                "Couldn’t load models · Reopen to retry"
            }
            "โหลดทักษะไม่ได้ · ลองใหม่เมื่อเปิด" => {
                "Couldn’t load skills · Reopen to retry"
            }
            "ตั้งค่าโมเดล" => "Model settings",
            "เริ่มแชท" => "Start chat",
            "สร้างแชทใหม่" => "New chat",
            "ซ่อนแถบซ้าย" => "Hide sidebar",
            "กำลังย้ายแชท" => "Moving chat",
            "เอเจนต์ของแชทนี้ถูกลบแล้ว" => {
                "The agent of this chat is deleted"
            }
            "ไฟล์ของเอเจนต์ของแชทนี้ใช้ไม่ได้" => {
                "The files of this chat’s agent can’t be used"
            }
            "หยุดงานของเอเจนต์นี้ก่อนลบ" => {
                "Stop this agent’s work before deleting it"
            }
            "รอให้งานในแชทจบก่อนเลิกใช้เอเจนต์" => {
                "Wait for the chat to finish before releasing it from the agent"
            }
            "รอให้งานในแชทจบก่อนย้ายโปรเจกต์" => {
                "Wait for this chat to finish before moving it."
            }
            "วางที่นี่เพื่อปักหมุด" => "Drop here to pin",
            "วางที่นี่เพื่อเลิกปักหมุด" => "Drop here to unpin",
            "ปักหมุดไว้" => "Pinned",
            "ปักหมุดแชท" => "Pin chat",
            "เลิกปักหมุดแชท" => "Unpin chat",
            "ปักหมุดโปรเจกต์" => "Pin project",
            "เลิกปักหมุดโปรเจกต์" => "Unpin project",
            "ตัวเลือกโปรเจกต์" => "Project options",
            "เรียงแชทตาม" => "Sort chats by",
            "เรียงเอง" => "Manual order",
            "ล่าสุดก่อน" => "Most recent",
            "กรองตาม" => "Filter by",
            "พับทุกโปรเจกต์" => "Collapse all projects",
            "ขยายทุกโปรเจกต์" => "Expand all projects",
            "โปรเจกต์" => "Projects",
            "แชทในโฟลเดอร์ใหม่" => "New chat in folder",
            "แชทใหม่ในโปรเจกต์" => "New chat in project",
            "เอเจนต์" => "Agents",
            "รูปลักษณ์" => "Appearance",
            "อัตโนมัติ" => "Auto",
            "พร้อมกัน" => "Parallel",
            "ทีละคน" => "Sequential",
            "เลือกแชทที่ส่งข้อความได้ก่อน" => {
                "Select a writable chat first"
            }
            "นักวิเคราะห์" => "Analyst",
            "แยกเป้าหมาย ขอบเขต และข้อกำหนดทางธุรกิจ" => {
                "Define goals, scope and business requirements"
            }
            "หัวหน้าทีม" => "Lead",
            "วางลำดับงาน แบ่งหน้าที่ และสรุปผล" => {
                "Plan, delegate and summarize the results"
            }
            "ผู้ตรวจสอบ" => "Reviewer",
            "ตรวจความถูกต้อง ความเสี่ยง และกรณีพิเศษ" => {
                "Check correctness, risks and edge cases"
            }
            "นักพัฒนา" => "Developer",
            "เขียนโค้ด แก้บั๊ก และทดสอบการทำงาน" => {
                "Write code, fix bugs and run tests"
            }
            "นักวิจัย" => "Researcher",
            "รวบรวมข้อมูล เปรียบเทียบหลักฐาน และระบุที่มา" => {
                "Gather evidence, compare sources and cite findings"
            }
            "นักออกแบบ" => "Designer",
            "ออกแบบหน้าจอและลำดับการใช้งาน" => {
                "Design interfaces and user flows"
            }
            "ทีมพัฒนา" => "Development team",
            "วางแผน ลงมือเขียนโค้ด และตรวจผลงาน" => {
                "Plan, implement and review code"
            }
            "ทีมวางแผน" => "Planning team",
            "ค้นข้อมูล วิเคราะห์ และทบทวนข้อเสนอ" => {
                "Research, analyze and review proposals"
            }
            "จัดทีม" => "Create team",
            "แต่ละตัวมีคำสั่ง ความจำ และสิทธิ์ของตัวเอง" => {
                "Each has its own instructions, memory and permissions"
            }
            "ตัวหลัก" => "Main",
            "รับทุกเรื่องที่คุณไม่ได้ระบุชื่อ และเรียกเอเจนต์อื่นเมื่องานต้องใช้" => {
                "Takes everything you name no agent for, and calls others when the work needs them"
            }
            "เอเจนต์ของคุณ" => "Your agents",
            "สร้างเอเจนต์" => "Create agent",
            "แก้ไข" => "Edit",
            "เริ่มจาก" => "Start from",
            "เอเจนต์ตัวอื่น" => "Other agents",
            "ตัวละคร" => "Character",
            "กระต่าย" => "Rabbit",
            "แมว" => "Cat",
            "หมี" => "Bear",
            "จิ้งจอก" => "Fox",
            "สี" => "Color",
            "แดงอิฐ" => "Brick red",
            "ส้ม" => "Orange",
            "เขียว" => "Green",
            "เขียวอมฟ้า" => "Teal",
            "ฟ้า" => "Sky blue",
            "น้ำเงิน" => "Blue",
            "ม่วง" => "Violet",
            "เทา" => "Gray",
            "ชื่อ" => "Name",
            "หน้าที่" => "Job",
            "หนึ่งบรรทัด เอเจนต์ตัวอื่นอ่านบรรทัดนี้ก่อนส่งงานให้" => {
                "One line. Other agents read it before they hand over work."
            }
            "ใช้กับทุกแชทของเอเจนต์นี้" => {
                "Used in every chat with this agent"
            }
            "ให้ Waja ช่วยร่าง" => "Draft with Waja",
            "ส่งชื่อกับหน้าที่ไปให้โมเดลของคุณร่างคำสั่ง" => {
                "Sends the name and the job to your model, which drafts the instructions"
            }
            "กำลังร่าง" => "Drafting",
            "ร่างคำสั่งแล้ว" => "The instructions are drafted",
            "ร่างไม่ได้" => "Couldn’t draft",
            "โมเดลไม่ได้ส่งร่างมา ลองอีกครั้ง" => {
                "The model sent no draft. Try again."
            }
            "ต้องมีชื่อหรือหน้าที่ก่อน" => {
                "Enter a name or a job first"
            }
            "เอเจนต์ใหม่" => "New agent",
            "ต้องมีชื่อ" => "Enter a name",
            "มีเอเจนต์ชื่อนี้แล้ว" => "Another agent has this name",
            "ชื่อยาวได้ไม่เกิน 40 ตัวอักษร" => {
                "Names can have up to 40 characters"
            }
            "ชื่อใช้ @ หรืออักขระที่มองไม่เห็นไม่ได้" => {
                "Names can’t have @ or invisible characters"
            }
            "หน้าที่ยาวได้ไม่เกิน 200 ตัวอักษร" => {
                "Jobs can have up to 200 characters"
            }
            "หน้าที่ต้องอยู่ในบรรทัดเดียว" => {
                "Use a single line for the job"
            }
            "คำสั่งยาวเกิน 32 KB" => "Instructions can have up to 32 KB",
            "ทำอะไรได้บ้าง" => "What it can do",
            "ค่าหลัก" => "Default",
            "ตามค่าหลักของ Waja" => "The default of Waja",
            "เลือกไว้ให้เอเจนต์นี้" => "Chosen for this agent",
            "ทำงานด้วย" => "Works with",
            "โมเดลที่เลือกด้านล่าง" => "The model chosen below",
            "ใช้เมื่อหัวหน้าทีมส่งงานให้ และไม่ได้ใช้ทักษะกับแอปของ Waja แชทกับเอเจนต์นี้โดยตรงยังใช้โมเดลของ Waja" => {
                "For the work that a team leader hands to it, without the skills and apps of Waja. A chat with the agent itself still uses the model of Waja."
            }
            "ยังไม่ได้เปิดให้เอเจนต์ใช้ Claude Code บันทึกเอเจนต์นี้ แล้วเปิดใน ตั้งค่า → ผู้ให้บริการ" => {
                "Agents may not work with Claude Code yet. Save this agent, then switch it on in Settings → Providers."
            }
            "ทักษะ" => "Skills",
            "เพิ่มทักษะ" => "Add skill",
            "เอาออก" => "Remove",
            "กำลังโหลดทักษะ" => "Loading skills",
            "แก้ไฟล์และรันคำสั่ง" => "Edit files and run commands",
            "เมื่อคุณเลือกอนุญาตทุกคำสั่ง ตัวนี้รันได้ทุกอย่างที่บัญชีของคุณทำได้" => {
                "When you allow every command, it can run anything that your account can."
            }
            "ความจำของตัวเอง" => "Its own memory",
            "จำข้ามแชท ข้อที่จดเองรอคุณยืนยันก่อน" => {
                "Kept across chats. What it notes itself waits for you."
            }
            "การอนุมัติ" => "Approval",
            "ตามโหมดของแชท หรือเข้มกว่าได้" => {
                "As the mode of the chat, or stricter"
            }
            "ตามแชท" => "As the chat",
            "แก้ไฟล์ได้ ถามเรื่องอื่น" => "Accept edits",
            "ถามก่อนแก้" => "Asks before edits",
            "วางแผนอย่างเดียว" => "Plans only",
            "ค่าในช่องนี้บังคับจริงใน Core สิ่งที่ปิดไว้ โมเดลจะไม่เห็นและเรียกใช้ไม่ได้" => {
                "Waja enforces these itself. What is off, the model neither sees nor can call."
            }
            "ต้องใส่แค่ชื่อ ที่เหลือแก้ทีหลังได้" => {
                "Only a name is needed. You can change the rest later."
            }
            "เมื่อบันทึก Waja จะเขียนไฟล์ใหม่ตามที่เห็นในหน้านี้" => {
                "When you save, Waja writes the file anew with what you see here."
            }
            "อ่านไฟล์ของเอเจนต์นี้ไม่ได้ จึงบันทึกทับไม่ได้" => {
                "The files of this agent can’t be read, so nothing can be saved over them."
            }
            "มีการแก้เอเจนต์นี้จากที่อื่น" => {
                "This agent was changed somewhere else"
            }
            "อ่านค่าล่าสุด" => "Load the latest",
            "ช่องที่คุณแก้ไว้ยังเป็นของคุณ ช่องอื่นเป็นค่าล่าสุดแล้ว" => {
                "What you changed is still yours. Everything else is up to date."
            }
            "บันทึกเอเจนต์แล้ว" => "Agent saved",
            "ตัวเลือกเอเจนต์" => "Agent options",
            "ทำสำเนา" => "Duplicate",
            "ซ่อน" => "Hide",
            "แสดง" => "Show",
            "คืนค่าเดิม" => "Reset",
            "ซ่อนอยู่" => "Hidden",
            "ตั้งไว้แบบนี้" => "How it is set up",
            "ยังไม่ได้เขียน" => "Not written yet",
            "ไม่มีทักษะ" => "No skills",
            "แก้ไฟล์และรันคำสั่งได้" => "Can edit files and run commands",
            "ค่าหลักของ Waja" => "The default of Waja",
            "ความจำ" => "Memory",
            "ยังไม่มี" => "Nothing yet",
            "กำลังโหลดความจำ" => "Loading memory",
            "เอเจนต์นี้ไม่อ่านและไม่จดความจำ เปิดได้เมื่อกดแก้ไข" => {
                "This agent neither reads nor writes memory. Turn it on under Edit."
            }
            "ยังไม่มีข้อที่จำไว้ ข้อที่เอเจนต์จดเองจะรอคุณยืนยันที่นี่" => {
                "Nothing is remembered yet. What the agent notes itself waits for you here."
            }
            "รอคุณยืนยัน" => "Waiting for you",
            "จำไว้แล้ว" => "Remembered",
            "จำไว้" => "Keep",
            "ไม่จำ" => "Don’t keep",
            "ลืม" => "Forget",
            "มาแทนข้อที่จำไว้" => "Replaces what it remembers",
            "มีข้อใหม่รออยู่" => "A new one is waiting",
            "เพิ่มสิ่งที่ให้จำ" => "Add something to remember",
            "เพิ่มข้อนี้" => "Add",
            "งานล่าสุด" => "Recent chats",
            "ยังไม่มีแชท" => "No chats yet",
            "คำสั่งและความจำถูกลบถาวร" => {
                "Its instructions and memory are deleted for good"
            }
            "แชทที่เปิดอยู่จะถูกปิด รวมถึงสิ่งที่ยังรันในเทอร์มินัลของแชทนั้น" => {
                "Its open chats are closed, with whatever still runs in their terminals"
            }
            "กำลังนับแชทและงานตามเวลา" => {
                "Counting its chats and schedules"
            }
            "ลบเอเจนต์" => "Delete agent",
            "สิ่งที่คุณแก้ไว้จะหายไป และเอเจนต์กลับเป็นอย่างที่มากับ Waja" => {
                "Your changes are lost, and the agent is again as it came with Waja"
            }
            "ความจำยังอยู่" => "Its memory stays",
            "ทิ้งสิ่งที่แก้ไว้ไหม" => "Discard your changes?",
            "สิ่งที่พิมพ์และเลือกไว้ในฟอร์มของเอเจนต์จะหายไป" => {
                "What you typed and chose in the form of the agent will be lost."
            }
            "ทิ้ง" => "Discard",
            "แก้ต่อ" => "Keep editing",
            "แทนที่คำสั่งที่มีอยู่ไหม" => "Replace the instructions?",
            "ร่างจาก Waja จะมาแทนคำสั่งในช่องนี้" => {
                "The draft from Waja will take their place."
            }
            "แทนที่หน้าที่และคำสั่งที่มีอยู่ไหม" => {
                "Replace the job and the instructions?"
            }
            "ค่าของเอเจนต์ที่เลือกจะมาแทนสิ่งที่พิมพ์ไว้ ชื่อยังอยู่" => {
                "Those of the agent you chose will take the place of what you typed. The name stays."
            }
            "แทนที่" => "Replace",
            "ทุกทักษะ" => "All skills",
            "กำลังโหลดเอเจนต์" => "Loading agents",
            "ซ่อนเอเจนต์ไว้ทั้งหมด" => "All agents are hidden",
            "ที่ซ่อนไว้" => "Hidden",
            "คุยต่อกับ Waja" => "Continue with Waja",
            "Waja อาจทำได้มากกว่าเอเจนต์ตัวเดิม งานตามเวลาของแชทนี้จะถูกลบ" => {
                "Waja may be able to do more than the former agent. The schedules of this chat will be deleted."
            }
            "Waja อาจทำได้มากกว่าเอเจนต์ตัวเดิม" => {
                "Waja may be able to do more than the former agent."
            }
            "ข้อนี้เปลี่ยนไปแล้ว อ่านใหม่ก่อนเลือก" => {
                "This note has changed. Read it again before you choose."
            }
            "เอเจนต์นี้ตั้งไว้เข้มกว่า" => {
                "This agent is set stricter"
            }
            "ทีม" => "Teams",
            "ลดจำนวนเอเจนต์" => "Decrease agent count",
            "เพิ่มจำนวนเอเจนต์" => "Increase agent count",
            "แยกเมื่อทำได้" => "Auto",
            "บังคับแยก" => "Required",
            "ใช้ร่วมกัน" => "Shared",
            "หัวหน้าทีมแบ่งงานตามความซับซ้อน ใช้บทบาทเดิมได้หลายตัว" => {
                "The lead assigns work by complexity and can reuse roles."
            }
            "เริ่มหนึ่งงานต่อบทบาทที่เลือก แล้วมอบหมายงานเพิ่มได้" => {
                "Start one task per role and allow further delegation."
            }
            "เริ่มตามลำดับที่เลือก ทำงานครั้งละหนึ่งตัวทุกชั้น" => {
                "Run one agent at a time across all levels in the selected order."
            }
            "แต่ละตัวได้สำเนาของโปรเจกต์ รวมงานที่ยังไม่ commit หัวหน้าทีมตรวจแล้วนำเข้าโปรเจกต์ ถ้าทำสำเนาไม่ได้จะใช้โฟลเดอร์เดียวกันทีละตัว" => {
                "Each agent gets a copy of the project, uncommitted work included. The lead reviews the changes and lands them. Without copies, agents take turns in one folder."
            }
            "แต่ละตัวต้องได้สำเนาของตัวเอง ไม่จำเป็นต้องมี Git ถ้าทำสำเนาไม่ได้จะไม่เริ่มงาน" => {
                "Each agent must get its own copy, with or without Git. Otherwise the team does not start."
            }
            "ทุกตัวใช้โฟลเดอร์เดียวกัน งานที่ทำพร้อมกันอาจแก้ไฟล์ทับกัน" => {
                "Agents share one folder. Concurrent edits may overwrite files."
            }
            "การแบ่งงาน" => "Strategy",
            "ทำงานพร้อมกันสูงสุด" => "Max concurrent agents",
            "ความลึกของ Sub-Agent" => "Sub-agent depth",
            "งบงานรวมทุกชั้นต่อข้อความ" => {
                "Task budget across all levels per message"
            }
            "เลือกบทบาทสำหรับข้อความถัดไป หัวหน้าทีมจะรวบรวมผลให้" => {
                "Choose roles for the next message. The lead combines their results."
            }
            "กลับไปเลือกทีม" => "Back to teams",
            "ตรวจข้อความก่อนกดส่ง" => "Review your message before sending",
            "ใช้ทีมนี้" => "Use team",
            "ตรวจโค้ด" => "Code review",
            "ตรวจโค้ด ระบุจุดผิดพลาด พร้อมวิธีแก้" => {
                "Review the code and suggest fixes for any issues"
            }
            "วางแผนทดสอบ" => "Test plan",
            "เขียนกรณีทดสอบและผลลัพธ์ที่คาดหวัง" => {
                "Write test cases and expected results"
            }
            "สำรวจโปรเจกต์" => "Explore project",
            "สรุปโครงสร้างโฟลเดอร์และหน้าที่ของแต่ละส่วน" => {
                "Summarize the folders and what each one does"
            }
            "ออกแบบหน้าจอ" => "Interface design",
            "ออกแบบลำดับหน้าจอและอธิบายการใช้งาน" => {
                "Design a screen flow and explain how it works"
            }
            "สรุปเอกสาร" => "Summarize documents",
            "สรุปประเด็นสำคัญและรายการที่ต้องทำต่อ" => {
                "Summarize the key points and next steps"
            }
            "วิเคราะห์ข้อมูล" => "Analyze data",
            "เปรียบเทียบข้อมูลในตารางและสรุปแนวโน้ม" => {
                "Compare the table data and summarize trends"
            }
            "แปลภาษา" => "Translate",
            "แปลเป็นภาษาไทยโดยรักษาความหมายเดิม" => {
                "Translate into Thai while preserving the meaning"
            }
            "ร่างอีเมล" => "Draft email",
            "ร่างอีเมลภาษาไทยให้สุภาพและกระชับ" => {
                "Draft a concise and polite email in Thai"
            }
            "เปิดแชทเพื่อเลือกคำตอบ" => {
                "Open a chat to answer its question."
            }
            "เลือกแล้ว" => "Selected",
            "คำตอบของคุณ" => "Your answer",
            "พิมพ์คำตอบของคุณ…" => "Type your answer…",
            "ย่อบริบท" => "Compact Context",
            "ย่อบริบทแล้ว" => "Context compacted",
            "บริบทยังสั้นอยู่ จึงไม่ได้ย่อ" => {
                "Context is already short. Nothing was changed."
            }
            "ย่ออัตโนมัติเมื่อถึง" => "Auto-compact at",
            "ลดเกณฑ์การย่อบริบท" => "Decrease compaction threshold",
            "เพิ่มเกณฑ์การย่อบริบท" => "Increase compaction threshold",
            "สรุปแชทนี้โดยเก็บข้อความเดิมไว้" => {
                "Summarize this chat and keep the original messages"
            }
            "รอให้จบงานก่อนย่อบริบท" => "Wait for this turn to finish",
            "ใช้เมื่อแชทมีคำตอบแล้ว" => "Available after a reply",
            "ย่อแล้ว" => "Compacted",
            "กำลังย่อบริบท" => "Compacting context",
            "อาจใช้เวลาสักครู่" => "This can take a few minutes",
            "ย่อบริบทอัตโนมัติแล้ว" => "Context automatically compacted",
            "รวมแชทตามโปรเจกต์" => "Group chats by project",
            "เรียงแชทตามเวลาล่าสุด" => "Show recent chats",
            "โปรเจกต์เริ่มต้น" => "Default Project",
            "แนะนำ" => "Recommended",
            "เลือกธีมและพื้นหลังสำหรับหน้าต่างนี้" => {
                "Choose a theme and background for this window."
            }
            "มืด" => "Dark",
            "สว่าง" => "Light",
            "ตามระบบ" => "System",
            "แสดงลายพื้นหลัง" => "Show pattern",
            "ซ่อนลายพื้นหลัง" => "Hide pattern",
            "กลับไปแชท" => "Back to chat",
            "กำลังรอเชลล์" => "Waiting for shell",
            "ย้ายไปที่พื้นหลัง" => "Move to background",
            "กำลังรอเอเจนต์ย่อย" => "Waiting for subagents",
            "กำลังใช้เครื่องมือ" => "Using tools",
            "ดู workflow" => "View workflow",
            "ทำงานเบื้องหลัง" => "Run in background",
            "กำลังถอดเสียง…" => "Transcribing…",
            "กำลังฟัง · พูดจบแล้วส่งอัตโนมัติ" => {
                "Listening · Sends when you finish"
            }
            "กำลังเปิดไมค์…" => "Starting microphone…",
            "เสียงพูด" => "Voice input",
            "ตรวจข้อความ" => "Review transcript",
            "ข้อความที่ถอดเสียง" => "Transcript",
            "ทิ้งข้อความ" => "Discard",
            "ยังไม่ได้ส่ง · ตรวจข้อความและแชทปลายทาง" => {
                "Not sent · Check the transcript and destination"
            }
            "กลับไปตรวจการตั้งค่าหรือคำขออนุญาตก่อน ข้อความนี้จะยังอยู่" => {
                "Check setup or pending approvals. Your transcript will stay here."
            }
            "เริ่มพูด" => "Speak",
            "เลือก " => "Use ",
            "คำใบ้" => "Word hints",
            "บันทึกคำใบ้" => "Save hints",
            "แตะครั้งเดียวแล้วพูด จบแล้วส่งอัตโนมัติ กด Esc ระหว่างฟังเพื่อยกเลิก" => {
                "Tap once and speak. Waja sends when you finish. Press Esc to cancel."
            }
            "โมเดลถอดเสียง" => "Speech model",
            "กำลังตรวจสอบหรือดาวน์โหลดโมเดล…" => {
                "Checking or downloading the model…"
            }
            "หยุดเมื่อเงียบ" => "Silence delay",
            "ลด" => "Less",
            "เพิ่ม" => "More",
            "เปลี่ยนปุ่มพูด" => "Shortcut",
            "ปุ่มลัดนี้ใช้ไม่ได้ ลองเปลี่ยนปุ่มหรือกดเริ่มพูด" => {
                "Shortcut unavailable. Change it or use the mic button."
            }
            "อ่านคำตอบ" => "Read replies",
            "เปิดอยู่" => "On",
            "ปิดอยู่" => "Off",
            "ช้าลง" => "Slower",
            "เร็วขึ้น" => "Faster",
            "หนึ่งคู่ต่อบรรทัด เช่น ชีต = Google Sheets" => {
                "One per line, e.g. ชีต = Google Sheets"
            }
            "กลับ" => "Back",
            "ถอดเสียงบนเครื่อง ไม่บันทึกเสียง ไมค์ทำงานเฉพาะตอนฟัง" => {
                "Transcribed locally. Audio is never saved. The mic is active only while listening."
            }
            "เปิดการตั้งค่าไมโครโฟน" => "Open microphone settings",
            "แก้แล้ว" => "Fixed",
            "ผ่าน" => "Passed",
            "ไม่ผ่าน" => "Rejected",
            "ตรวจไม่ได้" => "Unverified",
            "กำลังเตรียมงาน" => "Preparing",
            "ทำสำเนาทำงานแล้ว" => "Working copy ready",
            "กำลังประมวลผล" => "Processing",
            "รอผลจากลูกทีม" => "Waiting for sub-agents",
            "รอคิวทำงานต่อ" => "Waiting to resume",
            "รอเชื่อมต่อ API อีกครั้ง" => "Retrying API connection",
            "กำลังตรวจผลคำนวณ" => "Checking calculation",
            "กำลังตรวจคำตอบด้วยโมเดล" => "Reviewing answer",
            "ผ่านการตรวจคำตอบ" => "Answer verified",
            "คำตอบยังไม่ผ่านหลังแก้ไข" => "Revised answer rejected",
            "ตรวจยืนยันคำตอบไม่ได้" => "Couldn’t verify answer",
            "ตรวจสำเนาทำงาน" => "Checking working copy",
            "บันทึกการตั้งค่าเสียงไม่ได้" => {
                "Couldn’t save voice settings"
            }
            "เพิ่มเสียงกันยาใน System Settings › Accessibility › Read & Speak แล้วเปิดเสียงอ่านอีกครั้ง" => {
                "Install Kanya in System Settings › Accessibility › Read & Speak, then enable voice replies again."
            }
            "เสียงขาดหาย เลยไม่ได้ส่งข้อความ ลองพูดอีกครั้ง" => {
                "Audio dropped out. Nothing was sent. Please try speaking again."
            }
            "เปิดไมค์ไม่ได้ ตรวจไมค์และสิทธิ์ของ Waja ในการตั้งค่าระบบ" => {
                "Check your microphone and Waja’s access in System Settings."
            }
            "ไม่ได้ยินเสียงพูด ลองพูดใกล้ไมค์ขึ้นหรือเลือกไมค์ตัวอื่น" => {
                "No speech detected. Speak closer to the microphone or choose another one."
            }
            "ถ้า macOS ถาม ให้กดอนุญาตไมค์ก่อน แล้วค่อยพูด" => {
                "If macOS asks, allow the microphone. Speak after that"
            }
            "ไมค์ไม่มีเสียงเข้าเลย เลือกไมค์ตัวอื่นหรือตรวจสิทธิ์ของ Waja" => {
                "No sound from the microphone. Choose another one or check Waja’s access."
            }
            "ถอดเสียงไม่ได้ ลองอีกครั้งหรือตรวจไฟล์โมเดล" => {
                "Transcription failed. Try again or check the model files."
            }
            "เปิดโฟลเดอร์โมเดลไม่ได้ ตรวจพื้นที่ว่างและสิทธิ์เข้าถึง" => {
                "Check available space and access to the model folder."
            }
            "ไฟล์โมเดลไม่ผ่านการตรวจสอบและถูกลบแล้ว กดดาวน์โหลดอีกครั้ง" => {
                "The model file failed verification and was removed. Click Download to try again."
            }
            "ดาวน์โหลดไม่สำเร็จ ตรวจสอบการเชื่อมต่อแล้วกดดาวน์โหลดเพื่อทำต่อ" => {
                "Download interrupted. Check your connection and click Download to resume."
            }
            _ => label,
        }
    }
    pub fn permission_modes(self, active: &str, future: &str) -> String {
        if !self.english() {
            words::permission_modes(active, future)
        } else if active == future {
            format!("This task and new messages use {active}")
        } else {
            format!("This task uses {active} · New messages use {future}")
        }
    }

    pub fn works(self, count: usize) -> String {
        if !self.english() {
            words::works(count)
        } else {
            format!("{count} active")
        }
    }
    pub fn one_of(self, count: usize) -> String {
        if !self.english() {
            words::one_of(count)
        } else {
            format!("1 of {count}")
        }
    }
    pub fn skills(self, count: usize) -> String {
        if !self.english() {
            words::skills(count)
        } else if count == 1 {
            "1 skill".into()
        } else {
            format!("{count} skills")
        }
    }
    /// How many agents have an app.
    pub fn use_it(self, count: usize) -> String {
        match (self.english(), count) {
            (false, _) => words::use_it(count),
            (true, 1) => "1 agent".into(),
            (true, _) => format!("{count} agents"),
        }
    }
    pub fn app_is_connected(self, name: &str) -> String {
        if !self.english() {
            words::app_is_connected(name)
        } else {
            format!("{name} is connected")
        }
    }
    pub fn changes_nothing(self, name: &str) -> String {
        if !self.english() {
            words::changes_nothing(name)
        } else {
            format!("Changes nothing in {name}")
        }
    }
    pub fn guide_of(self, name: &str) -> String {
        if !self.english() {
            words::guide_of(name)
        } else {
            format!("{name} documentation")
        }
    }
    pub fn disconnects_app(self, name: &str) -> String {
        if !self.english() {
            words::disconnects_app(name)
        } else {
            format!("Disconnect {name}?")
        }
    }
    pub fn app_is_used_by(self, names: &str) -> String {
        if !self.english() {
            words::app_is_used_by(names)
        } else {
            format!("Agents using it: {names}")
        }
    }
    /// The word on a button that adds something. The same word stands for more of something elsewhere.
    pub fn add(self) -> &'static str {
        if self.english() { "Add" } else { "เพิ่ม" }
    }
    pub fn is_added(self, name: &str) -> String {
        if !self.english() {
            words::is_added(name)
        } else {
            format!("{name} is added")
        }
    }
    pub fn has_newer(self, version: &str) -> String {
        if !self.english() {
            words::has_newer(version)
        } else {
            format!("Newer version {version}")
        }
    }
    /// `ปิด` closes a window for the most part, and has other words where it ends Waja or switches a tool off.
    pub fn quit_now(self) -> &'static str {
        if self.english() { "Quit" } else { words::QUIT_NOW }
    }
    pub fn level(self, level: Level) -> &'static str {
        match (self.english(), level) {
            (false, Level::Allow) => "อนุญาต",
            (false, Level::Ask) => "ถามก่อน",
            (false, Level::Off) => "ปิด",
            (true, Level::Allow) => "Allow",
            (true, Level::Ask) => "Ask first",
            (true, Level::Off) => "Off",
        }
    }
    /// How many skills an agent brings, and the names of the apps it needs.
    pub fn brings(self, skills: usize, apps: &[String]) -> String {
        let needs = match (self.english(), apps) {
            (false, _) => words::needs_apps(apps),
            (true, []) => "Needs no app".into(),
            (true, _) => format!("Needs {}", words::joined(apps, " and ")),
        };
        if skills == 0 {
            needs
        } else {
            format!("{} · {needs}", self.skills(skills))
        }
    }
    pub fn version_of(self, version: &str) -> String {
        if !self.english() {
            words::version_of(version)
        } else {
            format!("Version {version}")
        }
    }
    pub fn has_scripts(self, count: usize) -> String {
        match (self.english(), count) {
            (false, _) => words::has_scripts(count),
            (true, 1) => "1 script. Read it before you add it".into(),
            (true, _) => format!("{count} scripts. Read them before you add them"),
        }
    }
    pub fn deletes_skill(self, name: &str) -> String {
        if !self.english() {
            words::deletes_skill(name)
        } else {
            format!("Delete the skill {name}?")
        }
    }
    pub fn copy_is_at(self, folder: &str) -> String {
        if !self.english() {
            words::copy_is_at(folder)
        } else {
            format!("A copy is kept in {folder}")
        }
    }
    pub fn not_refreshed(self, why: &str) -> String {
        if !self.english() {
            words::not_refreshed(why)
        } else {
            format!("Couldn’t read the latest tools from the app: {why}")
        }
    }
    /// So many of all there are.
    pub fn some_of(self, some: usize, all: usize) -> String {
        if self.english() {
            format!("{some} of {all}")
        } else {
            format!("{some} จาก {all}")
        }
    }
    /// That a file with this name cannot be used.
    pub fn cannot_use(self, file: &str) -> String {
        if self.english() {
            format!("{file} can’t be used")
        } else {
            format!("{file} ใช้ไม่ได้")
        }
    }
    /// The heading over the form of an agent with this name.
    pub fn edits(self, name: &str) -> String {
        format!("{} {name}", self.text("แก้ไข"))
    }
    /// That an agent with this name is not there any more.
    pub fn is_gone(self, name: &str) -> String {
        if self.english() {
            format!("{name} was deleted")
        } else {
            format!("{name} ถูกลบแล้ว")
        }
    }
    pub fn deletes_room(self, name: &str) -> String {
        if self.english() {
            format!("Delete the room {name}?")
        } else {
            format!("ลบห้อง {name}?")
        }
    }
    /// The word on a button that deletes what stands beside it.
    pub fn deletes(self) -> &'static str {
        if self.english() { "Delete" } else { "ลบ" }
    }
    pub fn clears_room(self, name: &str) -> String {
        if self.english() {
            format!("Delete the history of {name}?")
        } else {
            format!("ลบประวัติของห้อง {name}?")
        }
    }
    /// How many threads go with what was said in a room.
    pub fn threads_of_room_go(self, many: usize) -> String {
        match (self.english(), many) {
            (true, 1) => "1 thread of the room is deleted too".into(),
            (true, many) => format!("{many} threads of the room are deleted too"),
            (false, many) => format!("เธรดของห้อง {many} เธรดถูกลบด้วย"),
        }
    }
    /// How many agents of a room keep a summary by now.
    pub fn compacted(self, done: u64, all: u64) -> String {
        match self.english() {
            true => format!("{done} of {all} done"),
            false => format!("เสร็จ {done} จาก {all}"),
        }
    }
    /// Why the rooms are not in the list.
    pub fn no_rooms(self, why: &str) -> String {
        if self.english() {
            format!("Rooms could not be loaded: {why}")
        } else {
            format!("โหลดห้องไม่ได้: {why}")
        }
    }
    /// How many agents are in a room.
    pub fn agents_there(self, count: usize) -> String {
        match (self.english(), count) {
            (true, 1) => "1 agent".into(),
            (true, n) => format!("{n} agents"),
            (false, n) => format!("เอเจนต์ {n} ตัว"),
        }
    }
    /// The way to a room.
    pub fn to_room(self, name: &str) -> String {
        match self.english() {
            true => format!("Go to room {name}"),
            false => format!("ไปที่ห้อง {name}"),
        }
    }
    /// How many rooms an agent is in that is about to be deleted.
    pub fn leaves_rooms(self, many: u64) -> String {
        match (self.english(), many) {
            (true, 1) => "It is in 1 room and will be taken out of it".into(),
            (true, many) => format!("It is in {many} rooms and will be taken out of them"),
            (false, many) => format!("อยู่ใน {many} ห้อง จะถูกเอาออก"),
        }
    }
    /// How many threads go with a chat that is deleted.
    pub fn threads_go(self, many: usize) -> String {
        match (self.english(), many) {
            (true, 1) => "Its thread is deleted too".into(),
            (true, many) => format!("Its {many} threads are deleted too"),
            (false, many) => format!("เธรด {many} รายการของแชทนี้ถูกลบด้วย"),
        }
    }
    /// The rooms in which somebody else has to answer before an agent can go.
    pub fn needs_another_lead(self, rooms: &str) -> String {
        match self.english() {
            true => format!("Choose who else answers in {rooms} first"),
            false => format!("เลือกคนตอบแทนในห้อง {rooms} ก่อน"),
        }
    }
    pub fn changes_room(self, name: &str) -> String {
        match self.english() {
            true => format!("Settings of room {name}"),
            false => format!("ตั้งค่าห้อง {name}"),
        }
    }
    /// A number that can be chosen, and whether it is the one that counts by itself.
    pub fn or_usual(self, number: u64, usual: u64) -> String {
        match (number == usual, self.english()) {
            (false, _) => number.to_string(),
            (true, true) => format!("{number} (default)"),
            (true, false) => format!("{number} (ค่าเริ่มต้น)"),
        }
    }
    /// That an agent has ended without an answer to another one.
    pub fn has_not_answered(self, name: &str) -> String {
        match self.english() {
            true => format!("{name} has not answered"),
            false => format!("{name} ไม่ได้ตอบ"),
        }
    }
    pub fn takes_folder_out(self, name: &str) -> String {
        match self.english() {
            true => format!("Remove the folder {name}"),
            false => format!("นำโฟลเดอร์ {name} ออก"),
        }
    }
    /// That an agent answers when nobody is called.
    pub fn lets_lead(self, name: &str) -> String {
        match self.english() {
            true => format!("Make {name} the lead"),
            false => format!("ให้ {name} เป็นตัวหลัก"),
        }
    }
    pub fn takes_out(self, name: &str) -> String {
        match self.english() {
            true => format!("Remove {name} from the room"),
            false => format!("นำ {name} ออกจากห้อง"),
        }
    }
    /// The way into a thread, and how that stands.
    pub fn opens_thread(self, title: &str, state: &str) -> String {
        match self.english() {
            true => format!("Open thread {title} {state}"),
            false => format!("เปิดเธรด {title} {state}"),
        }
    }
    pub fn thread_stands(self, title: &str, state: &str) -> String {
        match self.english() {
            true => format!("Thread {title} {state}"),
            false => format!("เธรด {title} {state}"),
        }
    }
    /// Who has given a thread its task.
    pub fn task_from(self, name: &str) -> String {
        match self.english() {
            true => format!("Task from @{name}"),
            false => format!("โจทย์ที่ได้รับจาก @{name}"),
        }
    }
    /// Who gets a message to a room, and how many others.
    pub fn goes_to(self, name: &str, others: usize) -> String {
        match (self.english(), others) {
            (true, 0) => format!("To {name}"),
            (true, n) => format!("To {name} and {n} more"),
            (false, 0) => format!("ถึง {name}"),
            (false, n) => format!("ถึง {name} และอีก {n}"),
        }
    }
    /// Whom a message that comes by itself calls.
    pub fn to_these(self, names: &[String]) -> String {
        let names: Vec<String> = names.iter().map(|name| format!("@{name}")).collect();
        let to = if self.english() { "To" } else { "ถึง" };
        format!("{to} {}", names.join(" "))
    }
    pub fn goes_to_lead(self, name: &str) -> String {
        if self.english() {
            format!("{name} gets it unless you choose somebody")
        } else {
            format!("ไม่เลือกใคร {name} เป็นคนรับ")
        }
    }
    pub fn answers_first(self, name: &str) -> String {
        if self.english() {
            format!("{name} answers unless you call somebody with @")
        } else {
            format!("{name} ตอบเมื่อคุณไม่ได้เรียกใครด้วย @")
        }
    }
    pub fn is_working(self, name: &str) -> String {
        if self.english() {
            format!("{name} is working")
        } else {
            format!("{name} กำลังทำ")
        }
    }
    /// That an agent waits until another one is done with the files of the room.
    pub fn waits_for_files(self, name: &str) -> String {
        if self.english() {
            format!("Waiting for {name} to finish with the files")
        } else {
            format!("รอ {name} ทำไฟล์เสร็จ")
        }
    }
    /// That an agent waits for the user, and how many others wait behind it.
    pub fn waits_in_front(self, others: u64) -> String {
        match (self.english(), others) {
            (_, 0) => self.text(words::NEEDS_YOU).into(),
            (true, 1) => "Needs your answer. 1 more waits behind it.".into(),
            (true, n) => format!("Needs your answer. {n} more wait behind it."),
            (false, n) => format!("รอคุณตอบ มีอีก {n} ตัวรออยู่ข้างหลัง"),
        }
    }
    pub fn failed_because(self, why: &str) -> String {
        format!("{}: {why}", self.text(words::FAILED))
    }
    pub fn deletes_agent(self, name: &str) -> String {
        if self.english() {
            format!("Delete {name}?")
        } else {
            format!("ลบ {name}?")
        }
    }
    pub fn resets_agent(self, name: &str) -> String {
        if self.english() {
            format!("Reset {name}?")
        } else {
            format!("คืนค่าเดิมของ {name}?")
        }
    }
    /// What becomes of so many chats when their agent is deleted.
    pub fn chats_stay(self, count: u64) -> String {
        match (self.english(), count) {
            (true, 1) => "1 chat can still be read, but not continued until you choose to continue it with Waja".into(),
            (true, _) => format!(
                "{count} chats can still be read, but not continued until you choose to continue them with Waja"
            ),
            (false, _) => format!("แชท {count} ใบยังอ่านได้ แต่คุยต่อไม่ได้จนกว่าคุณเลือกคุยต่อกับ Waja"),
        }
    }
    pub fn schedules_go(self, count: u64) -> String {
        match (self.english(), count) {
            (true, 1) => "1 scheduled task is deleted".into(),
            (true, _) => format!("{count} scheduled tasks are deleted"),
            (false, _) => format!("งานตามเวลา {count} งานถูกลบ"),
        }
    }
    /// How much an agent remembers.
    pub fn kept_notes(self, count: usize) -> String {
        match (self.english(), count) {
            (true, 1) => "1 note".into(),
            (true, _) => format!("{count} notes"),
            (false, _) => format!("จำไว้ {count} ข้อ"),
        }
    }
    pub fn waiting_notes(self, count: u64) -> String {
        if self.english() {
            format!("{count} waiting")
        } else {
            format!("รอยืนยัน {count}")
        }
    }
    /// What stands before and after the folder of an agent. That of one that is still as it came with Waja
    /// is not there yet.
    pub fn kept_in(self, as_it_came: bool) -> (&'static str, &'static str) {
        match (self.english(), as_it_came) {
            (true, false) => ("Kept in ", ". Edit it in Terminal or keep it in Git."),
            (true, true) => ("Comes with Waja. Once you change it, it is kept in ", "."),
            (false, false) => ("เก็บที่ ", " แก้ในเทอร์มินัลหรือเก็บใน Git ได้"),
            (false, true) => ("มากับ Waja เมื่อคุณแก้ไข ไฟล์จะเก็บที่ ", ""),
        }
    }
    pub fn needs_approval(self, count: usize) -> String {
        if !self.english() {
            words::needs_approval(count)
        } else {
            format!("{count} awaiting approval")
        }
    }
    pub fn wait_for_you(self, count: u64) -> String {
        match (self.english(), count) {
            (false, _) => words::wait_for_you(count),
            (true, 1) => "1 request waits for you".into(),
            (true, _) => format!("{count} requests wait for you"),
        }
    }
    pub fn are_done(self, count: u64) -> String {
        match (self.english(), count) {
            (false, _) => words::are_done(count),
            (true, 1) => "1 task is done".into(),
            (true, _) => format!("{count} tasks are done"),
        }
    }
    pub fn waits(self, count: usize) -> String {
        if !self.english() {
            words::waits(count)
        } else {
            format!("{count} waiting")
        }
    }
    pub fn answered(self, name: &str) -> String {
        if !self.english() {
            words::answered(name)
        } else {
            format!("Selected {name}")
        }
    }
    pub fn more(self, count: usize) -> String {
        if !self.english() {
            words::more(count)
        } else {
            format!("{count} more")
        }
    }
    pub fn needs(self, count: usize) -> String {
        if !self.english() {
            words::needs(count)
        } else {
            format!("Needs attention ({count})")
        }
    }
    pub fn waits_means(self, count: usize) -> String {
        if !self.english() {
            words::waits_means(count)
        } else {
            format!("{count} pending, oldest first. Respond here or in chat.")
        }
    }
    pub fn sign_in_to(self, title: &str) -> String {
        if self.english() {
            format!("Sign in with {title}")
        } else {
            format!("ล็อกอินด้วย {title}")
        }
    }
    /// How much of a plan is left, in percent.
    pub fn left(self, percent: u64) -> String {
        if self.english() {
            format!("{percent}% left")
        } else {
            format!("เหลือ {percent}%")
        }
    }
    /// A stretch of time that a plan allows so much in, as `waja` calls it.
    pub fn window_of(self, name: &str, minutes: Option<u64>) -> String {
        let en = self.english();
        let known = match name {
            "five_hour" => Some(("5 hours", "5 ชั่วโมง")),
            "week" => Some(("Week", "สัปดาห์")),
            "month" => Some(("Month", "เดือน")),
            _ => None,
        };
        match (known, minutes) {
            (Some((english, thai)), _) => (if en { english } else { thai }).to_owned(),
            (None, Some(minutes)) => self.span(minutes as i64 * 60),
            (None, None) => (if en { "Limit" } else { "ขีดจำกัด" }).to_owned(),
        }
    }
    /// So long, in the largest unit that says enough of it.
    fn span(self, seconds: i64) -> String {
        let en = self.english();
        let of = |count: i64, one: &str, some: &str, thai: &str| match (en, count) {
            (true, 1) => format!("1 {one}"),
            (true, _) => format!("{count} {some}"),
            (false, _) => format!("{count} {thai}"),
        };
        let minutes = seconds / 60;
        let (days, hours) = (minutes / (24 * 60), minutes / 60);
        if days >= 2 {
            of(days, "day", "days", "วัน")
        } else if hours >= 1 {
            let hours = of(hours, "hour", "hours", "ชม.");
            match minutes % 60 {
                0 => hours,
                rest => format!("{hours} {}", of(rest, "min", "min", "นาที")),
            }
        } else {
            of(minutes.max(1), "minute", "minutes", "นาที")
        }
    }
    /// When a stretch of a plan begins anew, so many seconds from now.
    pub fn resets_in(self, seconds: i64) -> String {
        match (self.english(), seconds > 0) {
            (true, true) => format!("Resets in {}", self.span(seconds)),
            (true, false) => "Reset since, refresh".into(),
            (false, true) => format!("รีเซ็ตในอีก {}", self.span(seconds)),
            (false, false) => "รีเซ็ตแล้ว กดอ่านใหม่".into(),
        }
    }
    /// That a permission rule of the user has something asked. `from` is its file.
    pub fn by_rule(self, rule: &str, from: &str) -> String {
        match (from, self.english()) {
            ("Waja", true) => "This may change the files with permission rules, so it is asked about each time".into(),
            ("Waja", false) => "คำสั่งนี้อาจแก้ไฟล์ที่เก็บกฎสิทธิ์ จึงต้องถามทุกครั้ง".into(),
            ("the settings of the app", false) => format!("ตามกฎ {rule} ในการตั้งค่าของแอป"),
            (_, true) => format!("By the rule {rule} in {from}"),
            (_, false) => format!("ตามกฎ {rule} ใน {from}"),
        }
    }
    /// That everything is asked about because the rules in a file cannot be read.
    pub fn by_broken_rules(self, why: &str, from: &str) -> String {
        let why = self.rule_fault(why);
        if self.english() {
            format!("The rules in {from} cannot be read ({why}), so every step is asked about")
        } else {
            format!("อ่านกฎใน {from} ไม่ได้ ({why}) จึงต้องถามทุกครั้ง")
        }
    }
    /// The same in the settings, below the name of the file.
    pub fn broken_rules(self, why: &str) -> String {
        let why = self.rule_fault(why);
        if self.english() {
            format!("This file cannot be read ({why}). Waja asks before every step until that is mended.")
        } else {
            format!("อ่านไฟล์นี้ไม่ได้ ({why}) Waja จึงถามก่อนทุกขั้นตอนจนกว่าจะแก้")
        }
    }
    /// The same in a few words, for the list of chats.
    pub fn unread_short(self) -> &'static str {
        if self.english() {
            "Not all settings of the app could be read. See Settings → Permissions."
        } else {
            "อ่านการตั้งค่าของแอปได้ไม่ครบ ดูที่ ตั้งค่า → สิทธิ์การทำงาน"
        }
    }
    /// Settings of the app that it could not read whole. `stays` tells that the file is still in its place.
    pub fn unread(self, file: &str, stays: bool) -> String {
        match (self.english(), stays) {
            (true, true) => format!(
                "The settings of the app cannot be read, so Waja asks before every step. Nothing you set now is kept until {file} is mended."
            ),
            (true, false) => format!(
                "Not all settings of the app could be read, and rules among them may not hold. They are kept in {file}. Quit the app, mend them and name the file settings.json again, or delete it."
            ),
            (false, true) => format!("อ่านไฟล์ตั้งค่าของแอปไม่ได้ Waja จึงถามก่อนทุกขั้นตอน และจะไม่จำสิ่งที่คุณตั้งจนกว่าจะแก้ {file}"),
            (false, false) => format!(
                "อ่านการตั้งค่าเดิมของแอปได้ไม่ครบ กฎในนั้นอาจไม่มีผล ไฟล์เดิมอยู่ที่ {file} ปิดแอปแล้วแก้ไฟล์นั้นและเปลี่ยนชื่อกลับเป็น settings.json หรือลบทิ้งหากไม่ใช้แล้ว"
            ),
        }
    }
    /// How many rules of a file are not shown.
    pub fn more_rules(self, count: usize) -> String {
        if self.english() {
            format!("and {count} more in the file")
        } else {
            format!("และอีก {count} ข้อในไฟล์")
        }
    }
    /// In which folder the rules hold.
    pub fn rules_in(self, folder: &str) -> String {
        if self.english() {
            format!("Rules that hold in {folder}. A chat in another folder also has the rules of its own project.")
        } else {
            format!("กฎที่ใช้ใน {folder} แชทในโฟลเดอร์อื่นใช้กฎของโปรเจกต์นั้นด้วย")
        }
    }
    /// What is wrong with a permission rule or with the file that it stands in. `waja` tells that in English.
    pub fn rule_fault(self, why: &str) -> String {
        if self.english() {
            return why.to_owned();
        }
        let known = match why {
            "a bracket does not end" => "วงเล็บไม่ปิด",
            "it does not begin with the name of a tool" => "ไม่ได้ขึ้นต้นด้วยชื่อเครื่องมือ",
            "nothing stands in its brackets" => "ในวงเล็บไม่มีอะไร",
            "a pattern for tools cannot allow" => "ใช้ * แทนชื่อเครื่องมือในกฎที่อนุญาตไม่ได้",
            "a pattern for tools cannot allow without the name of one app" => "กฎที่อนุญาตเครื่องมือของแอปด้วย * ต้องระบุชื่อแอป",
            "Waja takes no exceptions with !" => "Waja ไม่รับข้อยกเว้นที่ขึ้นต้นด้วย !",
            "a rule for the tools of an app takes no brackets" => "กฎของเครื่องมือในแอปใส่วงเล็บไม่ได้",
            "Waja has no rules for a single value of a call" => "Waja ไม่มีกฎสำหรับค่าเดียวของคำสั่ง",
            "a site is written WebFetch(domain:example.com)" => "เว็บไซต์ต้องเขียนเป็น WebFetch(domain:example.com)",
            "its domain is none" => "โดเมนไม่ถูกต้อง",
            "its path steps back" => "พาธมี .. ซึ่งใช้ไม่ได้",
            "its path is no pattern" => "พาธไม่ใช่รูปแบบที่ใช้ได้",
            "it names no path" => "ไม่ได้ระบุพาธ",
            "a [ in its path does not end" => "[ ในพาธไม่ปิด",
            "its path has a class like [:alpha:]" => "พาธใช้กลุ่มอักษรแบบ [:alpha:] ไม่ได้",
            "Waja does not know such a rule" => "Waja ไม่รู้จักกฎแบบนี้",
            "it holds something that is no text" => "มีค่าที่ไม่ใช่ข้อความ",
            "it is no list" => "ไม่ใช่รายการ",
            "it is no file" => "ไม่ใช่ไฟล์",
            "it is larger than 1 MB" => "ใหญ่เกิน 1 MB",
            "it is a link that leads nowhere" => "เป็นลิงก์ที่ปลายทางไม่มีอยู่",
            "it cannot be opened" => "เปิดไม่ได้",
            "it is no JSON object" => "เนื้อหาไม่ใช่ออบเจ็กต์ JSON",
            "permissions is no object" => "permissions ไม่ใช่ออบเจ็กต์",
            _ => "",
        };
        if !known.is_empty() {
            return known.into();
        }
        if let Some((line, column)) = why.strip_prefix("line ").and_then(|at| at.split_once(", column ")) {
            return format!("บรรทัด {line} คอลัมน์ {column}");
        }
        if let Some(tool) = why.strip_prefix("Waja has no tool ") {
            return format!("Waja ไม่มีเครื่องมือ {tool}");
        }
        if let Some(rule) = why.strip_prefix("a path is allowed with ") {
            return format!("ถ้าจะอนุญาตตามพาธ ให้เขียนเป็น {rule}");
        }
        for (end, says) in [
            (" takes no brackets", "ใส่วงเล็บไม่ได้"),
            (" holds something that is no text", "มีค่าที่ไม่ใช่ข้อความ"),
            (" is no list", "ไม่ใช่รายการ"),
        ] {
            if let Some(name) = why.strip_suffix(end) {
                return format!("{name} {says}");
            }
        }
        why.to_owned()
    }
    /// How long ago numbers were read.
    pub fn read_ago(self, seconds: i64) -> String {
        match (self.english(), seconds < 60) {
            (true, true) => "Read just now".into(),
            (true, false) => format!("Read {} ago", self.span(seconds)),
            (false, true) => "อ่านเมื่อครู่นี้".into(),
            (false, false) => format!("อ่านเมื่อ {}ที่แล้ว", self.span(seconds)),
        }
    }
    /// Why the user was not signed in to a provider, or not signed out. What is not known is told in the words
    /// of `waja`.
    pub fn not_signed_in(self, why: &str) -> String {
        if self.english() {
            return self.text(why).to_owned();
        }
        if let Some(status) = why.strip_prefix("OpenAI did not take the ChatGPT sign-in: it answered ") {
            return format!("OpenAI ไม่รับการล็อกอินนี้ (ตอบ {status}) ลองล็อกอินอีกครั้ง");
        }
        let known = match why {
            "Nobody signed in to ChatGPT within 15 minutes" => "รอล็อกอินเกิน 15 นาทีแล้ว กดล็อกอินอีกครั้ง",
            "The ChatGPT sign-in was declined" => "การล็อกอินถูกปฏิเสธหรือยกเลิกในเบราว์เซอร์ กดล็อกอินอีกครั้ง",
            "You signed in, but did not allow Waja to use your ChatGPT plan, so nothing was kept" => {
                "ล็อกอินแล้วแต่ไม่ได้อนุญาตให้ Waja ใช้แผน ChatGPT จึงไม่ได้เก็บอะไรไว้"
            }
            "That is another ChatGPT account. Sign out first to change it" => {
                "เป็นคนละบัญชีกับที่ล็อกอินไว้ ถ้าจะเปลี่ยนบัญชีให้ออกจากระบบก่อน"
            }
            other => other,
        };
        known.to_owned()
    }
    /// Why a plan tells no numbers, for what `waja` is known to say. The rest is told in its words.
    pub fn no_quota(self, why: &str) -> Option<String> {
        if self.english() {
            return None;
        }
        if let Some(status) = why.strip_prefix("OpenCode answered ") {
            return Some(format!("OpenCode ตอบกลับว่า {status} ลองอ่านใหม่"));
        }
        let known = match why {
            "It did not answer within 20 seconds" => "ไม่ตอบภายใน 20 วินาที ลองอ่านใหม่",
            "It told of no limit" => "ไม่ได้บอกขีดจำกัดมา",
            "The Codex CLI did not answer" | "The Codex CLI could not tell what is left" => {
                "อ่านโควต้าจาก Codex CLI ไม่ได้ ลองอ่านใหม่"
            }
            "There is no key of OpenCode Go" => "ยังไม่มี key ของ OpenCode Go",
            "OpenCode did not accept the key" => "OpenCode ไม่รับ key นี้ ใส่ key ใหม่",
            "The key has no OpenCode Go plan" => "key นี้ไม่มีแผน OpenCode Go",
            "OpenCode cannot be reached" => "ติดต่อ OpenCode ไม่ได้ ลองอ่านใหม่",
            "The provider waja-go has another address in the config" => {
                "ที่อยู่ของ Waja Go ถูกเปลี่ยนในการตั้งค่า จึงไม่ส่ง key ไปถามโควต้า"
            }
            "Claude Code tells what is left only while it works" => "ตัวเลขจะขึ้นหลังเอเจนต์ทำงานด้วย Claude Code ครั้งแรก",
            "Claude Code did not answer" => "Claude Code ไม่ตอบ ลองอ่านใหม่",
            "Claude Code is signed in to the API, which is billed by use and has no plan" => {
                "Claude Code ล็อกอินไว้กับ API ซึ่งคิดเงินตามที่ใช้และไม่มีแผน เปิดเทอร์มินัลแล้วล็อกอินด้วยแผนของคุณ"
            }
            "OpenCode Zen does not tell what is left" => "ผู้ให้บริการไม่เปิดให้อ่านยอดคงเหลือ",
            _ => return None,
        };
        Some(known.into())
    }
    pub fn use_provider(self, title: &str) -> String {
        if !self.english() {
            words::use_provider(title)
        } else {
            format!("Use {title}")
        }
    }
    pub fn address_of(self, title: &str) -> String {
        if !self.english() {
            words::address_of(title)
        } else {
            format!("{title} URL")
        }
    }
    pub fn key_of(self, title: &str) -> String {
        if !self.english() {
            words::key_of(title)
        } else {
            format!("API key for {title}")
        }
    }
    pub fn asks_models(self, title: &str) -> String {
        if !self.english() {
            words::asks_models(title)
        } else {
            format!("Loading models from {title}")
        }
    }
    pub fn models_told(self, count: usize) -> String {
        if !self.english() {
            words::models_told(count)
        } else {
            format!("Connected · {count} models")
        }
    }
    pub fn use_model(self, id: &str) -> String {
        if !self.english() {
            words::use_model(id)
        } else {
            format!("Use {id}")
        }
    }
    pub fn at_work(self, working: usize) -> String {
        if !self.english() {
            words::at_work(working)
        } else if working == 1 {
            "1 task is running".into()
        } else {
            format!("{working} tasks are running")
        }
    }
    pub fn lost(self, working: u64) -> String {
        if !self.english() {
            words::lost(working)
        } else if working == 1 {
            "1 task is running, but Waja can’t verify itself to it".into()
        } else {
            format!("{working} tasks are running, but Waja can’t verify itself to them")
        }
    }
    pub fn app_asks(self, app: &str, tool: &str) -> String {
        if self.english() {
            return format!("The app {app} wants to use {tool}");
        }
        words::app_asks(app, tool)
    }
    pub fn ceiling(self, why: Ceiling, most: Option<u64>) -> String {
        if !self.english() {
            return words::ceiling(why, most);
        }
        let unit = match (why, most) {
            (Ceiling::Time, Some(1)) => "minute",
            (Ceiling::Time, Some(_)) => "minutes",
            (Ceiling::Tokens, Some(1)) => "token",
            (Ceiling::Tokens, Some(_)) => "tokens",
            (Ceiling::Time, None) => return "Stopped at the time limit".into(),
            (Ceiling::Tokens, None) => return "Stopped at the token limit".into(),
        };
        format!(
            "Stopped at the limit of {} {unit}",
            words::whole(most.unwrap_or_default())
        )
    }
    pub fn commands(self, count: usize) -> String {
        if !self.english() {
            words::commands(count)
        } else if count == 1 {
            "1 command".into()
        } else {
            format!("{count} commands")
        }
    }
    pub fn answered_questions(self, count: usize) -> String {
        if self.english() {
            format!("{count} answered")
        } else {
            words::answered_questions(count)
        }
    }
    pub fn question_number(self, n: usize) -> String {
        if self.english() {
            format!("Question {n}")
        } else {
            words::question_number(n)
        }
    }
    pub fn question_of(self, n: usize, all: usize) -> String {
        if self.english() {
            format!("{n} of {all} questions")
        } else {
            words::question_of(n, all)
        }
    }
    pub fn first_lines(self, shown: usize, all: usize) -> String {
        if !self.english() {
            words::first_lines(shown, all)
        } else {
            format!("Showing the first {shown} of {all} lines")
        }
    }
    pub fn link_goes(self, address: &str) -> String {
        if !self.english() {
            words::link_goes(address)
        } else {
            format!("This link opens {address}. Press again to open.")
        }
    }
    pub fn trust(self, folder: &str) -> String {
        if !self.english() {
            words::trust(folder)
        } else {
            format!("Trust {folder}")
        }
    }
    pub fn distrust(self, folder: &str) -> String {
        if !self.english() {
            words::distrust(folder)
        } else {
            format!("Don’t trust {folder}")
        }
    }
    pub fn key_moves(self, title: &str, from: &str, to: &str) -> String {
        if !self.english() {
            return words::key_moves(title, from, to);
        }
        if from.is_empty() {
            format!("{title} already has a key. Which key should go to {to}?")
        } else {
            format!("The key for {title} was saved for {from}. Which key should go to {to}?")
        }
    }
    pub fn activity(self, label: &str) -> String {
        if self.english()
            && let Some(n) = label.strip_prefix("กำลังแก้คำตอบครั้งที่ ")
        {
            return format!("Revision {n}");
        }
        if let Some((phase, tool)) = label.split_once(" · ") {
            return format!("{} · {tool}", self.text(phase));
        }
        self.text(label).into()
    }
    /// How a command ended that failed.
    pub fn exited(self, code: u32) -> String {
        if self.english() {
            format!("Exit {code}")
        } else {
            words::exited(code)
        }
    }

    /// When a message is sent, which `waja` calls `every 30m`, `at 09:00` or `daily 09:00`.
    pub fn sent_when(self, when: &str) -> String {
        let en = self.english();
        let every = |value: &str| {
            let count = value.get(..value.len().checked_sub(1)?)?;
            let (one, some, thai) = match value.chars().last()? {
                'm' => ("minute", "minutes", words::MINUTES),
                'h' => ("hour", "hours", "ชั่วโมง"),
                'd' => ("day", "days", "วัน"),
                _ => return None,
            };
            Some(match (en, count) {
                (true, "1") => format!("Every {one}"),
                (true, _) => format!("Every {count} {some}"),
                (false, _) => format!("ทุก {count} {thai}"),
            })
        };
        let known = match when.split_once(' ') {
            Some(("daily", time)) => Some(format!("{} {time}", if en { "Daily" } else { "ทุกวัน" })),
            Some(("at", time)) => Some(format!("{} {time}", if en { "Once" } else { "ครั้งเดียว" })),
            Some(("every", value)) => every(value),
            _ => None,
        };
        known.unwrap_or_else(|| when.to_owned())
    }
    /// A time that `waja` has told as `2026-12-27 09:00`.
    pub fn day_and_time(self, on: &str) -> String {
        const MONTHS: [(&str, &str); 12] = [
            ("Jan", "ม.ค."),
            ("Feb", "ก.พ."),
            ("Mar", "มี.ค."),
            ("Apr", "เม.ย."),
            ("May", "พ.ค."),
            ("Jun", "มิ.ย."),
            ("Jul", "ก.ค."),
            ("Aug", "ส.ค."),
            ("Sep", "ก.ย."),
            ("Oct", "ต.ค."),
            ("Nov", "พ.ย."),
            ("Dec", "ธ.ค."),
        ];
        let read = || {
            let (date, time) = on.split_once(' ')?;
            let mut parts = date.split('-').skip(1).map(str::parse::<usize>);
            let (month, day) = (parts.next()?.ok()?, parts.next()?.ok()?);
            let (en, th) = MONTHS.get(month.checked_sub(1)?)?;
            Some(format!("{day} {} {time}", if self.english() { en } else { th }))
        };
        read().unwrap_or_else(|| on.to_owned())
    }
    pub fn last_round(self, tokens: u64) -> String {
        let tokens = words::whole(tokens);
        if self.english() {
            format!("last round used {tokens} tokens")
        } else {
            format!("รอบล่าสุดใช้ {tokens} โทเคน")
        }
    }
    /// Why nothing was sent then.
    pub fn missed(self, on: Option<&str>, why: &str) -> String {
        let on = on.map(|on| format!(" {}", self.day_and_time(on))).unwrap_or_default();
        if self.english() {
            format!("Missed{on}: {why}")
        } else {
            format!("ข้ามรอบ{on}: {why}")
        }
    }
    pub fn took(self, seconds: f64) -> String {
        if !self.english() {
            return words::took(seconds);
        }
        match seconds.clamp(0., 1e9) as u64 {
            0..10 => format!("{:.1}s", seconds.max(0.)),
            whole => self.lasted(whole),
        }
    }

    /// The same in whole seconds.
    pub fn lasted(self, n: u64) -> String {
        if !self.english() {
            return words::lasted(n);
        }
        match n {
            0..60 => format!("{n}s"),
            60..3600 => format!("{}m {}s", n / 60, n % 60),
            _ => format!("{}h {}m", n / 3600, n / 60 % 60),
        }
    }
}
