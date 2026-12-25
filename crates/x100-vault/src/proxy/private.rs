use std::net::{IpAddr, SocketAddr};

use super::own_machine::plain;

pub(super) fn named_by(host: &str) -> Vec<IpAddr> {
    let bare = host
        .trim_start_matches('[')
        .trim_end_matches(']')
        .trim_end_matches('.');
    of(bare.parse().ok())
}

pub(super) fn among(found: &[SocketAddr]) -> Vec<IpAddr> {
    of(found.iter().map(SocketAddr::ip))
}

fn of(addresses: impl IntoIterator<Item = IpAddr>) -> Vec<IpAddr> {
    let mut private: Vec<IpAddr> = addresses
        .into_iter()
        .map(plain)
        .filter(|ip| is_private(*ip))
        .collect();
    private.sort();
    private.dedup();
    private
}

fn is_private(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => {
            let [a, b, ..] = ip.octets();
            let shared_by_a_carrier = a == 100 && (64..128).contains(&b);
            ip.is_private() || shared_by_a_carrier || a >= 240
        }
        IpAddr::V6(ip) => {
            let site_local = ip.segments()[0] & 0xffc0 == 0xfec0;
            let translated_here = ip.segments()[..3] == [0x64, 0xff9b, 1];
            ip.is_unique_local() || site_local || translated_here
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_of_a_private_network_are_told_from_public_ones() {
        for host in [
            "10.0.0.1",
            "172.17.0.2",
            "172.31.255.254",
            "192.168.1.1",
            "192.168.1.1.",
            "100.64.0.1",
            "100.127.255.254",
            "240.0.0.1",
            "[fd00::1]",
            "[fc00::1]",
            "[fec0::1]",
            "[::ffff:192.168.1.1]",
            "[64:ff9b::a00:1]",
            "[64:ff9b:1::1]",
        ] {
            assert_eq!(named_by(host).len(), 1, "{host}");
        }
        for host in [
            "example.com",
            "1.1.1.1",
            "172.32.0.1",
            "192.169.0.1",
            "100.128.0.1",
            "198.18.0.1",
            "192.0.2.1",
            "[2606:4700::1111]",
            "[::ffff:1.1.1.1]",
        ] {
            assert!(named_by(host).is_empty(), "{host}");
        }
    }

    #[test]
    fn each_private_address_a_name_leads_to_is_given_once() {
        let at = |ip: &str| SocketAddr::new(ip.parse().unwrap(), 80);
        let found = [
            at("192.168.1.9"),
            at("1.1.1.1"),
            at("192.168.1.3"),
            at("::ffff:192.168.1.9"),
        ];
        let private = ["192.168.1.3", "192.168.1.9"].map(|ip| ip.parse::<IpAddr>().unwrap());
        assert_eq!(among(&found), private);
    }
}
