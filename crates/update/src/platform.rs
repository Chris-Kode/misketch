//! The release asset naming convention, from the updater's side.
//!
//! Every platform's update package is named
//! `misketch-<version>-<platform>.<extension>` and holds one folder with the
//! same name minus the extension. Inside it is the payload: `misketch.app` on
//! macOS, `misketch` on Linux, `misketch.exe` on Windows. The release
//! workflow (`scripts/package.sh`) writes exactly this; `docs/RELEASING.md`
//! documents it.

use std::path::{Path, PathBuf};

/// One supported operating system and processor.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Platform {
    /// The platform part of asset names, e.g. `linux-x64`.
    name: &'static str,
    /// The update package's extension, e.g. `tar.gz`.
    extension: &'static str,
    /// The file or folder inside the package that replaces the installation.
    payload: &'static str,
    /// What gets replaced.
    pub layout: Layout,
}

/// What the installation is, and therefore how it is replaced.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Layout {
    /// A macOS `.app` bundle, replaced as a whole.
    Bundle,
    /// A single executable that can be renamed over while it runs (Linux).
    Executable,
    /// A single executable that cannot be overwritten while it runs, only
    /// renamed (Windows).
    LockedExecutable,
}

/// The operating system and processor this client was built for, e.g.
/// `linux x86_64`.
pub(crate) fn describe() -> String {
    format!("{} {}", std::env::consts::OS, std::env::consts::ARCH)
}

/// The platform this client was built for, or `None` if misketch does not
/// publish builds for it.
pub(crate) fn current() -> Option<Platform> {
    let (name, extension, payload, layout) = match (std::env::consts::OS, std::env::consts::ARCH) {
        ("macos", "aarch64") => ("macos-arm64", "tar.gz", "misketch.app", Layout::Bundle),
        ("macos", "x86_64") => ("macos-x64", "tar.gz", "misketch.app", Layout::Bundle),
        ("linux", "x86_64") => ("linux-x64", "tar.gz", "misketch", Layout::Executable),
        ("windows", "x86_64") => (
            "windows-x64",
            "zip",
            "misketch.exe",
            Layout::LockedExecutable,
        ),
        _ => return None,
    };
    Some(Platform {
        name,
        extension,
        payload,
        layout,
    })
}

impl Platform {
    /// The name of this platform's update package for `version`, e.g.
    /// `misketch-0.3.0-linux-x64.tar.gz`.
    pub fn asset_name(&self, version: &semver::Version) -> String {
        format!("misketch-{version}-{}.{}", self.name, self.extension)
    }

    /// Where the payload is once the package named `asset_name` has been
    /// unpacked into `unpacked`.
    pub fn payload_in(&self, unpacked: &Path, asset_name: &str) -> PathBuf {
        let folder = asset_name
            .strip_suffix(self.extension)
            .and_then(|stem| stem.strip_suffix('.'))
            .unwrap_or(asset_name);
        unpacked.join(folder).join(self.payload)
    }
}
