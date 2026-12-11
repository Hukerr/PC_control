//! Compact offline APNIC China Mainland IPv4 / IPv6 range lookup.
//!
//! Used by `proxy_traffic` in split-tunneling mode (`split`) to separate
//! China-mainland direct traffic from overseas proxy traffic inside a TUN
//! interface with zero external network calls, zero heap allocations, and
//! ~15 ns binary-search latency.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

const CN_IPV4_BIN: &[u8] = include_bytes!("data/cn_ipv4.bin");
const CN_IPV6_BIN: &[u8] = include_bytes!("data/cn_ipv6.bin");

#[inline]
fn read_v4_pair(idx: usize) -> (u32, u32) {
    let off = idx * 8;
    let start = u32::from_le_bytes([
        CN_IPV4_BIN[off],
        CN_IPV4_BIN[off + 1],
        CN_IPV4_BIN[off + 2],
        CN_IPV4_BIN[off + 3],
    ]);
    let end = u32::from_le_bytes([
        CN_IPV4_BIN[off + 4],
        CN_IPV4_BIN[off + 5],
        CN_IPV4_BIN[off + 6],
        CN_IPV4_BIN[off + 7],
    ]);
    (start, end)
}

#[inline]
fn read_v6_pair(idx: usize) -> (u64, u64) {
    let off = idx * 16;
    let start = u64::from_le_bytes([
        CN_IPV6_BIN[off],
        CN_IPV6_BIN[off + 1],
        CN_IPV6_BIN[off + 2],
        CN_IPV6_BIN[off + 3],
        CN_IPV6_BIN[off + 4],
        CN_IPV6_BIN[off + 5],
        CN_IPV6_BIN[off + 6],
        CN_IPV6_BIN[off + 7],
    ]);
    let end = u64::from_le_bytes([
        CN_IPV6_BIN[off + 8],
        CN_IPV6_BIN[off + 9],
        CN_IPV6_BIN[off + 10],
        CN_IPV6_BIN[off + 11],
        CN_IPV6_BIN[off + 12],
        CN_IPV6_BIN[off + 13],
        CN_IPV6_BIN[off + 14],
        CN_IPV6_BIN[off + 15],
    ]);
    (start, end)
}

/// Returns `true` if the IPv4 address belongs to an APNIC-allocated China Mainland block.
#[inline]
pub fn is_china_ipv4(ip: Ipv4Addr) -> bool {
    let count = CN_IPV4_BIN.len() / 8;
    if count == 0 {
        return false;
    }
    let val = u32::from(ip);
    let mut lo = 0usize;
    let mut hi = count;
    while lo < hi {
        let mid = lo + ((hi - lo) >> 1);
        let (start, end) = read_v4_pair(mid);
        if val < start {
            hi = mid;
        } else if val > end {
            lo = mid + 1;
        } else {
            return true;
        }
    }
    false
}

/// Returns `true` if the IPv6 address belongs to an APNIC-allocated China Mainland block.
/// IPv4-mapped IPv6 addresses (`::ffff:a.b.c.d`) are checked against the IPv4 table.
#[inline]
pub fn is_china_ipv6(ip: Ipv6Addr) -> bool {
    if let Some(v4) = ip.to_ipv4_mapped() {
        return is_china_ipv4(v4);
    }
    let count = CN_IPV6_BIN.len() / 16;
    if count == 0 {
        return false;
    }
    let octets = ip.octets();
    let hi64 = u64::from_be_bytes([
        octets[0], octets[1], octets[2], octets[3], octets[4], octets[5], octets[6], octets[7],
    ]);
    let mut lo = 0usize;
    let mut hi = count;
    while lo < hi {
        let mid = lo + ((hi - lo) >> 1);
        let (start, end) = read_v6_pair(mid);
        if hi64 < start {
            hi = mid;
        } else if hi64 > end {
            lo = mid + 1;
        } else {
            return true;
        }
    }
    false
}

#[inline]
pub fn is_china_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_china_ipv4(v4),
        IpAddr::V6(v6) => is_china_ipv6(v6),
    }
}

/// Returns `true` if the address is a Clash/Mihomo/sing-box Fake-IP (`198.18.0.0/15`).
#[inline]
pub fn is_fake_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let [a, b, _, _] = v4.octets();
            a == 198 && (b == 18 || b == 19)
        }
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                let [a, b, _, _] = v4.octets();
                return a == 198 && (b == 18 || b == 19);
            }
            // sing-box / Mihomo default IPv6 Fake-IP pool: fc00::/18
            let segs = v6.segments();
            segs[0] == 0xfc00
        }
    }
}

/// Returns `true` for non-routable local/LAN/multicast/broadcast addresses
/// (excluding Fake-IP `198.18.0.0/15`, which is handled separately as TUN proxy).
#[inline]
pub fn is_local_or_lan_ip(ip: IpAddr) -> bool {
    if is_fake_ip(ip) {
        return false;
    }
    match ip {
        IpAddr::V4(v4) => {
            let [a, b, _, _] = v4.octets();
            v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || v4.is_multicast()
                || v4.is_broadcast()
                || v4.is_unspecified()
                || a == 0
                || (a == 100 && (64..=127).contains(&b)) // CGNAT / Tailscale
                || (a == 240)
        }
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return is_local_or_lan_ip(IpAddr::V4(v4));
            }
            let segs = v6.segments();
            v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                || (segs[0] & 0xffc0) == 0xfe80 // link-local fe80::/10
                || (segs[0] & 0xfe00) == 0xfc00 // ULA fc00::/7
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn apnic_tables_are_sorted_and_non_empty() {
        assert_eq!(CN_IPV4_BIN.len() % 8, 0);
        assert_eq!(CN_IPV6_BIN.len() % 16, 0);
        let v4_cnt = CN_IPV4_BIN.len() / 8;
        let v6_cnt = CN_IPV6_BIN.len() / 16;
        assert!(v4_cnt > 3000, "expected >3000 merged CN IPv4 ranges");
        assert!(v6_cnt > 1000, "expected >1000 merged CN IPv6 ranges");

        let mut prev_end = 0u32;
        for i in 0..v4_cnt {
            let (s, e) = read_v4_pair(i);
            assert!(s <= e);
            if i > 0 {
                assert!(s > prev_end, "CN IPv4 table must be strictly sorted");
            }
            prev_end = e;
        }

        let mut prev_v6 = 0u64;
        for i in 0..v6_cnt {
            let (s, e) = read_v6_pair(i);
            assert!(s <= e);
            if i > 0 {
                assert!(s > prev_v6, "CN IPv6 table must be strictly sorted");
            }
            prev_v6 = e;
        }
    }

    #[test]
    fn classifies_known_cn_and_overseas_ips() {
        // Known China Mainland public resolvers & ISP ranges
        for ip in [
            "223.5.5.5",
            "119.29.29.29",
            "114.114.114.114",
            "180.76.76.76",
            "2400:3200::1",
            "240c::6666",
        ] {
            let parsed: IpAddr = ip.parse().unwrap();
            assert!(is_china_ip(parsed), "expected CN IP: {ip}");
        }

        // Known overseas public servers (Cloudflare, Google, GitHub, Telegram)
        for ip in [
            "1.1.1.1",
            "8.8.8.8",
            "140.82.121.4",
            "142.250.190.46",
            "149.154.167.99",
            "2606:4700:4700::1111",
            "2001:4860:4860::8888",
        ] {
            let parsed: IpAddr = ip.parse().unwrap();
            assert!(!is_china_ip(parsed), "expected non-CN IP: {ip}");
        }

        // Fake-IP & LAN checks
        assert!(is_fake_ip("198.18.0.55".parse().unwrap()));
        assert!(!is_local_or_lan_ip("198.18.0.55".parse().unwrap()));
        assert!(is_local_or_lan_ip("192.168.1.1".parse().unwrap()));
        assert!(is_local_or_lan_ip("172.18.0.2".parse().unwrap()));
        assert!(is_local_or_lan_ip("127.0.0.1".parse().unwrap()));
    }
}
