//! Only updates signed with QuicFiles' update key. Velopack checks an update's package against a checksum in the
//! release's own feed, which whoever can publish a release can change with it; the signature beside the package
//! needs the key. What is signed, and how it is checked, is `quicfiles-update`'s.
//!
//! The check comes at two moments. [`Signed`] makes it as a package is downloaded, before Velopack opens it:
//! Velopack takes its own updater out of a package at once. [`check_downloaded`] makes it on a package on disk,
//! which Velopack offers and installs without asking where it came from.

use std::{
    fs::{self, File},
    io::Read,
    path::Path,
    sync::mpsc::Sender,
};

use anyhow::{Context, Result, bail};
use quicfiles_update::{PublicKey, check, package_name, signature_name};
use velopack::{Error, VelopackAsset, VelopackAssetFeed, bundle::Manifest, sources::UpdateSource};

/// A source of updates that takes no package without `key`'s signature.
pub struct Signed<S> {
    pub source: S,
    pub key: PublicKey,
}

impl<S: UpdateSource> UpdateSource for Signed<S> {
    /// The full packages only: they are what is signed. QuicFiles packs no deltas, and one offered anyway would
    /// have Velopack's updater read it before the result could be checked.
    fn get_release_feed(
        &self,
        channel: &str,
        app: &Manifest,
        staged_user_id: &str,
    ) -> Result<VelopackAssetFeed, Error> {
        let mut feed = self.source.get_release_feed(channel, app, staged_user_id)?;
        feed.Assets.retain(|a| a.Type.eq_ignore_ascii_case("Full"));
        Ok(feed)
    }

    fn download_release_entry(
        &self,
        asset: &VelopackAsset,
        local_file: &Path,
        progress: Option<Sender<i16>>,
    ) -> Result<(), Error> {
        self.download(asset, local_file, progress)
            .map_err(|e| Error::Other(format!("{e:#}")))
    }
}

impl<S: UpdateSource> Signed<S> {
    /// The signature first: an update without one is not downloaded at all. It stays beside the package, for
    /// [`check_downloaded`].
    fn download(
        &self,
        asset: &VelopackAsset,
        local_file: &Path,
        progress: Option<Sender<i16>>,
    ) -> Result<()> {
        let name = expected_name(asset)?;
        let signature = VelopackAsset {
            FileName: signature_name(&name),
            ..Default::default()
        };
        let signature_file = local_file.with_file_name(&signature.FileName);
        self.source
            .download_release_entry(&signature, &signature_file, None)
            .context("cannot get the update's signature")?;
        let signature = read_signature(&signature_file)?;
        self.source
            .download_release_entry(asset, local_file, progress)?;
        check(self.key, local_file, &asset.Version, &signature)
    }
}

/// Refuses the package of `asset` in `packages`, Velopack's folder of downloaded packages, unless it is signed. A
/// refused one is removed, so that the next look downloads it again: Velopack keeps one that is there.
pub fn check_downloaded(key: PublicKey, packages: &Path, asset: &VelopackAsset) -> Result<()> {
    let package = packages.join(expected_name(asset)?);
    let signature_file = packages.join(signature_name(&asset.FileName));
    let checked = read_signature(&signature_file)
        .and_then(|signature| check(key, &package, &asset.Version, &signature));
    if checked.is_err() {
        let _ = fs::remove_file(&package);
        let _ = fs::remove_file(&signature_file);
    }
    checked
}

/// The text of a signature file: 88 characters and a line end. No more than a little is read of one that holds
/// something else; what is cut off there is no signature either.
fn read_signature(file: &Path) -> Result<String> {
    let mut text = String::new();
    File::open(file)
        .and_then(|f| f.take(1024).read_to_string(&mut text))
        .context("the update's signature cannot be read")?;
    Ok(text)
}

/// The name a package of this version has. The feed gives a name of its own, and Velopack stores the package under
/// it: any other is refused, so that the file checked is the file installed.
fn expected_name(asset: &VelopackAsset) -> Result<String> {
    let name = package_name(&asset.Version);
    if asset.FileName != name {
        bail!("the update's package is not named {name}");
    }
    Ok(name)
}

#[cfg(test)]
mod tests {
    //! Velopack's own update manager, with a release in a folder in place of GitHub.

    use std::{io::Write, path::PathBuf};

    use quicfiles_update::sign;
    use velopack::{
        UpdateCheck, UpdateManager, UpdateOptions, locator::VelopackLocatorConfig,
        sources::FileSource,
    };

    use super::*;

    /// The tests' own key: the seed is 32 times 0x01, and this is its public half.
    const KEY: PublicKey = PublicKey([
        0x8a, 0x88, 0xe3, 0xdd, 0x74, 0x09, 0xf1, 0x95, 0xfd, 0x52, 0xdb, 0x2d, 0x3c, 0xba, 0x5d,
        0x72, 0xca, 0x67, 0x09, 0xbf, 0x1d, 0x94, 0x12, 0x1b, 0xf3, 0x74, 0x88, 0x01, 0xb4, 0x0f,
        0x6f, 0x5c,
    ]);
    const SEED: &str = "AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQE=";
    const NOT_OURS: &str = "the update is not signed by QuicFiles' makers";

    /// An installed QuicFiles 0.4.0, and a release that may be changed before the app looks at it.
    struct Setup {
        dir: tempfile::TempDir,
        manager: UpdateManager,
    }

    fn nuspec(version: &str) -> String {
        format!(
            "<?xml version=\"1.0\"?><package><metadata><id>QuicFiles</id><version>{version}</version>\
             <mainExe>quicfiles-app.exe</mainExe></metadata></package>"
        )
    }

    impl Setup {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path().join("installed");
            for folder in ["installed/packages", "installed/current", "release"] {
                fs::create_dir_all(dir.path().join(folder)).unwrap();
            }
            fs::write(root.join("current/sq.version"), nuspec("0.4.0")).unwrap();
            fs::write(root.join("Update.exe"), "").unwrap();
            let manager = UpdateManager::new(
                Signed {
                    source: FileSource::new(dir.path().join("release")),
                    key: KEY,
                },
                Some(UpdateOptions {
                    ExplicitChannel: Some("win".into()),
                    ..Default::default()
                }),
                Some(VelopackLocatorConfig {
                    UpdateExePath: root.join("Update.exe"),
                    PackagesDir: root.join("packages"),
                    ManifestPath: root.join("current/sq.version"),
                    CurrentBinaryDir: root.join("current"),
                    RootAppDir: root,
                    IsPortable: true,
                }),
            )
            .unwrap();
            Setup { dir, manager }
        }

        fn release(&self, name: &str) -> PathBuf {
            self.dir.path().join("release").join(name)
        }

        fn packages(&self) -> PathBuf {
            self.dir.path().join("installed/packages")
        }

        /// Packs `contents` as `version`, its signature beside it, as the release workflow does.
        fn pack(&self, version: &str, contents: &str) -> PathBuf {
            let package = self.release(&package_name(version));
            let mut zip = zip::ZipWriter::new(fs::File::create(&package).unwrap());
            let options = zip::write::SimpleFileOptions::default();
            for (name, text) in [
                ("QuicFiles.nuspec", nuspec(version)),
                ("app", contents.into()),
            ] {
                zip.start_file(name, options).unwrap();
                zip.write_all(text.as_bytes()).unwrap();
            }
            zip.finish().unwrap();
            let signature = sign(KEY, SEED, &package, version).unwrap();
            fs::write(
                self.release(&signature_name(&package_name(version))),
                signature,
            )
            .unwrap();
            package
        }

        /// Offers the file `name` as `version`, its checksum right whatever it holds: whoever can publish a
        /// release can do that.
        fn offer(&self, version: &str, name: &str, kind: &str) {
            let bytes = fs::read(self.release(name)).unwrap();
            let sha256 = quicfiles_update::sha256(&self.release(name)).unwrap();
            fs::write(
                self.release("releases.win.json"),
                format!(
                    r#"{{"Assets":[{{"PackageId":"QuicFiles","Version":"{version}","Type":"{kind}","FileName":"{name}","SHA256":"{sha256}","Size":{}}}]}}"#,
                    bytes.len()
                ),
            )
            .unwrap();
        }

        /// Looks and downloads, as the app does.
        fn update(&self) -> Result<Option<VelopackAsset>> {
            let UpdateCheck::UpdateAvailable(update) = self.manager.check_for_updates()? else {
                return Ok(None);
            };
            self.manager.download_updates(&update, None)?;
            Ok(Some(update.TargetFullRelease.clone()))
        }

        fn refused(&self) -> String {
            let error = self.update().unwrap_err().to_string();
            // Nothing a later start would offer.
            assert!(self.manager.get_update_pending_restart().is_none());
            error
        }
    }

    #[test]
    fn a_signed_update_is_downloaded_and_offered_again_after_a_restart() {
        let s = Setup::new();
        s.pack("0.5.0", "new");
        s.offer("0.5.0", &package_name("0.5.0"), "Full");
        let asset = s.update().unwrap().unwrap();
        check_downloaded(KEY, &s.packages(), &asset).unwrap();
        // Its signature was kept: no network is needed to check it again.
        fs::remove_dir_all(s.dir.path().join("release")).unwrap();
        let pending = s.manager.get_update_pending_restart().unwrap();
        check_downloaded(KEY, &s.packages(), &pending).unwrap();
    }

    #[test]
    fn a_changed_package_is_refused_though_the_feed_vouches_for_it() {
        let s = Setup::new();
        let package = s.pack("0.5.0", "new");
        let signature = fs::read(s.release(&signature_name(&package_name("0.5.0")))).unwrap();
        s.pack("0.5.0", "evil");
        fs::write(
            s.release(&signature_name(&package_name("0.5.0"))),
            signature,
        )
        .unwrap();
        assert!(package.exists());
        s.offer("0.5.0", &package_name("0.5.0"), "Full");
        assert_eq!(s.refused(), NOT_OURS);
    }

    #[test]
    fn an_old_package_is_refused_as_a_newer_version() {
        let s = Setup::new();
        s.pack("0.3.0", "old, with a hole since closed");
        // Under its own name, and renamed with its signature.
        s.offer("0.5.0", &package_name("0.3.0"), "Full");
        assert_eq!(
            s.refused(),
            "the update's package is not named QuicFiles-0.5.0-full.nupkg"
        );
        let (old, new) = (package_name("0.3.0"), package_name("0.5.0"));
        fs::rename(s.release(&old), s.release(&new)).unwrap();
        fs::rename(
            s.release(&signature_name(&old)),
            s.release(&signature_name(&new)),
        )
        .unwrap();
        s.offer("0.5.0", &new, "Full");
        assert_eq!(s.refused(), NOT_OURS);
    }

    #[test]
    fn without_a_signature_nothing_is_downloaded() {
        let s = Setup::new();
        s.pack("0.5.0", "new");
        fs::remove_file(s.release(&signature_name(&package_name("0.5.0")))).unwrap();
        s.offer("0.5.0", &package_name("0.5.0"), "Full");
        assert!(s.refused().starts_with("cannot get the update's signature"));
        // Only Velopack's own files (its lock and its id) are there.
        for file in fs::read_dir(s.packages()).unwrap() {
            let name = file.unwrap().file_name().into_string().unwrap();
            assert!(name.starts_with('.'), "{name}");
        }
    }

    /// With the installed version's package on disk, Velopack would rather build the new one from a delta.
    #[test]
    fn deltas_are_left_alone() {
        let s = Setup::new();
        let installed = s.pack("0.4.0", "installed");
        fs::copy(installed, s.packages().join(package_name("0.4.0"))).unwrap();
        s.pack("0.5.0", "new");
        s.offer("0.5.0", &package_name("0.5.0"), "Full");
        let feed = s.release("releases.win.json");
        let delta = r#"{"Assets":[{"Version":"0.5.0","Type":"Delta","FileName":"delta"},"#;
        let with_delta = fs::read_to_string(&feed)
            .unwrap()
            .replace(r#"{"Assets":["#, delta);
        fs::write(&feed, with_delta).unwrap();
        let UpdateCheck::UpdateAvailable(update) = s.manager.check_for_updates().unwrap() else {
            panic!("no update");
        };
        assert!(update.DeltasToTarget.is_empty());
    }

    /// Velopack installs a package on disk as it is, and downloads none that is there already.
    #[test]
    fn a_package_on_disk_is_checked_and_downloaded_again_when_refused() {
        let s = Setup::new();
        s.pack("0.5.0", "new");
        s.offer("0.5.0", &package_name("0.5.0"), "Full");
        let asset = s.update().unwrap().unwrap();
        let on_disk = s.packages().join(package_name("0.5.0"));
        let good = fs::read(&on_disk).unwrap();

        fs::write(&on_disk, "changed").unwrap();
        s.update().unwrap();
        assert_eq!(fs::read(&on_disk).unwrap(), b"changed", "Velopack kept it");
        let error = check_downloaded(KEY, &s.packages(), &asset).unwrap_err();
        assert_eq!(error.to_string(), NOT_OURS);
        assert!(!on_disk.exists());

        s.update().unwrap();
        assert_eq!(fs::read(&on_disk).unwrap(), good);
        // One whose signature is gone is no better.
        fs::remove_file(s.packages().join(signature_name(&asset.FileName))).unwrap();
        assert!(check_downloaded(KEY, &s.packages(), &asset).is_err());
        assert!(!on_disk.exists());
    }

    /// A release may put anything in the signature's place.
    #[test]
    fn little_is_read_of_a_signature_that_is_none() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("sig");
        fs::write(&file, "A".repeat(1 << 20)).unwrap();
        assert_eq!(read_signature(&file).unwrap().len(), 1024);
        assert!(read_signature(&dir.path().join("none")).is_err());
    }

    #[test]
    fn a_name_that_leads_elsewhere_is_never_opened_or_removed() {
        let s = Setup::new();
        let outside = s.dir.path().join("installed/Update.exe");
        let asset = VelopackAsset {
            Version: "0.5.0".into(),
            FileName: "../Update.exe".into(),
            ..Default::default()
        };
        assert!(check_downloaded(KEY, &s.packages(), &asset).is_err());
        assert!(outside.exists());
    }
}
