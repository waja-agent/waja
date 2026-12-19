//! The address of a provider, as the user types it. It stands on a command line of `waja`, so nothing
//! secret may be in it.

use crate::words;

/// What `waja` puts in place of something secret when it shows an address.
const HIDDEN: &str = "[hidden]";

/// The address as `waja` takes it, or why it cannot be used.
pub fn checked(typed: &str) -> Result<String, &'static str> {
    let typed = typed.trim();
    if typed.is_empty() {
        return Err(words::ADDRESS_EMPTY);
    }
    let (scheme, rest) = typed.split_once("://").ok_or(words::ADDRESS_SCHEME)?;
    let scheme = scheme.to_ascii_lowercase();
    if !["http", "https"].contains(&scheme.as_str()) {
        return Err(words::ADDRESS_SCHEME);
    }
    if rest.contains(HIDDEN) {
        return Err(words::ADDRESS_HIDDEN);
    }
    let place = place(rest);
    if place.contains('@') {
        return Err(words::ADDRESS_USER);
    }
    // what is behind a `?` may be a key, and `waja` puts its own words there
    let odd = |c: char| matches!(c, '?' | '#' | '\\') || !(c.is_alphanumeric() || c.is_ascii_graphic());
    if rest.contains(odd) {
        return Err(words::ADDRESS_ODD);
    }
    if host(place).is_empty() {
        return Err(words::ADDRESS_SCHEME);
    }
    Ok(format!("{scheme}://{rest}"))
}

/// Whether what is sent there can be read on its way: it is not encrypted, and it leaves this computer
/// and the network around it. Where that is not clear, it counts as if it did.
pub fn is_open(url: &str) -> bool {
    let Some((scheme, rest)) = url.trim().split_once("://") else {
        return false;
    };
    let host = host(place(rest)).to_ascii_lowercase();
    scheme.eq_ignore_ascii_case("http") && !host.is_empty() && !is_near(host.trim_end_matches('.'))
}

/// Where an address leads to, whatever the path: how it is reached, the computer and the port. Two that
/// are equal are the same place for a key.
pub fn origin(url: &str) -> String {
    let Some((scheme, rest)) = url.trim().split_once("://") else {
        return String::new();
    };
    let scheme = scheme.to_ascii_lowercase();
    let place = place(rest);
    let place = place.rsplit_once('@').map_or(place, |(_, place)| place).to_lowercase();
    let usual = if scheme == "https" { ":443" } else { ":80" };
    format!("{scheme}://{}", place.strip_suffix(usual).unwrap_or(&place))
}

/// The name of the computer with what stands around it, from what is behind the `://`.
fn place(rest: &str) -> &str {
    rest.split(['/', '?', '#', '\\']).next().unwrap_or_default()
}

/// The name of the computer alone. One in numbers with colons stands between brackets.
fn host(place: &str) -> &str {
    let host = place.rsplit_once('@').map_or(place, |(_, host)| host);
    match host.find(']') {
        Some(end) if host.starts_with('[') => &host[..=end],
        _ => host.split(':').next().unwrap_or_default(),
    }
}

/// Whether a computer is this one or one of the network around it.
fn is_near(host: &str) -> bool {
    if let Some(number) = host.strip_prefix('[') {
        let first = number.split(':').next().unwrap_or_default();
        let first = u16::from_str_radix(first, 16).unwrap_or_default();
        return number == "::1]" || matches!(first, 0xfc00..=0xfdff | 0xfe80..=0xfebf);
    }
    match numbers(host) {
        Some([0, 0, 0, 0] | [10 | 127, ..] | [169, 254, ..] | [172, 16..=31, ..] | [192, 168, ..]) => true,
        Some(_) => false,
        // a name without a dot is one of the own network, unless it is a number in disguise
        None if !host.contains('.') => host.starts_with(|c: char| c.is_alphabetic()),
        None => host.ends_with(".localhost") || host.ends_with(".local"),
    }
}

/// The four numbers of an address such as `192.168.1.20`. One with a zero in front can mean another
/// number, so it counts as none.
fn numbers(host: &str) -> Option<[u8; 4]> {
    let number = |part: &str| {
        let plain = part.bytes().all(|b| b.is_ascii_digit()) && (part == "0" || !part.starts_with('0'));
        part.parse().ok().filter(|_| plain)
    };
    let all: Option<Vec<u8>> = host.split('.').map(number).collect();
    all?.try_into().ok()
}
