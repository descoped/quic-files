//! The sharing engine behind `quicfilesd`: one file or folder, served on localhost behind a long random
//! token and reached from the internet through a Cloudflare quick tunnel; or, as a network link, served
//! over HTTPS on this machine's network address for a device on the same network with only curl.

pub mod api;
pub mod chosen;
mod claims;
pub mod control;
pub mod engine;
pub mod follow;
pub mod network;
pub mod pinned;
pub mod progress;
pub mod sealed;
pub mod server;
pub mod source;
pub mod tunnel;
pub mod util;
