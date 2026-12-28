//! What of the web is public. A page is asked for by a model that has read other pages, so nobody may lead it to
//! this computer, to the network around it or to the service of a cloud that hands out keys.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, UdpSocket};

use reqwest::Url;
use reqwest::dns::{Addrs, Name, Resolve, Resolving};

/// What is said of any other address.
pub const NOT_PUBLIC: &str =
    "Only a public https address can be read this way, nothing on this computer or in its network";

/// Names that stand for something near.
const NEAR: [&str; 5] = [".localhost", ".local", ".internal", ".lan", ".home.arpa"];

/// The address of a public page, as it is asked for. Where its name leads is only seen by [`Public`].
pub fn address(url: &str) -> Result<Url, String> {
    let odd = |c: char| c == '\\' || c.is_whitespace() || c.is_control();
    let parsed = (!url.contains(odd)).then(|| Url::parse(url).ok()).flatten();
    let named = |url: &Url| {
        let host = url.host_str().unwrap_or_default().trim_end_matches('.');
        let far = || host.contains('.') && !NEAR.iter().any(|near| host.ends_with(near));
        literal(url).map_or_else(far, is_public)
    };
    let mut url = parsed
        .filter(|url| url.scheme() == "https" && url.username().is_empty() && url.password().is_none())
        .filter(named)
        .ok_or(NOT_PUBLIC)?;
    url.set_fragment(None);
    Ok(url)
}

/// Finds the addresses of a name, and gives only those that are public. The connection goes to one of these, so a
/// name that leads somewhere else a moment later changes nothing.
pub(crate) struct Public;

impl Resolve for Public {
    fn resolve(&self, name: Name) -> Resolving {
        Box::pin(async move {
            let found = tokio::net::lookup_host((name.as_str(), 0)).await?;
            let found: Vec<SocketAddr> = found.filter(|at| is_public(at.ip()) && !is_near(at.ip())).collect();
            if found.is_empty() {
                return Err(NOT_PUBLIC.into());
            }
            Ok(Box::new(found.into_iter()) as Addrs)
        })
    }
}

/// Whether two addresses of the open net are in one network, as far as that can be told: what one customer is
/// given of the newer addresses, and the smallest net that is passed around of the older ones.
fn neighbours(own: IpAddr, there: IpAddr) -> bool {
    match (own, there) {
        (IpAddr::V4(own), IpAddr::V4(there)) => own.octets()[..3] == there.octets()[..3],
        (IpAddr::V6(own), IpAddr::V6(there)) => own.octets()[..7] == there.octets()[..7],
        _ => false,
    }
}

/// Whether an address is one of this computer or of the network around it, also where these have addresses of the
/// open net. The system tells from which address it would go there. Nothing is sent for that.
pub(crate) fn is_near(there: IpAddr) -> bool {
    let from: IpAddr = match there {
        IpAddr::V4(_) => Ipv4Addr::UNSPECIFIED.into(),
        IpAddr::V6(_) => Ipv6Addr::UNSPECIFIED.into(),
    };
    let own = UdpSocket::bind((from, 0)).and_then(|socket| {
        socket.connect((there, 443))?;
        socket.local_addr()
    });
    own.is_ok_and(|own| neighbours(own.ip(), there)) // without a way there, nothing is reached either
}

/// The address in the place of a name, which nobody has to find.
pub(crate) fn literal(url: &Url) -> Option<IpAddr> {
    let host = url.host_str()?.trim_end_matches('.');
    host.trim_matches(['[', ']']).parse().ok()
}

/// Whether an address is one of the open net, by the registries of IANA for special addresses.
pub(crate) fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => open(ip),
        IpAddr::V6(ip) => open_v6(ip),
    }
}

fn open(ip: Ipv4Addr) -> bool {
    !matches!(
        ip.octets(),
        [0 | 10 | 127 | 224..=255, ..]
            | [100, 64..=127, ..]
            | [169, 254, ..]
            | [172, 16..=31, ..]
            | [192, 0, 0 | 2, _]
            | [192, 88, 99, _]
            | [192, 168, ..]
            | [198, 18 | 19, ..]
            | [198, 51, 100, _]
            | [203, 0, 113, _]
    )
}

fn open_v6(ip: Ipv6Addr) -> bool {
    let inner = |high: u16, low: u16| {
        let ([a, b], [c, d]) = (high.to_be_bytes(), low.to_be_bytes());
        open(Ipv4Addr::new(a, b, c, d))
    };
    match ip.segments() {
        // an address of the older kind inside
        [0, 0, 0, 0, 0, 0xffff, high, low] | [0x64, 0xff9b, 0, 0, 0, 0, high, low] => inner(high, low),
        // tunnels, tests and examples among those that are given out
        [0x2001, 0..=0x1ff | 0xdb8, ..] | [0x2002, ..] | [0x3fff, 0..=0xfff, ..] => false,
        [first, ..] => first & 0xe000 == 0x2000,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_addresses_of_the_open_net_are_public() {
        for there in [
            "1.1.1.1",
            "172.15.0.1",
            "172.32.0.1",
            "100.63.0.1",
            "100.128.0.1",
            "192.167.1.1",
            "198.20.0.1",
            "223.255.255.1",
            "2606:4700::1111",
            "2a00:1450::1",
            "::ffff:1.1.1.1",
            "64:ff9b::101:101",
        ] {
            assert!(is_public(there.parse().unwrap()), "{there}");
        }
        for own in [
            "0.0.0.0",
            "0.1.2.3",
            "10.0.0.1",
            "100.64.0.1",
            "100.127.255.255",
            "127.0.0.1",
            "127.9.9.9",
            "169.254.169.254",
            "172.16.0.1",
            "172.31.255.255",
            "192.0.0.1",
            "192.0.2.1",
            "192.168.1.1",
            "198.18.0.1",
            "198.19.255.255",
            "198.51.100.1",
            "203.0.113.1",
            "224.0.0.1",
            "240.0.0.1",
            "255.255.255.255",
            "::",
            "::1",
            "::127.0.0.1",
            "::ffff:10.0.0.1",
            "::ffff:127.0.0.1",
            "64:ff9b::a00:1",
            "64:ff9b:1::1",
            "100::1",
            "2001::1",
            "2001:db8::1",
            "2002:a00:1::",
            "3fff::1",
            "fc00::1",
            "fd12:3456::1",
            "fe80::1",
            "fec0::1",
            "ff02::1",
        ] {
            assert!(!is_public(own.parse().unwrap()), "{own}");
        }
    }

    #[test]
    fn neighbours_are_known_by_their_addresses() {
        for (own, there, wanted) in [
            ("2a00:1:2:300::5", "2a00:1:2:300::5", true),
            ("2a00:1:2:300::5", "2a00:1:2:3ff::9", true),
            ("2a00:1:2:300::5", "2a00:1:2:400::9", false),
            ("2a00:1:2:300::5", "2606:4700::1111", false),
            ("93.1.2.3", "93.1.2.3", true),
            ("93.1.2.3", "93.1.2.200", true),
            ("93.1.2.3", "93.1.3.3", false),
            ("192.168.1.5", "1.1.1.1", false),
            ("192.168.1.5", "2606:4700::1111", false),
        ] {
            assert_eq!(
                neighbours(own.parse().unwrap(), there.parse().unwrap()),
                wanted,
                "{own} {there}"
            );
        }
        assert!(
            is_near("127.0.0.1".parse().unwrap()),
            "this computer, by what the system says"
        );
    }

    #[test]
    fn an_address_has_to_be_a_plain_one_of_a_public_page() {
        for (given, wanted) in [
            ("https://a.test", "https://a.test/"),
            ("https://A.Test:443/x?q=1#top", "https://a.test/x?q=1"),
            ("https://a.test:8443/@user/package", "https://a.test:8443/@user/package"),
            ("https://1.1.1.1/", "https://1.1.1.1/"),
            ("https://[2606:4700::1111]/", "https://[2606:4700::1111]/"),
            (
                "https://ไทย.test/ข่าว",
                "https://xn--o3cw4h.test/%E0%B8%82%E0%B9%88%E0%B8%B2%E0%B8%A7",
            ),
        ] {
            assert_eq!(address(given).unwrap().as_str(), wanted, "{given}");
        }
        for refused in [
            "",
            "a.test",
            "http://a.test/",
            "file:///etc/passwd",
            "ftp://a.test/",
            "https://",
            "https://user@a.test/",
            "https://user:word@a.test/",
            "https://a.test\\@b.test/",
            "https://a.test/a b",
            "https://a.test/\n",
            "https://localhost/",
            "https://LOCALHOST./",
            "https://app.localhost/",
            "https://router/",
            "https://printer.local/",
            "https://db.internal/",
            "https://nas.home.arpa/",
            "https://127.0.0.1/",
            "https://127.1/",
            "https://0x7f000001/",
            "https://2130706433/",
            "https://0177.0.0.1/",
            "https://10.0.0.1./",
            "https://192.168.1.1:8443/",
            "https://169.254.169.254/latest/meta-data/",
            "https://[::1]/",
            "https://[::ffff:10.0.0.1]/",
            "https://[fe80::1]/",
        ] {
            assert!(address(refused).is_err(), "{refused}");
        }
    }
}
