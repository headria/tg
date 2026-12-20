//! Where Telegram's data centres are.
//!
//! These are the addresses that a client starts from. Once connected,
//! `help.getConfig` lists the current ones.

use std::net::{Ipv4Addr, SocketAddr};

const PRODUCTION: [(i32, Ipv4Addr); 5] = [
    (1, Ipv4Addr::new(149, 154, 175, 50)),
    (2, Ipv4Addr::new(149, 154, 167, 51)),
    (3, Ipv4Addr::new(149, 154, 175, 100)),
    (4, Ipv4Addr::new(149, 154, 167, 91)),
    (5, Ipv4Addr::new(149, 154, 171, 5)),
];

const TEST: [(i32, Ipv4Addr); 3] = [
    (1, Ipv4Addr::new(149, 154, 175, 10)),
    (2, Ipv4Addr::new(149, 154, 167, 40)),
    (3, Ipv4Addr::new(149, 154, 175, 117)),
];

/// The hosts that serve each data centre to web clients.
const WEB_HOSTS: [(i32, &str); 5] = [(1, "pluto"), (2, "venus"), (3, "aurora"), (4, "vesta"), (5, "flora")];

/// The data centre that a new session starts on.
pub const DEFAULT_DC: i32 = 2;

/// The TCP address of a data centre.
pub fn tcp_address(dc_id: i32, test_mode: bool) -> Option<SocketAddr> {
    let table: &[(i32, Ipv4Addr)] = if test_mode { &TEST } else { &PRODUCTION };
    table
        .iter()
        .find(|(id, _)| *id == dc_id)
        .map(|(_, ip)| SocketAddr::from((*ip, 443)))
}

/// The HTTPS endpoint of a data centre.
pub fn https_url(dc_id: i32, test_mode: bool) -> Option<String> {
    let (_, host) = WEB_HOSTS.iter().find(|(id, _)| *id == dc_id)?;
    let path = if test_mode { "apiw_test1" } else { "apiw1" };
    Some(format!("https://{host}.web.telegram.org/{path}"))
}

/// The number that the key exchange sends for a data centre: test servers
/// are offset by 10000.
pub fn key_exchange_dc(dc_id: i32, test_mode: bool) -> i32 {
    if test_mode {
        dc_id + 10_000
    } else {
        dc_id
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses() {
        assert_eq!(tcp_address(2, false).unwrap().to_string(), "149.154.167.51:443");
        assert_eq!(tcp_address(2, true).unwrap().to_string(), "149.154.167.40:443");
        assert_eq!(tcp_address(4, true), None);
        assert_eq!(tcp_address(9, false), None);
        assert_eq!(https_url(2, false).unwrap(), "https://venus.web.telegram.org/apiw1");
        assert_eq!(https_url(1, true).unwrap(), "https://pluto.web.telegram.org/apiw_test1");
        assert_eq!(https_url(6, false), None);
        assert_eq!(key_exchange_dc(2, true), 10_002);
        assert_eq!(key_exchange_dc(2, false), 2);
    }
}
