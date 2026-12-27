mod agents;
mod background;
mod card;
mod chat;
mod demo;
mod drive;
mod held;
mod island;
mod island_view;
mod link;
mod look;
mod market;
mod nested;
mod parts;
mod plans;
mod port;
mod room;
mod rules;
mod schedule;
mod setup;
mod shell;
mod shell_random;
mod shell_renew;
mod shell_words;
mod still;
mod structure;
mod window;

/// Exercise the real key and clipboard requests without touching the system pasteboard.
mod clipboard {
    use rune::{ClipboardContent, Key, KeyEvent, Mods, Runtime};

    pub fn chord<S: 'static>(rt: &mut Runtime<S>, key: char) {
        rt.key(KeyEvent {
            key: Key::Command(key),
            mods: Mods {
                cmd: true,
                ..Mods::default()
            },
        });
        rt.frame(1.0 / 60.0);
    }

    pub fn replace<S: 'static>(rt: &mut Runtime<S>, text: &str) {
        chord(rt, 'a');
        chord(rt, 'v');
        let requests = rt.take_paste_requests();
        assert_eq!(requests.len(), 1, "one paste per keystroke");
        assert!(rt.complete_paste(requests[0].id, Some(ClipboardContent::new(text))));
        rt.frame(1.0 / 60.0);
        rt.frame(1.0 / 60.0);
    }

    pub fn round_trip<S: 'static>(rt: &mut Runtime<S>, text: &str) {
        replace(rt, text);
        chord(rt, 'a');
        chord(rt, 'c');
        assert_eq!(rt.take_copy_request().as_deref(), Some(text));
    }
}
