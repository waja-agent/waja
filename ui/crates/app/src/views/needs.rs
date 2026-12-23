//! Everything that waits for an answer, from every chat. The same questions stand in their chats and on
//! the island, and each goes from all of these once `waja` has its answer.

use rune::{El, ScrollSpec, Tx, col, row, text};
use rune_kit::ScrollBar;

use super::parts::{self, icons, lines};
use super::window::Screen;
use super::{dock, side_room};
use crate::card;
use crate::chat::{Ask, Chat};
use crate::look::{self, Look};
use crate::shell::Action;
use crate::words;

/// The page itself. It takes the keyboard from a button that goes away.
pub const PAGE: &str = "needs";

/// How wide a request gets: as wide as in its chat.
const PROMPT: f32 = 720.0;

pub fn page(s: &Screen, look: &Look, (width, high): (f32, f32)) -> El {
    let lang = look.window.lang;
    let on = &look.window;
    let asked = card::asked(&s.shell);
    let choices = s
        .shell
        .chats()
        .iter()
        .filter_map(|chat| {
            let q = chat.choice.as_ref().filter(|q| !q.sent)?;
            let asks = q.prompts.iter();
            Some(
                col()
                    .key(format!("decision-{}", q.id))
                    .w_full()
                    .items_start()
                    .child(chat_link(on, chat))
                    .children(asks.map(|prompt| lines(&prompt.question, on.ink).wrap_anywhere())),
            )
        })
        .collect::<Vec<_>>();
    let count = choices.len() + asked.len();
    let says = match count {
        0 => lang.text(words::NOTHING_WAITS_MEANS).into(),
        _ if !choices.is_empty() => lang.text("เปิดแชทเพื่อเลือกคำตอบ").to_owned(),
        count => lang.waits_means(count),
    };
    let nothing = (count == 0).then(|| text(lang.text(words::NOTHING_WAITS)).font(look::HEAD).color(on.ink));
    let asks = asked
        .into_iter()
        .filter_map(|(chat, ask)| question(s, look, chat, ask, high));
    let all = col()
        .w_full()
        .px(side_room(width))
        .pt(26.0)
        .pb(40.0)
        .gap(20.0)
        .child(
            col()
                .key("head")
                .w_full()
                .gap(4.0)
                .child(
                    text(lang.text(words::NEEDS_YOU))
                        .role("heading")
                        .font(look::TITLE)
                        .color(on.ink),
                )
                .children(nothing)
                .child(lines(says, on.mute).key("means")),
        )
        .children(choices)
        .children(asks);
    col()
        .key(PAGE)
        .w_full()
        .h_full()
        .focusable(true)
        .tab_index(-1)
        .scroll(ScrollSpec { stick_bottom: false })
        .drawn_rect_into(&s.view)
        .child(all)
        .scroll_bar_styled(on.bar())
}

/// A question below the name of its chat, which leads there.
fn question(s: &Screen, look: &Look, chat: &Chat, ask: &Ask, high: f32) -> Option<El> {
    let on = &look.window;
    let question = card::question(s.shell.settings().language, chat, ask.id, &s.home, false)?;
    Some(
        col()
            .key(format!("needs-{}", ask.id))
            .w_full()
            .items_start()
            .gap(4.)
            .child(chat_link(on, chat))
            .child(dock::permission(s, look, &question, 1, high, Some(&s.view)).max_w(PROMPT)),
    )
}

fn chat_link(on: &crate::look::Ground, chat: &Chat) -> El {
    let lang = on.lang;
    let (slot, title) = (chat.slot, card::title(lang, chat));
    row()
        .role("button")
        .description(lang.text(words::OPENS_CHAT))
        .max_w_full()
        .min_h(36.0)
        .px(10.0)
        .gap(8.0)
        .items_center()
        .radius(look::radius::ROW)
        .fill(on.paper)
        .hover_fill(on.touched(on.paper))
        .press_fill(on.pressed(on.paper))
        .focusable(true)
        .tab_always(true)
        .on_press(move |s: &mut Screen, tx: &mut Tx| s.act(Action::Show { slot }, tx))
        .child(parts::icon(&icons::CHAT, on.mute))
        .child(parts::strong(&title, on.ink).truncate_middle().shrink())
}
