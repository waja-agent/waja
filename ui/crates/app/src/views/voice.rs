//! Send the final transcript to the original chat. Keep a separate editor
//! when the destination changes or the chat cannot accept a message.
use super::parts::{self, Kind, lines, small, strong};
use super::window::Screen;
use crate::chat::Slot;
use crate::look::{self, Ground};
use crate::shell::Action;
use rune::{El, TextEdit, Tx, col, el, row, text};
use rune_kit::{ScrollBar, TextArea};
use waja_protocol::Hint;

pub const KEYS: [&str; 3] = ["alt+space", "alt+shift+space", "ctrl+alt+space"];
pub(super) const LABELS: [&str; 3] = ["⌥ Space", "⌥ ⇧ Space", "⌃ ⌥ Space"];

pub const MODEL: &str = "lomasub";

#[derive(Clone)]
pub struct Options {
    pub pause: u64,
    pub reply: bool,
    pub rate: f32,
    pub key: usize,
    pub words: String,
    pub trials: u32,
    pub corrected: u32,
}
impl Default for Options {
    fn default() -> Self {
        Self {
            pause: 1000,
            reply: false,
            rate: 1.0,
            key: 0,
            words: String::new(),
            trials: 0,
            corrected: 0,
        }
    }
}

#[derive(Clone, Copy)]
pub enum Control {
    Listen,
    Hold,
    Release,
    Finish,
    Cancel,
    Save,
    Key(usize),
    Install,
    Privacy,
    /// Where the system lets the user choose the microphone.
    Input,
}

#[derive(Default, Clone)]
pub struct Meter {
    pub bars: [f32; 32],
    pub quiet: f32,
    pub partial: String,
    pub finishing: bool,
    pub live: bool,
    /// It takes long to open: macOS may be asking the user whether Waja may use it.
    pub asking: bool,
    /// The chosen microphone, when it gave no sound and the one of the computer took its place.
    pub silent: String,
    /// The microphone that took its place.
    pub instead: String,
}
impl Meter {
    pub fn push(&mut self, level: f32, quiet: f32) {
        self.bars.rotate_left(1);
        self.bars[31] = level.clamp(0.0, 1.0).sqrt();
        self.quiet = quiet.clamp(0.0, 1.0);
    }
    fn status(&self, on: &Ground) -> String {
        let lang = on.lang;
        if self.finishing {
            lang.text("กำลังถอดเสียง…").into()
        } else if self.live && !self.silent.is_empty() {
            let (silent, now) = (parts::honest(&self.silent), parts::honest(&self.instead));
            if lang.english() {
                format!("No sound from {silent}. Listening with {now}")
            } else {
                format!("{silent} ไม่มีเสียงเข้า กำลังฟังจาก {now}")
            }
        } else if self.live {
            lang.text("กำลังฟัง · พูดจบแล้วส่งอัตโนมัติ").into()
        } else if self.asking {
            lang.text("ถ้า macOS ถาม ให้กดอนุญาตไมค์ก่อน แล้วค่อยพูด").into()
        } else {
            lang.text("กำลังเปิดไมค์…").into()
        }
    }
    pub fn view(&self, on: &Ground) -> El {
        let wave = row().gap(3.0).h(38.0).items_center().children(
            self.bars
                .iter()
                .map(|v| el().w(4.0).h(2.0 + 34.0 * v).radius(2.0).fill(on.ink)),
        );
        col()
            .gap(5.0)
            .w_full()
            .items_center()
            .child(strong(self.status(on), on.ink))
            .child(wave)
            .child(
                row()
                    .w(220.0)
                    .h(3.0)
                    .fill(on.edge)
                    .child(el().h(3.0).w(220.0 * self.quiet).fill(on.ink)),
            )
            .child(lines(&self.partial, on.ink).max_lines(3).wrap_anywhere())
    }
}

#[derive(Default)]
pub struct Voice {
    pub available: bool,
    pub open: bool,
    pub ready: bool,
    pub offer_download: bool,
    pub busy: bool,
    pub settings: Options,
    pub error: Option<String>,
    pub shortcut_error: bool,
    /// Waja may have no access to the microphone.
    pub microphone_error: bool,
    /// Another microphone may do better.
    pub input_error: bool,
    /// The name of the microphone that was used last.
    pub microphone: String,
    pub meter: Option<Meter>,
    pub generation: u64,
    pub target: Option<Slot>,
    pub dictionary: TextEdit,
    original: Option<String>,
    edit: TextEdit,
}

impl Voice {
    pub fn active(&self) -> bool {
        self.meter.is_some()
    }
    pub fn review(&self) -> bool {
        self.original.is_some()
    }
    pub fn receive(&mut self, generation: u64, draft: String) -> bool {
        if generation != self.generation || !self.active() || draft.trim().is_empty() {
            return false;
        }
        self.meter = None;
        self.edit = TextEdit::new(&draft);
        self.original = Some(draft);
        self.open = true;
        true
    }
    fn discard(&mut self) {
        self.original = None;
        self.edit = TextEdit::new("");
    }
    fn hints(&self) -> Vec<Hint> {
        self.settings
            .words
            .lines()
            .filter_map(|line| {
                let (said, means) = line.split_once('=')?;
                let (said, means) = (said.trim(), means.trim());
                (!said.is_empty() && !means.is_empty() && self.edit.text.contains(said)).then(|| Hint {
                    said: said.into(),
                    means: means.into(),
                })
            })
            .collect()
    }
    fn confirm(&mut self) -> Option<Action> {
        if self.edit.text.trim().is_empty() || self.edit.is_composing() {
            return None;
        }
        let original = self.original.take()?;
        let hints = self.hints();
        let text = std::mem::take(&mut self.edit.text);
        self.discard();
        self.settings.trials = self.settings.trials.saturating_add(1);
        if original != text {
            self.settings.corrected = self.settings.corrected.saturating_add(1);
        }
        self.open = false;
        Some(Action::SendVoice {
            slot: self.target,
            text,
            hints,
        })
    }
}

impl Screen {
    pub fn control(&mut self, action: Control) {
        let v = &mut self.voice;
        if !v.available {
            return;
        }
        if matches!(action, Control::Listen | Control::Hold) {
            if v.review() {
                v.open = true;
                return;
            }
            if v.active() || v.busy {
                return;
            }
            if !v.ready {
                v.offer_download = true;
                return;
            }
            v.offer_download = false;
            v.target = self.shell.shown();
            v.error = None;
            v.microphone_error = false;
            v.input_error = false;
            v.microphone.clear();
            v.generation += 1;
            v.meter = Some(Meter::default());
        }
        if matches!(action, Control::Cancel) {
            v.generation += 1;
            v.meter = None;
        }
        if let Some(host) = &mut self.host {
            host.voice(v, action);
        }
    }
    pub fn finish_voice(&mut self, tx: &mut Tx) {
        if self.voice.review() && self.shell.shown() == self.voice.target && self.unfit.is_none() {
            self.send_voice(tx);
        }
    }
    fn send_voice(&mut self, tx: &mut Tx) {
        if self.shell.can_send_voice(self.voice.target)
            && let Some(action) = self.voice.confirm()
        {
            self.lists = false;
            self.control(Control::Save);
            self.act(action, tx);
            if let Some(slot) = self.shell.shown() {
                tx.scroll_to_bottom(super::chat::log(slot));
            }
        }
    }
}

pub fn settings_button(on: &Ground) -> El {
    let lang = on.lang;
    parts::button(on, Kind::Plain, lang.text("เสียงพูด"))
        .small()
        .on_press(|s: &mut Screen| s.voice.open = true)
        .build()
}

/// Which microphone it was that did not do.
fn used(v: &Voice, on: &Ground) -> Option<El> {
    let shown = v.error.is_some() && v.input_error && !v.microphone.is_empty();
    let label = if on.lang.english() {
        "Microphone"
    } else {
        "ไมค์ที่ใช้"
    };
    shown.then(|| small(format!("{label}: {}", parts::honest(&v.microphone)), on.mute))
}

/// The pages of the system's settings that may help.
fn settings_pages(v: &Voice, on: &Ground) -> Vec<El> {
    let choose = if on.lang.english() {
        "Choose microphone"
    } else {
        "เลือกไมโครโฟน"
    };
    let mut pages = vec![];
    if v.input_error {
        pages.push(button(on, choose, Control::Input));
    }
    if v.microphone_error {
        pages.push(button(on, on.lang.text("เปิดการตั้งค่าไมโครโฟน"), Control::Privacy));
    }
    pages
}

pub(super) fn inline(s: &Screen, on: &Ground) -> Option<El> {
    let v = &s.voice;
    let lang = on.lang;
    if !v.available {
        return None;
    }
    if v.error.is_none() && (!v.offer_download || v.ready) {
        return None;
    }
    let close = parts::button(on, Kind::Plain, lang.text("ปิด"))
        .small()
        .round(&parts::icons::CLOSE)
        .on_press(|s: &mut Screen| {
            s.voice.error = None;
            s.voice.offer_download = false;
        })
        .build();
    Some(
        col()
            .w_full()
            .children(v.error.as_ref().map(|why| lines(lang.text(why), on.bad)))
            .children(used(v, on))
            .child(
                group()
                    .children(settings_pages(v, on))
                    .children((!v.ready).then(|| {
                        let label = match (lang.english(), v.busy) {
                            (true, true) => "Preparing voice input…",
                            (false, true) => "กำลังเตรียมโมเดลเสียง…",
                            (true, false) => "Download English + Thai · 299 MB",
                            (false, false) => "ดาวน์โหลดโมเดลไทย + อังกฤษ · 299 MB",
                        };
                        parts::button(on, Kind::Plain, label)
                            .small()
                            .off(v.busy)
                            .on_press(|s: &mut Screen| s.control(Control::Install))
                            .build()
                    }))
                    .child(close),
            ),
    )
}

/// A live preview is separate from the editable draft and its attachments.
pub(super) fn recording(s: &Screen, on: &Ground, meter: &Meter, compact: bool, width: f32, stop: Option<El>) -> El {
    let lang = on.lang;
    let status = meter.status(on);
    let preview = if meter.partial.is_empty() || s.voice.target != s.shell.shown() {
        &status
    } else {
        &meter.partial
    };
    // Keep the newest words in view during long dictation, including Thai without spaces.
    let limit =
        ((width.min(704.) - if compact { 230. } else { 70. }).max(60.) / 10.) as usize * if compact { 1 } else { 2 };
    let visible = preview.char_indices().rev().nth(limit).map_or_else(
        || preview.to_owned(),
        |(at, ch)| format!("…{}", &preview[at + ch.len_utf8()..]),
    );
    let transcript = rune::rich(visible.clone(), vec![rune::Span::new(0, visible.len()).italic()])
        .key("voice-preview")
        .role("status")
        .label(visible)
        .color(on.mute)
        .font(look::TEXT)
        .wrap_anywhere();
    let cancel = super::composer::round(on, false, &parts::icons::CLOSE)
        .label(lang.text("ยกเลิก"))
        .on_press(|s: &mut Screen| s.control(Control::Cancel));
    let send = parts::plate(on, !meter.finishing, lang.text("หยุดและส่ง"), &parts::icons::SEND)
        .on_press(|s: &mut Screen| s.control(Control::Finish));
    let mut field = col()
        .w_full()
        .padding(8.)
        .gap(5.)
        .radius(look::radius::ROW)
        .fill(on.paper);
    let mut bar = row().w_full().items_center().gap(6.).child(super::composer::add(s, on));
    if compact {
        bar = bar.child(transcript.grow(1.).w(0.));
    } else {
        // as high as the field for a message
        let words = transcript.w_full().px(8.).pt(8.);
        field = field.min_h(super::chat::LEAST).justify_between().child(words);
    }
    let bars = if compact { 5 } else { meter.bars.len() };
    let wave = row().key("voice-wave").h(28.).items_center().a11y_hidden().children(
        meter.bars[meter.bars.len() - bars..].iter().map(|level| {
            let tick = |h| el().grow(1.).center().child(el().w(2.).h(h).radius(1.).fill(on.mute));
            row()
                .grow(1.)
                .items_center()
                .child(tick(2. + 20. * level))
                .children((!compact && width >= 600.).then(|| tick(2.)))
        }),
    );
    let wave = if compact {
        wave.w(26.)
    } else {
        row().grow(1.).w(0.).justify_end().child(wave.w_full().max_w(490.))
    };
    field.child(bar.child(wave).child(cancel).child(send).children(stop))
}

pub fn start(s: &Screen, on: &Ground) -> El {
    let name = on.lang.text(if s.voice.review() {
        "ตรวจข้อความ"
    } else {
        "พูด"
    });
    super::composer::round(on, false, &parts::icons::MIC)
        .key("voice")
        .label(name)
        .help(name)
        .help_above()
        .on_press(|s: &mut Screen| s.control(Control::Listen))
}
fn button(on: &Ground, name: impl Into<String>, action: Control) -> El {
    parts::button(on, Kind::Plain, name)
        .small()
        .on_press(move |s: &mut Screen| s.control(action))
        .build()
}
fn group() -> El {
    row().w_full().items_center().gap(10.0)
}

fn review(s: &Screen, on: &Ground) -> El {
    let lang = on.lang;
    let v = &s.voice;
    let title = v
        .target
        .and_then(|slot| s.shell.chat(slot))
        .map_or_else(|| lang.text("แชทใหม่").into(), |chat| crate::card::title(lang, chat));
    let editor = TextArea::new(&v.edit)
        .label(lang.text("ข้อความที่ถอดเสียง"))
        .width(None)
        .auto_grow(3, 8)
        .on_edit(|s: &mut Screen| &mut s.voice.edit)
        .build(&on.kit)
        .key("transcript")
        .w_full();
    let allowed = s.shell.can_send_voice(v.target);
    let send = parts::button(on, Kind::First, lang.text("ส่ง"))
        .off(!allowed || v.edit.text.trim().is_empty())
        .on_press(Screen::send_voice)
        .build()
        .key("send-voice");
    let discard = parts::button(on, Kind::Plain, lang.text("ทิ้งข้อความ"))
        .on_press(|s: &mut Screen| s.voice.discard())
        .build();
    col()
        .w_full()
        .gap(12.0)
        .child(strong(lang.text("ยังไม่ได้ส่ง · ตรวจข้อความและแชทปลายทาง"), on.ink))
        .child(
            lines(
                if lang.english() {
                    format!("Send to {title}")
                } else {
                    format!("ส่งไปที่ {title}")
                },
                on.mute,
            )
            .truncate(),
        )
        .child(editor)
        .children(v.hints().into_iter().map(|hint| {
            small(
                if lang.english() {
                    format!("Interpret {} as {}", hint.said, hint.means)
                } else {
                    format!("เข้าใจว่า {} คือ {}", hint.said, hint.means)
                },
                on.mute,
            )
        }))
        .children((!allowed).then(|| lines(lang.text("กลับไปตรวจการตั้งค่าหรือคำขออนุญาตก่อน ข้อความนี้จะยังอยู่"), on.bad)))
        .child(group().justify_end().child(discard).child(send))
}

fn preferences(s: &Screen, on: &Ground, width: f32) -> El {
    let lang = on.lang;
    let tr = |en: &'static str, th: &'static str| if lang.english() { en } else { th };
    let v = &s.voice;
    let opts = &v.settings;
    let narrow = width < 580.;
    let draw = super::setup::Draw {
        s,
        on,
        dark: on.kit.dark,
        narrow,
    };
    let (label, action) = if v.busy {
        (tr("Preparing…", "กำลังเตรียม…"), Control::Install)
    } else if v.ready {
        (lang.text("เริ่มพูด"), Control::Listen)
    } else {
        (tr("Download · 299 MB", "ดาวน์โหลด · 299 MB"), Control::Install)
    };
    let start = parts::button(on, Kind::First, label)
        .small()
        .off(v.busy)
        .on_press(move |s: &mut Screen| s.control(action))
        .build()
        .key(if v.ready { "listen" } else { "download-voice" });
    let status = if v.ready {
        tr(
            "Ready · Detects Thai and English automatically",
            "พร้อมใช้ · ตรวจจับภาษาไทยและอังกฤษอัตโนมัติ",
        )
    } else {
        tr(
            "Thai and English · Runs on this device",
            "ภาษาไทยและอังกฤษ · ถอดเสียงบนเครื่อง",
        )
    };
    let shortcut = (if narrow { col().w_full() } else { row() })
        .gap(4.)
        .children(LABELS.into_iter().enumerate().map(|(i, name)| {
            let selected = i == opts.key && !v.shortcut_error;
            el().role("button")
                .label(name)
                .focusable(true)
                .tab_always(true)
                .h(32.)
                .px(9.)
                .radius(7.)
                .center()
                .border(1., if selected { on.selection() } else { on.line })
                .fill(if selected {
                    look::toward(on.paper, on.selection(), 0.1)
                } else {
                    on.paper
                })
                .hover_fill(on.touched(on.paper))
                .on_press(move |s: &mut Screen| s.control(Control::Key(i)))
                .child(small(name, if selected { on.ink } else { on.mute }))
        }));
    let step = |symbol: &str, name: &str, limit: bool, f: fn(&mut Options)| {
        parts::button(on, Kind::Plain, symbol)
            .small()
            .off(limit)
            .on_press(move |s: &mut Screen| {
                f(&mut s.voice.settings);
                s.control(Control::Save);
            })
            .build()
            .label(name.to_string())
    };
    let pause = row()
        .items_center()
        .gap(6.)
        .child(step("−", lang.text("ลด"), opts.pause <= 500, |o| {
            o.pause = o.pause.saturating_sub(500).max(500)
        }))
        .child(el().w(68.).center().child(small(
            format!("{:.1} {}", opts.pause as f32 / 1000., tr("s", "วินาที")),
            on.ink,
        )))
        .child(step("+", lang.text("เพิ่ม"), opts.pause >= 5000, |o| {
            o.pause = (o.pause + 500).min(5000)
        }));
    let mut controls = vec![
        draw.setting(
            tr("Hold to speak", "กดค้างเพื่อพูด"),
            tr("Release to send", "ปล่อยปุ่มเพื่อส่ง"),
            shortcut,
        ),
        draw.setting(
            tr("Send after silence", "ส่งเมื่อหยุดพูด"),
            tr(
                "When using the mic button, press Esc to cancel.",
                "เมื่อกดปุ่มไมค์ กด Esc เพื่อยกเลิกได้",
            ),
            pause,
        ),
        draw.toggle(
            lang.text("อ่านคำตอบ"),
            tr("Read replies aloud in Thai", "อ่านออกเสียงภาษาไทย"),
            opts.reply,
            |s| {
                s.voice.settings.reply = !s.voice.settings.reply;
                s.control(Control::Save);
            },
        ),
    ];
    if opts.reply {
        let rate = row()
            .items_center()
            .gap(6.)
            .child(step("−", lang.text("ช้าลง"), opts.rate <= 0.75, |o| {
                o.rate = (o.rate - 0.25).max(0.75)
            }))
            .child(el().w(68.).center().child(small(format!("{}×", opts.rate), on.ink)))
            .child(step(
                "+",
                lang.text("เร็วขึ้น"),
                opts.rate >= 1.5,
                |o| o.rate = (o.rate + 0.25).min(1.5),
            ));
        controls.push(draw.setting(tr("Reading speed", "ความเร็วในการอ่าน"), "", rate));
    }
    let words = TextArea::new(&v.dictionary)
        .label(lang.text("คำใบ้"))
        .placeholder("ชีต = Google Sheets")
        .width(None)
        .auto_grow(2, 5)
        .on_edit(|s: &mut Screen| &mut s.voice.dictionary)
        .build(&on.kit);
    let save = parts::button(on, Kind::Plain, lang.text("บันทึกคำใบ้"))
        .small()
        .off(opts.words == v.dictionary.text)
        .on_press(|s: &mut Screen| {
            s.voice.settings.words.clone_from(&s.voice.dictionary.text);
            s.control(Control::Save);
        })
        .build();
    col()
        .w_full()
        .gap(16.)
        .child(draw.group("", vec![draw.setting("Lomasub-open", status, start)]))
        .child(draw.group("", controls))
        .children(
            v.shortcut_error
                .then(|| lines(lang.text("ปุ่มลัดนี้ใช้ไม่ได้ ลองเปลี่ยนปุ่มหรือกดเริ่มพูด"), on.bad)),
        )
        .child(draw.group(
            "",
            vec![col().w_full().pb(14.)
            .child(draw.setting(lang.text("คำใบ้"),lang.text("หนึ่งคู่ต่อบรรทัด เช่น ชีต = Google Sheets"),save))
            .child(words.key("voice-words").w_full())],
        ))
}

pub fn page(s: &Screen, on: &Ground, width: f32) -> El {
    let lang = on.lang;
    let v = &s.voice;
    let back = parts::button(
        on,
        Kind::Plain,
        if v.active() {
            lang.text("ยกเลิก")
        } else {
            lang.text("กลับ")
        },
    )
    .on_press(|s: &mut Screen| {
        if s.voice.active() {
            s.control(Control::Cancel);
        }
        s.voice.open = false;
    })
    .build();
    let body = if let Some(meter) = &v.meter {
        col()
            .w_full()
            .gap(18.0)
            .items_center()
            .child(meter.view(on))
            .child(button(on, lang.text("หยุดและส่ง"), Control::Finish))
    } else if v.review() {
        review(s, on)
    } else {
        preferences(s, on, width)
    };
    let content = col()
        .w_full()
        .max_w(680.0)
        .gap(18.0)
        .padding(24.0)
        .child(
            group()
                .child(text(lang.text("เสียงพูด")).font(look::HEAD).color(on.ink).grow(1.0))
                .child(back),
        )
        .child(lines(
            lang.text("ถอดเสียงบนเครื่อง ไม่บันทึกเสียง ไมค์ทำงานเฉพาะตอนฟัง"),
            on.mute,
        ))
        .children(v.error.as_ref().map(|why| lines(on.lang.text(why), on.bad)))
        .children(used(v, on))
        .children(settings_pages(v, on))
        .child(body);
    col()
        .key("voice-page")
        .w_full()
        .h_full()
        .items_center()
        .scroll(rune::ScrollSpec { stick_bottom: false })
        .child(content)
        .scroll_bar_styled(on.bar())
}
