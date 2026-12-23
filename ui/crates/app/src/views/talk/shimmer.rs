//! Words that a band of light goes over, from the left to the right, for as long as what they tell of
//! goes on. Rune moves the band by itself, so nothing is laid out again while it goes.
//!
//! Adapted from the Working label of opencode's desktop app (MIT, Copyright (c) 2026 Anomaly).

use rune::{AnimRate, Color, Easing, El, LoopSpec, TextStyle, Transition, el, row, text};

use super::{Ground, look};

/// How wide the band is. Half of it at each side is a soft edge.
const BAND: f32 = 140.0;
/// How far it goes in a second.
const SPEED: f32 = 145.0;
/// How near to full ink muted words come in the middle of the band.
const LIT: f32 = 0.85;

/// Muted words in the light. They are still where the system asks for less motion, and where they do
/// not fit into the `room`: the light would go on over words that are cut off.
pub(super) fn words(on: &Ground, says: String, font: TextStyle, room: f32, still: bool) -> El {
    let base = text(says.clone()).key("words").font(font).color(on.mute);
    let lit = look::toward(on.mute, on.ink, LIT);
    over(base.shrink().truncate(), &says, font, lit, room, still)
}

/// The same for words that are drawn already, as `base`. `says` is what stands there.
pub(super) fn over(base: El, says: &str, font: TextStyle, lit: Color, room: f32, still: bool) -> El {
    if still {
        return base;
    }
    let wide = rune::text::measure(says, &[], font, None).0;
    if wide > room {
        return base;
    }
    row().child(base).child(band(says, font, lit, wide))
}

/// A window with soft edges that goes over the words, and in it the same words in the light. They go
/// back as fast as the window goes on, so they stay where the words are.
fn band(says: &str, font: TextStyle, lit: Color, wide: f32) -> El {
    // it begins and ends where nothing of it is seen
    let (from, to) = (-1.0, wide / BAND);
    let seconds = f64::from((wide + BAND) / SPEED);
    let slide = |from: f32, to: f32| {
        LoopSpec::slide(seconds, [from, 0.0], [to, 0.0])
            .easing(Easing::LINEAR)
            .fps(AnimRate::DEFAULT_ICON_FPS)
    };
    let part = || {
        el().absolute(0.0, 0.0)
            .w(BAND)
            .h_full()
            .transition(Transition::none())
            .instant_changes()
    };
    let words = text(says.to_string()).font(font).color(lit).absolute(0.0, 0.0);
    let window = part()
        .clip_fade_x_linear(BAND / 2.0, BAND / 2.0)
        .looping(slide(from, to))
        .child(part().looping(slide(-from, -to)).child(words));
    // the window comes from outside, and is nowhere but over the words
    el().key("light")
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .clip_x()
        .a11y_hidden()
        .inert()
        .child(window)
}
