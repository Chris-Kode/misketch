//! The release asset naming convention, from the updater's side.
//!
//! misketch is released for macOS on Apple silicon only. The update package
//! is named `misketch-<version>-macos-arm64.tar.gz` and holds one folder with
//! the same name minus the extension, containing `misketch.app`. The release
//! workflow (`scripts/package.sh`) writes exactly this; `docs/RELEASING.md`
//! documents it.

use std::path::{Path, PathBuf};

const PLATFORM: &str = "macos-arm64";
const EXTENSION: &str = ".tar.gz";
const BUNDLE: &str = "misketch.app";

/// Whether misketch publishes builds for the machine this client runs on.
///
/// Elsewhere (Linux and Intel Macs, where developers build from source) the
/// updater compiles but reports that no build is available.
pub(crate) fn supported() -> bool {
    cfg!(all(target_os = "macos", target_arch = "aarch64"))
}

/// The operating system and processor this client was built for, e.g.
/// `linux x86_64`.
pub(crate) fn describe() -> String {
    format!("{} {}", std::env::consts::OS, std::env::consts::ARCH)
}

/// The name of the update package for `version`, e.g.
/// `misketch-0.3.0-macos-arm64.tar.gz`.
pub(crate) fn asset_name(version: &semver::Version) -> String {
    format!("{}{EXTENSION}", folder_name(version))
}

/// Where the `.app` bundle is once the package for `version` has been
/// unpacked into `unpacked`.
pub(crate) fn bundle_in(unpacked: &Path, version: &semver::Version) -> PathBuf {
    unpacked.join(folder_name(version)).join(BUNDLE)
}

fn folder_name(version: &semver::Version) -> String {
    format!("misketch-{version}-{PLATFORM}")
}
