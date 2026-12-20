//! Signs the Windows update package of a release, or checks one. The release workflow runs it; nobody who uses
//! QuicFiles needs it.
//!
//!     quicfiles-update sign  QuicFiles-0.4.0-full.nupkg 0.4.0
//!     quicfiles-update check QuicFiles-0.4.0-full.nupkg 0.4.0
//!
//! `sign` reads the private key from the environment (`SPARKLE_PRIVATE_KEY`), so that it is in no file and in no
//! list of processes, and writes the signature beside the package. Both check the result as an installed copy does.

use std::{env, fs, path::Path};

use anyhow::{Context, Result, bail};
use quicfiles_update::{UPDATE_KEY, check, package_name, sign, signature_name};

fn main() -> Result<()> {
    let args: Vec<String> = env::args().skip(1).collect();
    let [command, package, version] = args.as_slice() else {
        bail!("usage: quicfiles-update sign|check <package> <version>");
    };
    let package = Path::new(package);
    let name = package_name(version);
    if package.file_name() != Some(name.as_ref()) {
        bail!("the package of {version} is named {name}; installed copies take no other");
    }
    let file = package.with_file_name(signature_name(&name));
    match command.as_str() {
        "sign" => {
            let private =
                env::var("SPARKLE_PRIVATE_KEY").context("SPARKLE_PRIVATE_KEY is not set")?;
            fs::write(&file, sign(UPDATE_KEY, &private, package, version)? + "\n")?;
        }
        "check" => {}
        _ => bail!("sign or check, not {command}"),
    }
    let signature =
        fs::read_to_string(&file).with_context(|| format!("cannot read {}", file.display()))?;
    check(UPDATE_KEY, package, version, &signature)?;
    println!("{name} is signed as {version}, as installed copies check it.");
    Ok(())
}
