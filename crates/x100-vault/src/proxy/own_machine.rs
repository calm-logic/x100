use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};

use rustix::io::Errno;

pub(super) fn is_named_by(host: &str) -> bool {
    is_one_where(host, is_at)
}

pub(super) fn is_loopback(host: &str) -> bool {
    is_one_where(host, |ip| {
        let ip = plain(ip);
        ip.is_loopback() || ip.is_unspecified()
    })
}

fn is_one_where(host: &str, is_own: fn(IpAddr) -> bool) -> bool {
    let bare = host
        .trim_start_matches('[')
        .trim_end_matches(']')
        .trim_end_matches('.');
    match bare.parse::<IpAddr>() {
        Ok(ip) => is_own(ip),
        Err(_) => {
            bare.eq_ignore_ascii_case("localhost")
                || bare.to_ascii_lowercase().ends_with(".localhost")
                || is_an_odd_address(bare)
        }
    }
}

fn is_an_odd_address(host: &str) -> bool {
    let last = host.rsplit('.').next().unwrap_or(host);
    let hex = last.strip_prefix("0x").or_else(|| last.strip_prefix("0X"));
    let is_number = !last.is_empty() && last.bytes().all(|b| b.is_ascii_digit());
    is_number || hex.is_some_and(|digits| digits.bytes().all(|b| b.is_ascii_hexdigit()))
}

pub(super) fn is_at(ip: IpAddr) -> bool {
    let ip = plain(ip);
    let link_local = match ip {
        IpAddr::V4(ip) => ip.is_link_local() || ip.is_broadcast() || ip.octets()[0] == 0,
        IpAddr::V6(ip) => ip.is_unicast_link_local(),
    };
    ip.is_loopback()
        || ip.is_unspecified()
        || ip.is_multicast()
        || link_local
        || UdpSocket::bind((ip, 0)).map_or_else(|e| !says_elsewhere(&e), |_| true)
}

fn says_elsewhere(refusal: &io::Error) -> bool {
    [Errno::ADDRNOTAVAIL, Errno::AFNOSUPPORT]
        .iter()
        .any(|errno| refusal.raw_os_error() == Some(errno.raw_os_error()))
}

pub(super) fn plain(ip: IpAddr) -> IpAddr {
    let IpAddr::V6(long) = ip else {
        return ip;
    };
    if long.is_loopback() || long.is_unspecified() {
        return ip;
    }
    let [a, b, c, d, e, f, high, low] = long.segments();
    let holds_a_short_one = matches!(
        [a, b, c, d, e, f],
        [0, 0, 0, 0, 0, 0 | 0xffff] | [0x64, 0xff9b, 0, 0, 0, 0]
    );
    if !holds_a_short_one {
        return ip;
    }
    let ([w, x], [y, z]) = (high.to_be_bytes(), low.to_be_bytes());
    Ipv4Addr::new(w, x, y, z).into()
}

pub(super) async fn found_elsewhere(host: &str, port: u16) -> io::Result<Vec<SocketAddr>> {
    let bare = host.trim_start_matches('[').trim_end_matches(']');
    let found: Vec<SocketAddr> = tokio::net::lookup_host((bare, port)).await?.collect();
    if found.iter().any(|at| is_at(at.ip())) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "the name leads to the machine x100 runs on, which the proxy refuses",
        ));
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_spelling_of_this_machine_is_known() {
        for host in [
            "localhost",
            "LOCALHOST.",
            "a.localhost",
            "127.0.0.1",
            "127.0.0.1.",
            "127.1",
            "127.255.0.3",
            "2130706433",
            "0x7f000001",
            "0x7f.1",
            "0177.0.0.1",
            "0",
            "0.0.0.0",
            "169.254.169.254",
            "[::1]",
            "[::]",
            "[::ffff:127.0.0.1]",
            "[::ffff:7f00:1]",
            "[::127.0.0.1]",
            "[64:ff9b::7f00:1]",
            "[fe80::1]",
        ] {
            assert!(is_named_by(host), "{host}");
        }
    }

    #[test]
    fn a_host_elsewhere_is_not_taken_for_this_machine() {
        for host in [
            "example.com",
            "1.1.1.1",
            "4chan.org",
            "a1.b2",
            "0x.org",
            "127.0.0.1.example.com",
            "[2606:4700::1111]",
            "[::ffff:1.1.1.1]",
        ] {
            assert!(!is_named_by(host), "{host}");
        }
    }

    #[test]
    fn only_an_address_the_machine_lacks_counts_as_elsewhere() {
        for (errno, elsewhere) in [
            (Errno::ADDRNOTAVAIL, true),
            (Errno::AFNOSUPPORT, true),
            (Errno::MFILE, false),
            (Errno::NFILE, false),
            (Errno::ACCESS, false),
            (Errno::NOBUFS, false),
        ] {
            assert_eq!(says_elsewhere(&errno.into()), elsewhere, "{errno}");
        }
    }

    #[tokio::test]
    async fn a_name_that_leads_here_is_not_connected_to() {
        let refused = found_elsewhere("localhost", 80).await.unwrap_err();
        assert_eq!(refused.kind(), io::ErrorKind::PermissionDenied);
        let there = found_elsewhere("192.0.2.1", 80).await.unwrap();
        assert_eq!(there, ["192.0.2.1:80".parse().unwrap()]);
    }
}
