//! Prints where this machine can be reached for a direct transfer, and whether the router opened a port.
#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let (node, _) = quicfiles_secure::Node::bind(
        iroh::SecretKey::generate(),
        &quicfiles_secure::Listen::default(),
    )
    .await?;
    for a in node.addrs() {
        println!(
            "{a}  {}",
            if quicfiles_secure::net::is_public(a.ip()) {
                "public"
            } else {
                "this network only"
            }
        );
    }
    println!(
        "reachable from the internet: {}",
        node.reachable_from_internet()
    );
    Ok(())
}
