//! Desktop-only voice settings, microphone lifetime and local reply speech.
use crate::{keep, models, overlay};
use rune::{AppHandle, ShortcutId, ShortcutPhase, TextEdit};
use rune_speech::{Speech, SpeechOptions};
use serde_json::{Value, json};
use std::fs;
use std::io::{self, BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::{Duration, Instant};
use waja_app::Screen;
use waja_app::views::voice::{Control, KEYS, MODEL, Options, Voice};

pub struct Audio {
    root: PathBuf,
    helper: PathBuf,
    shortcut: Option<ShortcutId>,
    commands: Option<Sender<&'static str>>,
    pressed: Option<Instant>,
    speech: Option<Speech>,
}

fn preferences(root: &Path) -> Options {
    let bytes = fs::read(root.join("voice.json")).unwrap_or_default();
    let file: Value = serde_json::from_slice(&bytes).unwrap_or_default();
    Options {
        pause: file["pause"]
            .as_u64()
            .unwrap_or(Options::default().pause)
            .clamp(500, 5000),
        reply: file["reply"] == true,
        rate: file["rate"].as_f64().unwrap_or(1.0).clamp(0.75, 1.5) as f32,
        key: file["key"]
            .as_u64()
            .filter(|n| *n < KEYS.len() as u64)
            .unwrap_or_default() as usize,
        words: file["words"].as_str().unwrap_or_default().into(),
        trials: file["trials"].as_u64().unwrap_or_default() as u32,
        corrected: file["corrected"].as_u64().unwrap_or_default() as u32,
    }
}

fn save(root: &Path, v: &mut Voice) {
    let o = &v.settings;
    let file = json!({"model":MODEL,"pause":o.pause,"reply":o.reply,"rate":o.rate,"key":o.key,
        "words":o.words,"trials":o.trials,"corrected":o.corrected});
    if keep::store(&root.join("voice.json"), &file).is_err() {
        v.error = Some("บันทึกการตั้งค่าเสียงไม่ได้".into());
    }
}

impl Audio {
    pub fn new(root: PathBuf, helper: PathBuf) -> Self {
        Self {
            root,
            helper,
            shortcut: None,
            commands: None,
            pressed: None,
            speech: None,
        }
    }
    pub fn setup(&mut self, app: &AppHandle<Screen>, v: &mut Voice) {
        v.available = true;
        v.settings = preferences(&self.root);
        v.dictionary = TextEdit::new(&v.settings.words);
        self.bind(app, v, v.settings.key);
        self.install(app, v, false);
    }
    fn bind(&mut self, app: &AppHandle<Screen>, v: &mut Voice, key: usize) {
        let Some(chord) = KEYS.get(key).and_then(|value| value.parse().ok()) else {
            v.shortcut_error = true;
            return;
        };
        match app.register_hold_shortcut(chord, |s, event, tx| {
            if event.phase == ShortcutPhase::Pressed {
                overlay::listen(s, tx, true);
            } else {
                s.control(Control::Release);
            }
        }) {
            Ok(id) => {
                if let Some(old) = self.shortcut.replace(id) {
                    let _ = app.unregister_shortcut(old);
                }
                v.settings.key = key;
                v.shortcut_error = false;
            }
            Err(_) => v.shortcut_error = true,
        }
    }
    fn install(&self, app: &AppHandle<Screen>, v: &mut Voice, download: bool) {
        if v.busy || v.active() {
            return;
        }
        v.busy = true;
        v.error = None;
        let root = self.root.clone();
        let app = app.clone();
        thread::spawn(move || {
            let result = models::prepare(&root.join("Models").join(MODEL), download);
            app.update(move |s, _| {
                let v = &mut s.voice;
                v.busy = false;
                match result {
                    Ok(ready) => {
                        v.ready = ready;
                        if download {
                            save(&root, v);
                        }
                    }
                    Err(why) => v.error = Some(why.into()),
                }
            });
        });
    }
    pub fn control(&mut self, app: &AppHandle<Screen>, v: &mut Voice, action: Control) {
        match action {
            Control::Install => self.install(app, v, true),
            Control::Privacy | Control::Input => {
                let page = if matches!(action, Control::Privacy) {
                    "x-apple.systempreferences:com.apple.preference.security?Privacy_Microphone"
                } else {
                    "x-apple.systempreferences:com.apple.preference.sound?input"
                };
                thread::spawn(move || {
                    let _ = crate::process::output(Command::new("/usr/bin/open").env_clear().arg(page));
                });
            }
            Control::Key(key) if key == v.settings.key && !v.shortcut_error => {}
            Control::Key(key) => {
                self.bind(app, v, key);
                save(&self.root, v);
            }
            Control::Save => {
                if !v.settings.reply {
                    if let Some(speech) = &self.speech {
                        speech.stop();
                    }
                } else if self.thai().is_none() {
                    v.settings.reply = false;
                    v.error =
                        Some("เพิ่มเสียงกันยาใน System Settings › Accessibility › Read & Speak แล้วเปิดเสียงอ่านอีกครั้ง".into());
                }
                save(&self.root, v);
            }
            Control::Listen | Control::Hold => {
                if let Some(speech) = &self.speech {
                    speech.stop();
                }
                self.pressed = matches!(action, Control::Hold).then(Instant::now);
                let (send, recv) = mpsc::channel();
                self.commands = Some(send);
                let dir = self.root.join("Models").join(MODEL);
                let request = json!({"listen":true,"dir":dir,"model":MODEL,"pause":v.settings.pause});
                let helper = self.helper.clone();
                let generation = v.generation;
                let app = app.clone();
                thread::spawn(move || {
                    let post = |event| overlay::heard(&app, generation, event);
                    if capture(&helper, request, recv, post).is_err() {
                        post(json!({"error":"helper"}));
                    }
                });
                if self.pressed.is_none() {
                    self.tell("tap");
                }
            }
            Control::Release => {
                if let Some(start) = self.pressed.take() {
                    self.tell(if start.elapsed() < Duration::from_millis(300) {
                        "tap"
                    } else {
                        "stop"
                    });
                }
            }
            Control::Finish => self.tell("stop"),
            Control::Cancel => {
                self.pressed = None;
                self.commands = None;
            }
        }
    }
    fn tell(&self, what: &'static str) {
        if let Some(c) = &self.commands {
            let _ = c.send(what);
        }
    }
    fn thai(&mut self) -> Option<String> {
        let speech = self.speech.get_or_insert_with(Speech::new);
        speech
            .voices()
            .iter()
            .filter(|v| v.local_service && v.language.eq_ignore_ascii_case("th-TH"))
            .min_by_key(|v| !v.name.eq_ignore_ascii_case("Kanya"))
            .map(|v| v.id.clone())
    }
    pub fn read(&mut self, text: &str, rate: f32) {
        let words = spoken(text);
        if !words.is_empty()
            && let Some(id) = self.thai()
            && let Some(speech) = &self.speech
        {
            speech.speak(words, &SpeechOptions::default().language("th-TH").voice(id).rate(rate));
        }
    }
}

// One worker owns the child and all writes. The reader never waits for the UI.
// Drop of the command sender or parent exit always terminates capture.
fn capture(
    helper: &Path,
    request: Value,
    commands: Receiver<&'static str>,
    post: impl Fn(Value) + Send + Sync,
) -> io::Result<()> {
    let mut command = Command::new(helper);
    command
        .env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let mut child = crate::process::start(&mut command)?;
    let mut input = child.stdin.take().unwrap();
    let output = child.stdout.take().unwrap();
    let result = thread::scope(|scope| {
        let reader = scope.spawn(|| {
            let mut ended = false;
            for line in BufReader::new(output).lines().map_while(Result::ok) {
                let Ok(value) = serde_json::from_str::<Value>(&line) else {
                    continue;
                };
                ended |= value["draft"].is_string() || value["error"].is_string();
                post(value);
            }
            ended
        });
        if writeln!(input, "{request}").is_ok() {
            loop {
                match commands.recv_timeout(Duration::from_millis(20)) {
                    Ok(control) => {
                        if writeln!(input, "{control}").is_err() {
                            break;
                        }
                    }
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                    Err(mpsc::RecvTimeoutError::Timeout) => {
                        if !matches!(child.try_wait(), Ok(None)) {
                            break;
                        }
                    }
                }
            }
        }
        drop(input);
        let _ = child.kill();
        let _ = child.wait();
        reader.join().unwrap_or(false)
    });
    if result {
        Ok(())
    } else {
        Err(io::Error::other("speech helper stopped"))
    }
}

pub fn update(v: &mut Voice, generation: u64, event: Value) -> bool {
    if generation != v.generation {
        return false;
    }
    let Some(meter) = &mut v.meter else { return false };
    if let Some(name) = event["microphone"].as_str() {
        v.microphone = name.into();
        meter.silent = event["silent"].as_str().unwrap_or_default().into();
        meter.instead = name.into();
    }
    let error = match (event["error"].as_str(), event["draft"].as_str().map(str::trim)) {
        (Some(reason), _) => Some(reason),
        (None, Some("")) => Some("silence"),
        (None, Some(text)) => return v.receive(generation, text.to_owned()),
        (None, None) => None,
    };
    if let Some(reason) = error {
        v.meter = None;
        v.microphone_error = matches!(reason, "mic" | "mute");
        v.input_error = matches!(reason, "mute" | "silence");
        v.error = Some(
            match reason {
                "audio" => "เสียงขาดหาย เลยไม่ได้ส่งข้อความ ลองพูดอีกครั้ง",
                "mic" => "เปิดไมค์ไม่ได้ ตรวจไมค์และสิทธิ์ของ Waja ในการตั้งค่าระบบ",
                "mute" => "ไมค์ไม่มีเสียงเข้าเลย เลือกไมค์ตัวอื่นหรือตรวจสิทธิ์ของ Waja",
                "silence" => "ไม่ได้ยินเสียงพูด ลองพูดใกล้ไมค์ขึ้นหรือเลือกไมค์ตัวอื่น",
                _ => "ถอดเสียงไม่ได้ ลองอีกครั้งหรือตรวจไฟล์โมเดล",
            }
            .into(),
        );
        return true;
    }
    meter.asking |= event["asking"] == true;
    meter.live |= event["listening"] == true;
    meter.finishing |= event["finishing"] == true;
    if let Some(level) = event["level"].as_f64() {
        meter.push(level as f32, event["quiet"].as_f64().unwrap_or_default() as f32);
    }
    if let Some(text) = event["partial"].as_str() {
        meter.partial = text.into();
    }
    false
}

fn spoken(text: &str) -> String {
    let mut fenced = false;
    let mut sentences = vec![];
    for line in text.lines() {
        let indented = line.starts_with("    ") || line.starts_with('\t');
        let line = line.trim();
        if line.starts_with("```") || line.starts_with("~~~") {
            fenced = !fenced;
            continue;
        }
        if fenced
            || indented
            || line.contains(['|', '`'])
            || line.contains("://")
            || line.contains("](")
            || line.contains("www.")
        {
            continue;
        }
        for sentence in line.split_inclusive(['.', '!', '?', '。']) {
            let words = sentence.trim_matches([' ', '*', '#', '_', '-']);
            if words.is_empty() {
                continue;
            }
            sentences.push(words);
            if sentences.len() == 3 {
                return sentences.join(" ");
            }
        }
    }
    sentences.join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use waja_app::views::voice::Meter;

    #[test]
    fn legacy_model_choice_does_not_override_bilingual_input() {
        let dir = std::env::temp_dir().join(format!("waja-voice-settings-{}", std::process::id()));
        let path = dir.join("voice.json");
        keep::store(
            &path,
            &json!({"model":"zipformer","pause":2500,"key":2,"words":"ชีต = Sheets"}),
        )
        .unwrap();
        let mut v = Voice::default();
        v.settings = preferences(&dir);
        save(&dir, &mut v);
        let saved: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(saved["model"], "lomasub");
        assert_eq!(saved["pause"], 2500);
        assert_eq!(saved["key"], 2);
        assert_eq!(saved["words"], "ชีต = Sheets");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn read_only_the_first_three_sentences_of_prose() {
        let answer = "สวัสดี!\n```rust\ncode();\n```\nA | B\n[link](https://example.org)\nสอง. สาม? สี่.";
        assert_eq!(spoken(answer), "สวัสดี! สอง. สาม?");
        assert!(spoken("`cmd`\nhttps://example.org").is_empty());
    }

    #[test]
    fn only_the_current_recording_can_become_a_draft() {
        let mut v = Voice::default();
        v.generation = 5;
        v.meter = Some(Meter::default());
        assert!(!update(&mut v, 4, json!({"draft":"เก่า"})));
        assert!(!update(&mut v, 5, json!({"level":0.25,"quiet":0.8})));
        assert_eq!(v.meter.as_ref().unwrap().bars[31], 0.5);
        assert!(!update(&mut v, 5, json!({"partial":"หนึ่ง"})));
        assert!(!v.review());
        assert!(update(&mut v, 5, json!({"draft":"หนึ่ง สอง"})));
        assert!(!v.active() && v.review());
        assert!(!update(&mut v, 5, json!({"error":"mic"})));
        assert!(v.error.is_none());
    }

    #[test]
    fn lost_audio_never_sends_a_partial_or_suggests_changing_permissions() {
        let mut v = Voice::default();
        v.meter = Some(Meter::default());
        update(&mut v, 0, json!({"partial":"test"}));
        assert!(update(&mut v, 0, json!({"error":"audio"})));
        assert!(!update(&mut v, 0, json!({"draft":"test"})));
        assert!(!v.active() && !v.review() && !v.microphone_error && v.error.is_some());
    }

    #[test]
    fn silent_and_denied_microphones_offer_settings_without_a_draft() {
        // access to the microphone, and which one is used
        for (event, access, input) in [
            (json!({"error":"mic"}), true, false),
            (json!({"error":"mute"}), true, true),
            (json!({"error":"silence"}), false, true),
            (json!({"draft":"  "}), false, true),
        ] {
            let mut v = Voice::default();
            v.meter = Some(Meter::default());
            assert!(update(&mut v, 0, event.clone()));
            assert!(!v.active() && !v.review() && v.error.is_some());
            assert_eq!((v.microphone_error, v.input_error), (access, input), "{event}");
        }
    }

    #[test]
    fn a_microphone_that_does_not_open_at_once_may_wait_for_the_user_to_allow_it() {
        let mut v = Voice::default();
        v.meter = Some(Meter::default());
        assert!(!update(&mut v, 0, json!({"asking":true})));
        assert!(v.meter.as_ref().unwrap().asking && !v.meter.as_ref().unwrap().live);
        update(&mut v, 0, json!({"listening":true,"microphone":"Built-in"}));
        assert!(v.meter.as_ref().unwrap().live);
    }

    #[test]
    fn the_microphone_in_use_is_known_also_after_it_gave_way_to_another() {
        let mut v = Voice::default();
        v.meter = Some(Meter::default());
        update(&mut v, 0, json!({"listening":true,"microphone":"Headset"}));
        assert_eq!(v.microphone, "Headset");
        assert!(v.meter.as_ref().unwrap().silent.is_empty());
        update(&mut v, 0, json!({"microphone":"Built-in","silent":"Headset"}));
        assert_eq!(v.microphone, "Built-in");
        assert_eq!(v.meter.as_ref().unwrap().silent, "Headset");
        assert!(update(&mut v, 0, json!({"error":"silence"})));
        assert_eq!(v.microphone, "Built-in", "the message names it");
    }
}
