//! The addresses that a model writes. Its words can lie about where a link leads, so only some
//! addresses can be opened at all, and each is shown before.

use std::ops::Range;

use crate::views::parts;

/// The longest address that is opened. Nobody looks at more.
const LONGEST: usize = 2000;
/// How many characters are shown behind the name of the place, at the beginning and at the end.
const BEGINNING: usize = 100;
const END: usize = 40;

/// Whether an address can be opened: one of the web or of mail. One that names a user before its
/// place is refused, since `https://bank.com@evil.com` leads to `evil.com`.
pub fn opens(url: &str) -> bool {
    if url.len() > LONGEST || url.chars().any(|c| c.is_whitespace() || c.is_control() || turns(c)) {
        return false;
    }
    let Some((web, place)) = place(url) else {
        return false;
    };
    !place.is_empty() && !(web && url[place].contains('@'))
}

/// The address for a person to read. The name of the place it leads to is always whole, and in plain
/// letters: one that only looks like a letter of another name is told by its code, as is everywhere
/// what nobody would see. No font is asked, as an answer can be full of links.
pub fn shown(url: &str) -> String {
    let end = place(url).map_or(0, |(_, place)| place.end);
    let mut shown = String::new();
    for c in url[..end].chars() {
        add(&mut shown, c, c.is_ascii_graphic());
    }
    let rest: Vec<char> = url[end..].chars().collect();
    let long = rest.len() > BEGINNING + END;
    let (first, last) = if long {
        (&rest[..BEGINNING], &rest[rest.len() - END..])
    } else {
        (&rest[..], &rest[..0])
    };
    for c in first {
        add(&mut shown, *c, c.is_ascii_graphic() || parts::known(*c));
    }
    if long {
        shown.push('…');
    }
    for c in last {
        add(&mut shown, *c, c.is_ascii_graphic() || parts::known(*c));
    }
    shown
}

fn add(shown: &mut String, c: char, as_it_is: bool) {
    if as_it_is {
        shown.push(c);
    } else {
        shown.extend(c.escape_default());
    }
}

/// Where the name of the place stands in an address of the web or of mail, and whether it is of the
/// web. That of mail is whom it goes to.
fn place(url: &str) -> Option<(bool, Range<usize>)> {
    let (scheme, rest) = url.split_once(':')?;
    let web = match scheme.to_ascii_lowercase().as_str() {
        "http" | "https" => true,
        "mailto" => false,
        _ => return None,
    };
    let rest = if web { rest.strip_prefix("//")? } else { rest };
    let start = url.len() - rest.len();
    let end = if web {
        rest.find(['/', '?', '#', '\\'])
    } else {
        rest.find('?')
    };
    Some((web, start..end.map_or(url.len(), |at| start + at)))
}

/// The characters that change the direction of what stands behind them.
fn turns(c: char) -> bool {
    matches!(c, '\u{61c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}
