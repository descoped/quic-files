//! The endpoint: direct connections only. No relay server, no address lookup service; nothing outside the
//! two machines takes part, except the sender's own router when it is asked to open a port.

use std::{
    net::{IpAddr, SocketAddr},
    num::NonZeroU16,
    time::Duration,
};

use anyhow::{Context, Result, bail};
use iroh::{Endpoint, RelayMode, SecretKey, endpoint::presets};

use crate::{ALPN, ALPN_PAIR, ALPN_PUSH};

/// An endpoint with `secret` as its key: a machine's own key, or one made for one transfer, so that two
/// transfers cannot be linked to each other. `port`, when given, is the UDP port to listen on (one forwarded
/// in the router, or the machine's usual one); otherwise any free port.
pub async fn endpoint(secret: SecretKey, port: Option<u16>) -> Result<Endpoint> {
    let mut builder = Endpoint::builder(presets::Minimal)
        .secret_key(secret)
        .relay_mode(RelayMode::Disabled)
        .clear_address_lookup()
        .alpns(vec![ALPN.to_vec(), ALPN_PAIR.to_vec(), ALPN_PUSH.to_vec()]);
    if let Some(port) = port {
        builder = builder
            .bind_addr(SocketAddr::from(([0, 0, 0, 0], port)))?
            .bind_addr(SocketAddr::from(([0u16; 8], port)))?;
    }
    builder.bind().await.with_context(|| match port {
        Some(port) => format!("cannot listen on UDP port {port}; is it in use?"),
        None => "cannot open a network endpoint".into(),
    })
}

/// Where an endpoint can be reached, and the port the router opened for it, kept open while this lives.
pub struct Reach {
    pub addrs: Vec<SocketAddr>,
    /// Dropping it gives the port back to the router.
    _mapping: portmapper::Client,
}

impl Reach {
    /// Whether anyone outside this network can reach these addresses.
    pub fn from_internet(&self) -> bool {
        self.addrs.iter().any(|a| is_public(a.ip()))
    }
}

/// The addresses the endpoint can be reached at: those of this machine, and a port on the router, which is
/// asked to open one (UPnP, NAT-PMP or PCP). This asks only the router; nothing outside the network.
/// iroh asks the router only when it uses relays, so with relays off this does it itself.
/// `public`, when given, is an address the owner knows reaches this machine, such as the router's public
/// address with a port forwarded here; it is put first.
pub async fn reach(ep: &Endpoint, public: Option<SocketAddr>) -> Result<Reach> {
    let mapping = portmapper::Client::default();
    if let Some(port) = ep
        .bound_sockets()
        .iter()
        .find(|a| a.is_ipv4())
        .and_then(|a| NonZeroU16::new(a.port()))
    {
        mapping.update_local_port(port);
        mapping.procure_mapping();
    }
    let mut external = mapping.watch_external_address();
    let opened = tokio::time::timeout(Duration::from_secs(5), external.wait_for(Option::is_some))
        .await
        .ok()
        .and_then(|r| r.ok().and_then(|a| *a));

    let mut addrs: Vec<SocketAddr> = ep.addr().ip_addrs().copied().collect();
    if let Some(opened) = opened {
        addrs.insert(0, SocketAddr::V4(opened));
    }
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
    Ok(Reach {
        addrs,
        _mapping: mapping,
    })
}

/// An address the whole internet can route to: not private, not link-local, not loopback.
pub fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            !(v4.is_private() || v4.is_loopback() || v4.is_link_local() || v4.is_unspecified()
                // Carrier-grade NAT, 100.64.0.0/10: shared, not reachable from outside.
                || (v4.octets()[0] == 100 && (v4.octets()[1] & 0xc0) == 64))
        }
        IpAddr::V6(v6) => {
            let first = v6.segments()[0];
            // Global unicast is 2000::/3; unique-local (fc00::/7) and link-local are not reachable.
            (first & 0xe000) == 0x2000
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tells_public_addresses_from_private_ones() {
        for public in ["203.0.113.10", "2001:db8::1"] {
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
        ] {
            assert!(!is_public(private.parse().unwrap()), "{private}");
        }
    }
}
