//! The addresses that a model writes. Its words can lie about where a link leads, so only some
//! addresses can be opened at all, and each is shown before.

use std::ops::Range;

use crate::views::parts;

/// The longest address that is opened. Nobody looks at more.
const LONGEST: usize = 2000;
/// The longest name of a place. No name of a server may be longer.
const LONGEST_PLACE: usize = 253;
/// What stands before the path of a file, and before a name that several files have. Only Waja makes such
/// an address, of what it has found.
const FILE: &str = "waja-file:";
const FILES: &str = "waja-files:";
/// How many characters are shown behind the name of the place, at the beginning and at the end.
const BEGINNING: usize = 100;
const END: usize = 40;

/// What a link inside the app leads to, with the line that was named.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Inside<'a> {
    /// The file or folder at this whole path.
    File(&'a str, Option<u32>),
    /// One of the files of the project that have this name.
    Named(&'a str, Option<u32>),
}

impl<'a> Inside<'a> {
    /// The address of it. [`opens`] refuses it, so that no answer can write one.
    pub fn address(self) -> String {
        let (kind, name, line) = match self {
            Inside::File(path, line) => (FILE, path, line),
            Inside::Named(name, line) => (FILES, name, line),
        };
        let line = line.map(|line| line.to_string()).unwrap_or_default();
        format!("{kind}{line}:{name}")
    }

    /// What an address of [`Inside::address`] leads to.
    pub fn of(url: &'a str) -> Option<Inside<'a>> {
        let one = url.strip_prefix(FILE);
        let (line, name) = one.or_else(|| url.strip_prefix(FILES))?.split_once(':')?;
        let line = line.parse().ok();
        Some(match one {
            Some(_) => Inside::File(name, line),
            None => Inside::Named(name, line),
        })
    }

    pub fn name(self) -> &'a str {
        let (Inside::File(name, _) | Inside::Named(name, _)) = self;
        name
    }
}

/// Whether an address can be opened: one of the web or of mail. One that names a user before its
/// place is refused, since `https://bank.com@evil.com` leads to `evil.com`. So is one that Rune would
/// not open: a link that does nothing when it is pressed is none.
pub fn opens(url: &str) -> bool {
    let odd = |c: char| c.is_whitespace() || c.is_control() || turns(c) || "\\\"<>^`{|}".contains(c);
    if url.len() > LONGEST || url.chars().any(odd) || !codes_are_whole(url) {
        return false;
    }
    let Some((web, place)) = place(url) else {
        return false;
    };
    let (place, rest) = (&url[place.clone()], &url[place.end..]);
    if place.len() > LONGEST_PLACE || rest.contains(['[', ']']) {
        return false;
    }
    if web {
        is_server(place)
    } else {
        !place.is_empty() && !place.starts_with("//") && !place.contains(['[', ']'])
    }
}

/// Whether two digits stand behind each `%`, and not those of nothing at all.
fn codes_are_whole(url: &str) -> bool {
    url.split('%').skip(1).all(|behind| {
        let code = behind.as_bytes().get(..2);
        code.is_some_and(|code| code.iter().all(u8::is_ascii_hexdigit) && code != b"00")
    })
}

/// Whether this can be the name or the number of a server, with a port or without.
fn is_server(place: &str) -> bool {
    let (name, port) = match place.strip_prefix('[').and_then(|rest| rest.split_once(']')) {
        Some((number, port)) => {
            let digit = |c: char| c.is_ascii_hexdigit() || c == ':' || c == '.';
            let whole = number.contains("::") || number.split(':').count() == 8;
            if !whole || !number.chars().all(digit) {
                return false;
            }
            (number, port)
        }
        None => place.split_at(place.find(':').unwrap_or(place.len())),
    };
    let named =
        !name.is_empty() && !name.starts_with('.') && !name.contains("..") && !name.contains(['@', '%', '[', ']']);
    let digits = port.strip_prefix(':');
    let port = digits.map_or(port.is_empty(), |digits| {
        digits.bytes().all(|digit| digit.is_ascii_digit()) && digits.parse::<u16>().is_ok()
    });
    named && port
}

/// What comes up beside a link before it is pressed. The place has a line of its own: its end decides
/// where the link leads, and must not be looked for in a long address. Rune breaks a line only where a
/// word may end, so there are such places everywhere.
pub fn tip(url: &str) -> String {
    if let Some(inside) = Inside::of(url) {
        return parts::loose(&shown(inside.name()));
    }
    let (start, end) = place(url).map_or((0, 0), |(_, place)| (place.start, place.end));
    let (place, address) = (coded(&url[start..end]), shown(url));
    let begins = url[..start].len() + place.len();
    let address = match address.get(begins..) {
        // it stands above already
        Some(rest) if place.len() > END => format!("{}…{rest}", &url[..start]),
        _ => address,
    };
    parts::loose(&format!("{place}\n{address}"))
}

/// In plain letters, whatever they look like.
fn coded(place: &str) -> String {
    let mut shown = String::new();
    for c in place.chars() {
        add(&mut shown, c, c.is_ascii_graphic());
    }
    shown
}

/// The address for a person to read. The name of the place it leads to is always whole, and in plain
/// letters: one that only looks like a letter of another name is told by its code, as is everywhere
/// what nobody would see. No font is asked, as an answer can be full of links.
pub fn shown(url: &str) -> String {
    let end = place(url).map_or(0, |(_, place)| place.end);
    let mut shown = coded(&url[..end]);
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
