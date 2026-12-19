//! Which addresses of a text can be opened, and how they are shown before.

use waja_app::link::{opens, shown};
use waja_app::shell::Action;

use crate::drive::{Drive, brief};

const GOOD: &[&str] = &[
    "https://example.com",
    "http://127.0.0.1:8080/a?b=c#d",
    "HTTPS://Example.com/ไทย",
    "mailto:nuch@example.com?subject=hello",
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
