//! The endpoint: direct connections only. No relay server, no address lookup service, and no port opened
//! in the router: nothing outside the two machines takes part. So direct transfers work within one network
//! (a home or office network, or a company VPN) and no further, unless the owner has forwarded a port by
//! hand and given the public address ([`Scope::Internet`]).

use std::net::{IpAddr, SocketAddr};

use anyhow::{Context, Result, bail};
use iroh::{Endpoint, RelayMode, SecretKey, endpoint::presets};

use crate::{ALPN, ALPN_PAIR, ALPN_PUSH};

/// An endpoint with `secret` as its key: a machine's own key, or one made for one transfer, so that two
/// transfers cannot be linked to each other. `port`, when given, is the UDP port to listen on (one forwarded
/// in the router, or the machine's usual one); otherwise any free port. With `loopback`, it listens on
/// 127.0.0.1 only, which no other machine can reach: for tests.
pub async fn endpoint(secret: SecretKey, port: Option<u16>, loopback: bool) -> Result<Endpoint> {
    let mut builder = Endpoint::builder(presets::Minimal)
        .secret_key(secret)
        .relay_mode(RelayMode::Disabled)
        .clear_address_lookup()
        .alpns(vec![ALPN.to_vec(), ALPN_PAIR.to_vec(), ALPN_PUSH.to_vec()]);
    if loopback {
        builder = builder.bind_addr(SocketAddr::from(([127, 0, 0, 1], port.unwrap_or(0))))?;
    } else if let Some(port) = port {
        builder = builder
            .bind_addr(SocketAddr::from(([0, 0, 0, 0], port)))?
            .bind_addr(SocketAddr::from(([0u16; 8], port)))?;
    }
    builder.bind().await.with_context(|| match port {
        Some(port) => format!("cannot listen on UDP port {port}; is it in use?"),
        None => "cannot open a network endpoint".into(),
    })
}

/// Who may connect to the direct port.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    /// Machines on this network only: private addresses (home, office, a company VPN), never the internet.
    /// The default; nothing is opened in the router.
    LocalNetwork,
    /// Anyone who can reach the port, because the owner forwarded it in the router by hand.
    Internet,
}

impl Scope {
    /// Whether a connection from `ip` is let in. Anything else is dropped unanswered, before the handshake.
    pub fn admits(self, ip: IpAddr) -> bool {
        self == Scope::Internet || !is_public(ip.to_canonical())
    }
}

/// Where an endpoint can be reached, and by whom.
pub struct Reach {
    pub addrs: Vec<SocketAddr>,
    pub scope: Scope,
}

impl Reach {
    /// Whether anyone outside this network can reach these addresses.
    pub fn from_internet(&self) -> bool {
        self.scope == Scope::Internet
    }
}

/// The addresses the endpoint can be reached at. Within the local network: this machine's private
/// addresses only; a public one (such as a global IPv6 address) is left out of transfer keys, and connections
/// from it are refused. `public`, when given, is an address the owner knows reaches this machine (the
/// router's public address with a port forwarded here by hand): it opens the endpoint to the internet and
/// is put first.
pub fn reach(ep: &Endpoint, public: Option<SocketAddr>) -> Result<Reach> {
    let scope = if public.is_some() {
        Scope::Internet
    } else {
        Scope::LocalNetwork
    };
    let mut addrs: Vec<SocketAddr> = ep
        .addr()
        .ip_addrs()
        .copied()
        .filter(|a| scope.admits(a.ip()))
        .collect();
    if let Some(public) = public {
        addrs.insert(0, public);
    }
    // Public addresses first; loopback last, as it reaches only this machine (for testing).
    addrs.sort_by_key(|a| (!is_public(a.ip()), a.ip().is_loopback()));
    let mut seen = std::collections::HashSet::new();
    addrs.retain(|a| seen.insert(*a));
    if addrs.is_empty() {
        bail!("this machine has no network address to be reached at");
    }
    Ok(Reach { addrs, scope })
}

pub use quicfiles_core::util::is_public;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tells_public_addresses_from_private_ones() {
        // Fails closed: an IPv6 address is public unless it is one of the few kinds that stay on this
        // network, so NAT64 (an internet host's IPv4 address inside IPv6) is public too.
        for public in [
            "203.0.113.10",
            "2001:db8::1",
            "64:ff9b::203.0.113.10",
            "::ffff:203.0.113.10",
            "4000::1",
        ] {
            assert!(is_public(public.parse().unwrap()), "{public}");
        }
        for private in [
            "192.168.1.10",
            "10.0.0.1",
            "100.70.1.1",
            "127.0.0.1",
            "fde4:1ad0::1",
            "fe80::1",
            "::1",
            "::ffff:192.168.1.10",
            // Group and broadcast addresses reach no single machine: never a forwarded address.
            "224.0.0.1",
            "239.255.255.250",
            "255.255.255.255",
            "ff02::1",
            "ff0e::1",
        ] {
            assert!(!is_public(private.parse().unwrap()), "{private}");
        }
    }

    #[test]
    fn the_local_network_lets_in_no_one_from_outside() {
        let local = Scope::LocalNetwork;
        for inside in [
            "192.168.1.10",
            "10.2.3.4",
            "100.70.1.1",
            "127.0.0.1",
            "fd00::5",
            "fe80::1",
            "::ffff:192.168.1.10",
        ] {
            assert!(local.admits(inside.parse().unwrap()), "{inside}");
        }
        for outside in [
            "203.0.113.10",
            "2001:db8::1",
            "::ffff:203.0.113.10",
            "64:ff9b::203.0.113.10",
        ] {
            assert!(!local.admits(outside.parse().unwrap()), "{outside}");
            assert!(
                Scope::Internet.admits(outside.parse().unwrap()),
                "{outside}"
            );
        }
    }
}
