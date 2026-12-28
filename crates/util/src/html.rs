//! A web page as text to read: its words, with headings, lists, code, tables and links as Markdown writes them.
//! A page is written by anybody, so whatever stands there, it takes one pass.

/// What is not there to be read. A page may well be broken: what is never closed ends with the page.
const QUIET: [&str; 9] = [
    "script", "style", "svg", "noscript", "template", "iframe", "object", "audio", "video",
];
/// How deep a list is shown to be.
const DEEPEST: usize = 6;
/// A link that is longer is left out, and its words stay.
const LONGEST_LINK: usize = 2000;
/// The longest name of a sign that is looked for.
const LONGEST: usize = 10;

/// The words of a page. `address` tells where a link leads, and nothing for one that leads nowhere else. It ends
/// soon after `most` bytes: a link that is short in the page may be long here, so what comes out may be many times
/// the page. Whoever gets more than `most` knows that there was more.
pub fn text(html: &str, most: usize, address: impl Fn(&str) -> Option<String>) -> String {
    let mut page = Page::default();
    let mut rest = html;
    while let Some(at) = rest.find('<') {
        page.words(&rest[..at]);
        if page.out.len() > most {
            return page.done();
        }
        rest = &rest[at + 1..];
        if let Some(comment) = rest.strip_prefix("!--") {
            let Some(end) = comment.find("-->") else {
                return page.done();
            };
            rest = &comment[end + 3..];
            continue;
        }
        let closes = rest.starts_with('/');
        let named = &rest[usize::from(closes)..];
        if !named.starts_with(|c: char| c.is_ascii_alphabetic()) {
            if closes || rest.starts_with(['!', '?']) {
                let Some(end) = rest.find('>') else {
                    return page.done();
                };
                rest = &rest[end + 1..];
            } else {
                page.words("<");
            }
            continue;
        }
        let Some((tag, after)) = tag(named) else {
            return page.done();
        };
        rest = after;
        if closes {
            page.closes(&tag.name);
            continue;
        }
        if page.quiet.is_none() && matches!(tag.name.as_str(), "script" | "style") {
            // what stands there is no HTML
            let Some(after) = behind(rest, &tag.name) else {
                return page.done();
            };
            rest = after;
            continue;
        }
        let leads = tag.href.as_deref().and_then(&address);
        let leads = leads.filter(|leads| leads.len() <= LONGEST_LINK);
        page.opens(tag, leads);
    }
    page.words(rest);
    page.done()
}

/// What stands behind the end of a script or a style.
fn behind<'a>(rest: &'a str, name: &str) -> Option<&'a str> {
    let mut from = 0;
    while let Some(at) = rest[from..].find("</") {
        let named = from + at + 2;
        let ends = rest.as_bytes()[named..].get(..name.len());
        if ends.is_some_and(|end| end.eq_ignore_ascii_case(name.as_bytes())) {
            return tag(&rest[named..]).map(|(_, after)| after);
        }
        from = named;
    }
    None
}

struct Tag {
    name: String,
    href: Option<String>,
    /// It ends where it begins, as `<svg/>`.
    empty: bool,
}

/// The tag that begins here, and what stands behind it. Nothing where it does not end.
fn tag(text: &str) -> Option<(Tag, &str)> {
    let space = |c: char| c.is_ascii_whitespace();
    let end = text.find(|c: char| space(c) || matches!(c, '/' | '>'))?;
    let mut tag = Tag {
        name: text[..end].to_ascii_lowercase(),
        href: None,
        empty: false,
    };
    let mut rest = &text[end..];
    loop {
        let next = rest.trim_start_matches(|c: char| space(c) || c == '/');
        tag.empty = rest[..rest.len() - next.len()].ends_with('/');
        rest = next;
        if let Some(after) = rest.strip_prefix('>') {
            return Some((tag, after));
        }
        // a name may begin with `=`, and is not empty then
        let first = rest.chars().next()?.len_utf8();
        let end = first + rest[first..].find(|c: char| space(c) || matches!(c, '/' | '>' | '='))?;
        let name = &rest[..end];
        rest = rest[end..].trim_start_matches(space);
        let Some(value) = rest.strip_prefix('=') else {
            continue;
        };
        let value = value.trim_start_matches(space);
        let (value, after) = match value.chars().next()? {
            quote @ ('"' | '\'') => value[1..].split_once(quote)?,
            _ => value.split_at(value.find(|c: char| space(c) || c == '>')?),
        };
        if name.eq_ignore_ascii_case("href") && tag.href.is_none() {
            tag.href = Some(signs(value).trim().to_owned());
        }
        rest = after;
    }
}

/// How many lines an element stands apart from what is around it.
fn apart(name: &str) -> usize {
    match name {
        "title" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "p" | "ul" | "ol" | "dl" | "table" | "blockquote"
        | "hr" | "pre" => 2,
        "div" | "section" | "article" | "main" | "header" | "footer" | "nav" | "aside" | "li" | "dt" | "dd" | "tr"
        | "form" | "fieldset" | "figure" | "figcaption" | "address" | "details" | "summary" | "option" | "body" => 1,
        _ => 0,
    }
}

fn level(name: &str) -> Option<usize> {
    match name.as_bytes() {
        [b'h', n @ b'1'..=b'6'] => Some(usize::from(n - b'0')),
        _ => None,
    }
}

#[derive(Default)]
struct Page {
    out: String,
    /// What comes before the next word: new lines or a space, and the mark of a heading or of a point of a list.
    lines: usize,
    space: bool,
    mark: String,
    /// The element that is not read now, and how often it stands in itself.
    quiet: Option<(String, usize)>,
    /// Where a link leads, and where its words begin once there are some.
    link: Option<(String, Option<usize>)>,
    lists: usize,
    pre: usize,
    code: usize,
    /// How many cells of this row have begun. Nothing outside of a row.
    cells: Option<usize>,
}

impl Page {
    fn words(&mut self, raw: &str) {
        if self.quiet.is_some() || raw.is_empty() {
            return;
        }
        for c in signs(raw).chars() {
            match c {
                // those that turn the direction of the text around, and those that nobody sees
                '\u{ad}' | '\u{200b}' | '\u{feff}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' => {}
                '\n' | '\t' if self.pre > 0 => self.out.push(c),
                '\u{a0}' if self.pre > 0 => self.out.push(' '),
                c if c.is_ascii_whitespace() || c == '\u{a0}' => {
                    if self.pre == 0 {
                        self.space = true;
                    } else if c == ' ' {
                        self.out.push(c);
                    }
                }
                c if c.is_control() => {}
                c => {
                    self.begin();
                    self.out.push(c);
                }
            }
        }
    }

    /// Writes what comes before a word.
    fn begin(&mut self) {
        if self.pre == 0 && !self.out.is_empty() {
            match self.lines {
                0 if self.space => self.out.push(' '),
                0 => {}
                lines => self.out.extend(std::iter::repeat_n('\n', lines)),
            }
        }
        self.lines = 0;
        self.space = false;
        self.out.push_str(&std::mem::take(&mut self.mark));
        if let Some((_, start @ None)) = &mut self.link {
            *start = Some(self.out.len());
        }
    }

    fn part(&mut self, lines: usize) {
        if self.pre > 0 {
            if !self.out.ends_with('\n') {
                self.out.push('\n');
            }
        } else if self.cells.is_some_and(|cells| cells > 0) {
            self.space = true; // a row is one line
        } else {
            self.lines = self.lines.max(lines);
        }
    }

    fn opens(&mut self, tag: Tag, leads: Option<String>) {
        let name = tag.name.as_str();
        if let Some((quiet, depth)) = &mut self.quiet {
            *depth += usize::from(quiet == name && !tag.empty);
            return;
        }
        if QUIET.contains(&name) {
            if !tag.empty {
                self.quiet = Some((tag.name, 1));
            }
            return;
        }
        if name == "tr" {
            self.cells = None;
        }
        let lines = apart(name);
        if lines > 0 {
            self.part(lines);
        }
        match name {
            "a" => {
                self.ends_link();
                self.link = leads.filter(|_| self.pre == 0).map(|leads| (leads, None));
            }
            "br" if self.pre > 0 => self.out.push('\n'),
            "br" if self.cells.is_some_and(|cells| cells > 0) => self.space = true,
            "br" => self.lines = (self.lines + 1).min(2),
            "ul" | "ol" => self.lists += 1,
            "li" => {
                let deep = self.lists.clamp(1, DEEPEST) - 1;
                self.mark = format!("{}- ", "  ".repeat(deep));
            }
            "tr" => self.cells = Some(0),
            "td" | "th" => {
                let cells = self.cells.unwrap_or(0);
                if cells > 0 {
                    self.space = !self.out.ends_with(['\n', ' ']);
                    self.begin();
                    self.out.push('|');
                    self.space = true;
                }
                self.cells = Some(cells + 1);
            }
            "pre" => {
                if self.pre == 0 {
                    self.begin();
                    self.out.push_str("```\n");
                }
                self.pre += 1;
            }
            "code" if self.pre == 0 => {
                self.begin();
                self.out.push('`');
                self.code += 1;
            }
            _ => {
                if let Some(level) = level(name) {
                    self.mark.push_str(&"#".repeat(level));
                    self.mark.push(' ');
                }
            }
        }
    }

    fn closes(&mut self, name: &str) {
        if let Some((quiet, depth)) = &mut self.quiet {
            *depth -= usize::from(quiet == name);
            if *depth == 0 {
                self.quiet = None;
            }
            return;
        }
        match name {
            "a" => self.ends_link(),
            "ul" | "ol" => self.lists = self.lists.saturating_sub(1),
            "table" => self.cells = None,
            "code" if self.pre == 0 && self.code > 0 => {
                self.code -= 1;
                self.out.push('`');
            }
            "pre" => {
                if self.pre == 1 {
                    self.part(1);
                    self.out.push_str("```");
                }
                self.pre = self.pre.saturating_sub(1);
            }
            _ => {}
        }
        if name == "li" || level(name).is_some() {
            self.mark.clear(); // there was nothing in it
        }
        let lines = apart(name);
        if lines > 0 {
            self.part(lines);
        }
    }

    fn ends_link(&mut self) {
        let Some((leads, Some(start))) = self.link.take() else {
            return;
        };
        let words = self.out.split_off(start);
        let words: Vec<&str> = words.split_whitespace().collect();
        self.out.push_str(&format!("[{}]({leads})", words.join(" ")));
    }

    fn done(mut self) -> String {
        self.ends_link();
        if self.pre > 0 {
            self.part(1);
            self.out.push_str("```");
        }
        self.out
    }
}

/// A text with its signs written out: `&lt;` is `<`. What is no sign stays as it is.
fn signs(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at + 1..];
        let name = rest.bytes().take(LONGEST + 1).position(|b| b == b';');
        match name.and_then(|end| Some((sign(&rest[..end])?, end))) {
            Some((sign, end)) => {
                out.push(sign);
                rest = &rest[end + 1..];
            }
            None => out.push('&'),
        }
    }
    out.push_str(rest);
    out
}

fn sign(name: &str) -> Option<char> {
    if let Some(number) = name.strip_prefix('#') {
        let code = match number.strip_prefix(['x', 'X']) {
            Some(hex) => u32::from_str_radix(hex, 16),
            None => number.parse(),
        };
        let sign = char::from_u32(code.ok()?).filter(|c| *c != '\0');
        return Some(sign.unwrap_or(char::REPLACEMENT_CHARACTER));
    }
    Some(match name {
        "lt" => '<',
        "gt" => '>',
        "amp" => '&',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => '\u{a0}',
        "copy" => '©',
        "reg" => '®',
        "trade" => '™',
        "mdash" => '—',
        "ndash" => '–',
        "hellip" => '…',
        "lsquo" => '‘',
        "rsquo" => '’',
        "ldquo" => '“',
        "rdquo" => '”',
        "laquo" => '«',
        "raquo" => '»',
        "bull" => '•',
        "middot" => '·',
        "times" => '×',
        "larr" => '←',
        "rarr" => '→',
        "sect" => '§',
        "para" => '¶',
        "check" => '✓',
        "deg" => '°',
        "euro" => '€',
        "pound" => '£',
        "yen" => '¥',
        "shy" => '\u{ad}',
        "zwnj" => '\u{200c}',
        "zwj" => '\u{200d}',
        _ => return None,
    })
}
