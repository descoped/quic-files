//! The signature of an update of QuicFiles for Windows. The release workflow signs each update package (see
//! `main.rs`), and the installed app takes no package whose signature does not check out. Both sides use what is
//! here, so they cannot disagree on what is signed.
//!
//! Velopack, which installs the updates, checks a package only against a checksum in the release's own feed:
//! whoever can publish a release can change both. The signature needs the update key, which is not in the
//! release. It is the key that signs the Mac app's updates (Sparkle's, Ed25519).
//!
//! Signed are the version and the package's SHA-256 together, so an older package, genuinely signed, cannot be
//! offered again under a newer version. The first line says what the signature is for: the key signs other
//! things too, and no signature of one can stand for another.

use std::{fs::File, io::Read, path::Path};

use anyhow::{Context, Result, bail};
use data_encoding::{BASE64, HEXLOWER};
use ring::signature::{ED25519, Ed25519KeyPair, UnparsedPublicKey};
use sha2::{Digest, Sha256};

/// The public half of an update key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PublicKey(pub [u8; 32]);

/// The key that signs QuicFiles' updates: `SPARKLE_PUBLIC_KEY` in `macos-app/Developer.xcconfig` (a test holds the
/// two together). An installed copy trusts no other, so changing it cuts off every copy installed before.
pub const UPDATE_KEY: PublicKey = PublicKey([
    0x12, 0x05, 0xe1, 0xac, 0x08, 0x3c, 0x8c, 0xd5, 0xfe, 0xb7, 0x59, 0xa4, 0x6f, 0x45, 0x5a, 0xde,
    0xb2, 0x49, 0xc2, 0x39, 0xcf, 0x86, 0x34, 0x4e, 0x94, 0x92, 0x1d, 0x94, 0x80, 0x13, 0xc6, 0xd3,
]);

/// The name of the update package of `version`, as Velopack packs it.
pub fn package_name(version: &str) -> String {
    format!("QuicFiles-{version}-full.nupkg")
}

/// The name of the file beside a package that holds its signature.
pub fn signature_name(package: &str) -> String {
    format!("{package}.sig")
}

/// The SHA-256 of a file, in lower-case hexadecimal.
pub fn sha256(file: &Path) -> Result<String> {
    let mut reader = File::open(file).with_context(|| format!("cannot open {}", file.display()))?;
    let mut hash = Sha256::new();
    let mut buf = vec![0; 1 << 20];
    loop {
        let n = reader
            .read(&mut buf)
            .with_context(|| format!("cannot read {}", file.display()))?;
        if n == 0 {
            return Ok(HEXLOWER.encode(&hash.finalize()));
        }
        hash.update(&buf[..n]);
    }
}

/// What is signed. The checksum has a fixed length and comes last, so no other version and checksum give the
/// same text.
fn message(version: &str, package: &Path) -> Result<Vec<u8>> {
    let sha256 = sha256(package)?;
    Ok(
        format!("QuicFiles update for Windows x64\nversion {version}\nsha256 {sha256}\n")
            .into_bytes(),
    )
}

/// Refuses `package` unless `signature` (the text of its signature file) is `key`'s, for these very bytes as
/// `version`.
pub fn check(key: PublicKey, package: &Path, version: &str, signature: &str) -> Result<()> {
    let signature = BASE64
        .decode(signature.trim().as_bytes())
        .ok()
        .context("the update's signature cannot be read")?;
    let message = message(version, package)?;
    if UnparsedPublicKey::new(&ED25519, key.0)
        .verify(&message, &signature)
        .is_err()
    {
        bail!("the update is not signed by QuicFiles' makers");
    }
    Ok(())
}

/// Signs `package` as `version` with the private half of `key`: the 32-byte seed in base64, as Sparkle's
/// `generate_keys -x` writes it. A private key that is not `key`'s is refused, as installed copies would refuse
/// what it signs.
pub fn sign(key: PublicKey, private: &str, package: &Path, version: &str) -> Result<String> {
    let seed = BASE64
        .decode(private.trim().as_bytes())
        .ok()
        .context("the private key is not base64")?;
    let pair = Ed25519KeyPair::from_seed_and_public_key(&seed, &key.0)
        .ok()
        .context("the private key is not the one whose public half the app carries")?;
    Ok(BASE64.encode(pair.sign(&message(version, package)?).as_ref()))
}

#[cfg(test)]
mod tests {
    use std::fs;

    use ring::signature::KeyPair;

    use super::*;

    /// A key of the tests' own.
    fn test_key(seed: u8) -> (PublicKey, String) {
        let seed = [seed; 32];
        let pair = Ed25519KeyPair::from_seed_unchecked(&seed).unwrap();
        let public = pair.public_key().as_ref().try_into().unwrap();
        (PublicKey(public), BASE64.encode(&seed))
    }

    #[test]
    fn only_the_signed_bytes_as_the_signed_version_pass() {
        let dir = tempfile::tempdir().unwrap();
        let package = dir.path().join("package");
        fs::write(&package, b"the new version").unwrap();
        let (key, private) = test_key(1);
        let signature = sign(key, &private, &package, "0.4.0").unwrap();
        check(key, &package, "0.4.0", &signature).unwrap();
        // As the file holds it, with a line end.
        check(key, &package, "0.4.0", &format!("{signature}\n")).unwrap();

        let refused = |key, version, signature: &str| {
            check(key, &package, version, signature)
                .unwrap_err()
                .to_string()
        };
        let not_ours = "the update is not signed by QuicFiles' makers";
        // An old package offered again as a newer version.
        assert_eq!(refused(key, "0.5.0", &signature), not_ours);
        // Another key's signature, and this one under another key.
        let (other, other_private) = test_key(2);
        assert_eq!(refused(other, "0.4.0", &signature), not_ours);
        let theirs = sign(other, &other_private, &package, "0.4.0").unwrap();
        assert_eq!(refused(key, "0.4.0", &theirs), not_ours);
        // No signature, one cut short, and something that is none.
        assert_eq!(refused(key, "0.4.0", ""), not_ours);
        assert_eq!(refused(key, "0.4.0", &signature[..40]), not_ours);
        assert_eq!(
            refused(key, "0.4.0", "<html>Not Found</html>"),
            "the update's signature cannot be read"
        );
        // One byte changed.
        fs::write(&package, b"the new versiom").unwrap();
        assert_eq!(refused(key, "0.4.0", &signature), not_ours);
    }

    #[test]
    fn signs_only_with_the_private_half_of_the_key_the_app_carries() {
        let dir = tempfile::tempdir().unwrap();
        let package = dir.path().join("package");
        fs::write(&package, b"the new version").unwrap();
        let (_, private) = test_key(1);
        let error = |private: &str| {
            sign(UPDATE_KEY, private, &package, "0.4.0")
                .unwrap_err()
                .to_string()
        };
        assert!(error(&private).contains("not the one whose public half the app carries"));
        assert!(error("").contains("not the one whose public half the app carries"));
        assert!(error("not base64!").contains("not base64"));
    }

    /// Installed copies check what is signed here: the text may never change under them. The signature below was
    /// made by OpenSSL, from the text written out by hand.
    #[test]
    fn what_is_signed_stays_the_same() {
        let dir = tempfile::tempdir().unwrap();
        let package = dir.path().join("package");
        fs::write(&package, b"abc").unwrap();
        assert_eq!(
            String::from_utf8(message("1.2.3", &package).unwrap()).unwrap(),
            "QuicFiles update for Windows x64\nversion 1.2.3\nsha256 \
             ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad\n"
        );
        let (key, _) = test_key(1);
        check(key, &package, "1.2.3", include_str!("../tests/openssl.sig")).unwrap();
    }

    #[test]
    fn the_key_is_the_one_the_mac_app_carries() {
        let config = include_str!("../../../macos-app/Developer.xcconfig");
        let mac = config
            .lines()
            .find_map(|line| line.strip_prefix("SPARKLE_PUBLIC_KEY = "))
            .unwrap();
        assert_eq!(BASE64.encode(&UPDATE_KEY.0), mac.trim());
    }
}
