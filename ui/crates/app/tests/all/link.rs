//! Which addresses of a text can be opened, and how they are shown before.

use waja_app::link::{opens, shown, tip};
use waja_app::shell::Action;

use crate::drive::{Drive, brief};
use crate::shell_random::Dice;

const GOOD: &[&str] = &[
    "https://example.com",
    "http://127.0.0.1:8080/a?b=c#d",
    "HTTPS://Example.com/ไทย",
    "mailto:nuch@example.com?subject=hello%20you",
    "http://[::1]:8080/",
    "https://example.com?q=1:2@3",
];

const BAD: &[&str] = &[
    "",
    "example.com",
    "/etc/hosts",
    "#top",
    "file:///etc/hosts",
    "javascript:alert(1)",
    "data:text/html,x",
    "x-apple.systempreferences:com.apple.preference.security",
    "vscode://file/etc/hosts",
    "tel:191",
    "https:example.com",
    "https://",
    "https:///etc/hosts",
    "mailto:",
    "https://example.com/a b",
    "https://example.com/\u{202e}gpj.exe",
    "https://example.com/\n",
    // what stands before the @ looks like the place it goes to
    "https://google.com@evil.example/a",
    "https://google.com:80@evil.example",
    // Rune opens none of these, and a browser may read the first one otherwise than a person does
    "https://bank.com\\@evil.example/",
    "https://example.com/\"",
    "https://example.com/<b>",
    "https://example.com/^",
    "https://example.com/{a}",
    "https://example.com/a|b",
    "https://example.com/`",
    "https://example.com/100%",
    "https://example.com/%2",
    "https://example.com/%zz",
    "https://example.com/%00",
    "https://example.com/[a]",
    "https://[::1",
    "https://[a]/",
    "https://a[b]/",
    "https://a..example/",
    "https://.example/",
    "https://a%2eb.example/",
    "https://example.com:/",
    "https://example.com:99999/",
    "https://example.com:+80/",
    "mailto://example.com",
    "mailto:a@[b]",
];

#[test]
fn only_addresses_of_the_web_and_of_mail_are_opened() {
    for url in GOOD {
        assert!(opens(url), "{url}");
    }
    for url in BAD {
        assert!(!opens(url), "{url:?}");
    }
    assert!(
        !opens(&format!("https://example.com/{}", "a".repeat(3000))),
        "nobody reads that"
    );
}

#[test]
fn the_shell_opens_no_other_address_either() {
    let mut d = Drive::new();
    for url in GOOD {
        let effects = d.act(Action::OpenLink { url: url.to_string() });
        assert_eq!(brief(&effects), [format!("link {url}")]);
    }
    for url in BAD {
        assert!(d.act(Action::OpenLink { url: url.to_string() }).is_empty(), "{url:?}");
    }
}

#[test]
fn an_address_is_shown_with_the_place_it_goes_to() {
    assert_eq!(shown("https://example.com/a"), "https://example.com/a");
    assert_eq!(shown("https://example.com/ไทย?q=ที่นี่"), "https://example.com/ไทย?q=ที่นี่");
    // this is not the a of apple.com, and nobody can see that
    assert_eq!(shown("https://\u{430}pple.com/a"), "https://\\u{430}pple.com/a");
    assert_eq!(
        shown("mailto:\u{430}@b.c?subject=ไทย"),
        "mailto:\\u{430}@b.c?subject=ไทย"
    );
    // a character that draws nothing is told by its code
    assert_eq!(shown("https://example.com/\u{3164}a"), "https://example.com/\\u{3164}a");
    let host = format!("{}.example", "very-long-name.".repeat(12).trim_end_matches('.'));
    let long = shown(&format!("https://{host}/{}/end", "a".repeat(1500)));
    assert!(long.starts_with(&format!("https://{host}/")), "{long}");
    assert!(long.ends_with("/end") && long.contains('…'), "{long}");
    assert!(long.chars().count() < 450, "{}", long.chars().count());
}

/// What can be pressed is opened: Rune has a check of its own, and one that it refuses would do nothing.
#[test]
fn rune_refuses_nothing_that_can_be_opened() {
    let mut rt = rune::Runtime::new((), |_: &(), _| rune::el(), (100.0, 100.0), rune::Env::new(false, 1.0));
    let mut dice = Dice(7);
    let parts = [
        "http:",
        "https:",
        "mailto:",
        "HTTPS:",
        "//",
        "/",
        "a",
        "b.c",
        "example.com",
        "%",
        "%41",
        "%0",
        "\\",
        "@",
        ":",
        ":80",
        ":0",
        "[",
        "]",
        "::1",
        "[::1]",
        "?",
        "#",
        "&",
        "=",
        ".",
        "..",
        "-",
        "_",
        "~",
        "|",
        "\"",
        "<",
        "ไทย",
        "é",
        "'",
        "(",
        ")",
        ";",
        ",",
        "!",
        "*",
        "+",
        "$",
        " ",
        "\u{202e}",
        "{",
        "`",
        "^",
    ];
    let mut opened = 0;
    for round in 0..200_000 {
        let mut url = String::new();
        if round % 2 == 0 {
            url.push_str(
                dice.pick(&["https://", "http://", "mailto:", "https://example.com/"])
                    .unwrap(),
            );
        }
        for _ in 0..1 + dice.roll(5) {
            url.push_str(dice.pick(&parts).unwrap());
        }
        if opens(&url) {
            opened += 1;
            let asked = url.clone();
            rt.update(move |_, tx| {
                let result = tx.open_url(&asked);
                assert!(result.is_ok(), "{asked}: {result:?}");
            });
        }
    }
    assert!(opened > 5_000, "{opened}");
}

/// The end of its name decides where an address leads, so the name has a line of its own.
#[test]
fn the_tip_begins_with_the_whole_place() {
    let words = |url: &str| tip(url).replace('\u{200b}', "");
    assert_eq!(words("https://example.com/a"), "example.com\nhttps://example.com/a");
    assert_eq!(
        words("http://example.com:8080"),
        "example.com:8080\nhttp://example.com:8080"
    );
    assert_eq!(words("mailto:a@b.c?subject=x"), "a@b.c\nmailto:a@b.c?subject=x");
    let host = format!("bank.com.{}evil.example", "a".repeat(50) + ".");
    let said = words(&format!("https://{host}/{}", "b".repeat(500)));
    let (place, address) = said.split_once('\n').expect("two lines");
    assert_eq!(place, host);
    assert!(address.chars().count() < 260, "{address}");
    // nobody reads a name that no place can have
    assert!(!opens(&format!(
        "https://{}.example/",
        "a.".repeat(130).trim_end_matches('.')
    )));
    assert!(!opens(&format!("mailto:{}@b.c", "a".repeat(300))));
}
