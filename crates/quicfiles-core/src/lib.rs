//! The sharing engine behind `quicfilesd`: one file or folder, served on localhost behind a long random
//! token and reached from the internet through a Cloudflare quick tunnel.

pub mod api;
pub mod chosen;
pub mod control;
pub mod engine;
pub mod pinned;
pub mod progress;
pub mod sealed;
pub mod server;
pub mod source;
pub mod tunnel;
pub mod util;
