//! Keeps the installed misketch client up to date from its GitHub releases.
//!
//! One type does the work. It is blocking and holds no async runtime, so run
//! it on a background thread:
//!
//! ```ignore
//! let updater = Updater::new(env!("CARGO_PKG_VERSION"));
//! if let Some(release) = updater.check()? {           // None: already up to date
//!     updater.install(&release, |progress| { /* show progress.fraction() */ })?;
//!     updater.restart()?;                               // relaunches the new version
//! }
//! ```
//!
//! The repository (from the workspace `repository` key) and the running
//! platform are built in. Release assets follow the naming convention in
//! `docs/RELEASING.md`, which the release workflow produces.
//!
//! What the client keeps for itself: when it last checked, which version the
//! person chose to skip, and the words it shows ("Version 0.3.0 is ready.
//! Restart to update"). [`Release`] carries what it needs for that.

mod archive;
mod github;
mod installation;
mod platform;

use std::convert::Infallible;
use std::path::PathBuf;
use std::time::SystemTime;

pub use semver::Version;

use github::GitHub;
use installation::Installation;

/// Checks for, installs and launches new versions of the running client.
///
/// Cheap to create and safe to share between threads.
pub struct Updater {
    current: Version,
    include_prereleases: bool,
    github: GitHub,
    /// The executable as it was when this process started. Captured early
    /// because on Linux the path of a replaced running binary changes.
    executable: Option<PathBuf>,
}

/// A newer published version that can be installed on this platform.
#[derive(Clone, Debug)]
pub struct Release {
    /// The version, from the release tag (`v0.3.0` is `0.3.0`).
    pub version: Version,
    /// The release notes as written on GitHub (Markdown). Empty when the
    /// release has none.
    pub notes: String,
    /// When the release was published.
    pub published_at: SystemTime,
    /// The size of the download for this platform, in bytes.
    pub download_size: u64,
    /// The release's page on GitHub, for a "View release notes" link.
    pub page_url: String,
    asset: github::Asset,
    checksums: github::Asset,
}

/// How far a download has come, passed to the callback of
/// [`Updater::install`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Progress {
    /// Bytes received so far.
    pub downloaded: u64,
    /// Bytes expected in total (the release's `download_size`).
    pub total: u64,
}

impl Progress {
    /// The share downloaded so far, from `0.0` to `1.0`.
    pub fn fraction(&self) -> f32 {
        if self.total == 0 {
            return 0.0;
        }
        (self.downloaded as f64 / self.total as f64).min(1.0) as f32
    }
}

/// Why [`Updater::check`] could not tell whether a newer version exists.
///
/// None of these needs the person's attention: log the message and check
/// again later. The client should not show them.
#[derive(Debug, thiserror::Error)]
pub enum CheckError {
    /// GitHub does not show the repository's releases to this client: the
    /// repository is private or does not exist.
    #[error(
        "the releases of {repository} are not visible: the repository is private or missing; \
         set MISKETCH_GITHUB_TOKEN to check a private repository"
    )]
    NotVisible {
        /// `owner/name` of the repository that was asked for.
        repository: String,
    },
    /// GitHub rejected the token in `MISKETCH_GITHUB_TOKEN`.
    #[error("GitHub rejected the token in MISKETCH_GITHUB_TOKEN; replace or remove it")]
    TokenRejected,
    /// GitHub's API rate limit for this network is used up.
    #[error("GitHub's rate limit is reached{}", resets_at.map(|at| format!("; it resets at {}", humantime::format_rfc3339_seconds(at))).unwrap_or_default())]
    RateLimited {
        /// When GitHub allows requests again, if it said.
        resets_at: Option<SystemTime>,
    },
    /// GitHub could not be reached: no network, DNS failure, timeout, TLS
    /// failure or a server error.
    #[error("could not reach GitHub: {0}")]
    Unreachable(String),
    /// GitHub answered with something this client does not understand.
    #[error("unexpected answer from GitHub: {0}")]
    UnexpectedResponse(String),
    /// misketch publishes no builds for this operating system and processor.
    #[error("misketch publishes no builds for this platform ({0})")]
    UnsupportedPlatform(String),
}

/// Why [`Updater::install`] or [`Updater::restart`] did not finish.
///
/// Messages are written for the person: they say what happened and what to
/// do next. When installing fails, the current version is still installed
/// and keeps working.
#[derive(Debug, thiserror::Error)]
pub enum InstallError {
    /// This copy is not an installed release (for example, a build run from
    /// a source checkout, or a macOS binary outside an app bundle).
    #[error(
        "This copy of misketch was not installed from a release, so it cannot update itself. \
         Download the new version from the releases page"
    )]
    NotInstalled,
    /// macOS runs the app from a temporary, read-only location because it
    /// was opened straight from Downloads or a disk image.
    #[error(
        "macOS is running misketch from a temporary location. \
         Move misketch to the Applications folder, open it from there, then update"
    )]
    Translocated,
    /// A package manager owns the installed files.
    #[error("misketch in {} is managed by a package manager. Update it with that package manager", path.display())]
    ManagedByPackageManager {
        /// The installed executable.
        path: PathBuf,
    },
    /// The folder misketch is installed in is not writable by this account.
    #[error(
        "misketch cannot write to {}. Download the new version from the releases page, \
         or ask an administrator to update it", path.display()
    )]
    NotWritable {
        /// The folder that could not be written.
        path: PathBuf,
    },
    /// The download failed or stopped before it finished.
    #[error(
        "The download of version {version} stopped ({reason}). Check the connection and try again"
    )]
    Download {
        /// The version being downloaded.
        version: Version,
        /// What went wrong, for the log.
        reason: String,
    },
    /// The release has no checksum for this platform's download.
    #[error(
        "Version {version} has no published checksum for this platform, so it was not installed. \
         Try again later"
    )]
    ChecksumMissing {
        /// The version that was downloaded.
        version: Version,
    },
    /// The download does not match its published checksum.
    #[error(
        "The download of version {version} does not match its published checksum, \
         so it was not installed. Try again later"
    )]
    ChecksumMismatch {
        /// The version that was downloaded.
        version: Version,
    },
    /// The downloaded package is malformed or does not have the expected
    /// layout.
    #[error(
        "The package for version {version} is damaged ({reason}), so it was not installed. Try again later"
    )]
    DamagedPackage {
        /// The version that was downloaded.
        version: Version,
        /// What is wrong with it, for the log.
        reason: String,
    },
    /// Replacing the installed files failed. The previous version was put
    /// back.
    #[error(
        "misketch could not replace the installed app ({0}). The current version is still \
         installed. Try again, or download the new version from the releases page"
    )]
    Replace(std::io::Error),
    /// The new version is installed but could not be started.
    #[error(
        "The update is installed but misketch could not restart ({0}). Quit and open misketch again"
    )]
    Relaunch(std::io::Error),
}

impl Updater {
    /// Creates an updater for the running client at `current_version` (pass
    /// `env!("CARGO_PKG_VERSION")`).
    ///
    /// Pre-releases are offered only when the running version is itself a
    /// pre-release; see [`Updater::with_prereleases`]. A token in
    /// `MISKETCH_GITHUB_TOKEN` is sent to GitHub, which lets a private
    /// repository be checked.
    ///
    /// Also removes what earlier updates left behind next to the installed
    /// app (the replaced executable on Windows, an interrupted download).
    ///
    /// # Panics
    ///
    /// Panics if `current_version` is not a semantic version.
    pub fn new(current_version: &str) -> Self {
        let current = Version::parse(current_version)
            .unwrap_or_else(|error| panic!("{current_version:?} is not a version: {error}"));
        let executable = std::env::current_exe().and_then(std::fs::canonicalize).ok();
        if let Some(installation) = executable
            .as_deref()
            .and_then(|exe| Installation::locate(exe).ok())
        {
            installation.remove_leftovers();
        }
        Self {
            include_prereleases: !current.pre.is_empty(),
            current,
            github: GitHub::new(),
            executable,
        }
    }

    /// Also offers pre-releases (versions such as `0.4.0-beta.1`).
    pub fn with_prereleases(mut self) -> Self {
        self.include_prereleases = true;
        self
    }

    /// Returns the newest published release that is newer than the running
    /// version and has a build for this platform, or `None` when the client
    /// is up to date.
    ///
    /// Drafts are ignored, and so are pre-releases unless enabled. Makes one
    /// request to GitHub.
    pub fn check(&self) -> Result<Option<Release>, CheckError> {
        let platform = platform::current()
            .ok_or_else(|| CheckError::UnsupportedPlatform(platform::describe()))?;
        let newest = self
            .github
            .releases()?
            .into_iter()
            .filter(|release| !release.draft && (self.include_prereleases || !release.prerelease))
            .filter_map(|release| release.for_platform(platform))
            .filter(|release| release.version > self.current)
            .max_by(|a, b| a.version.cmp(&b.version));
        Ok(newest)
    }

    /// Downloads `release`, verifies it against the release's `SHA256SUMS`
    /// and replaces the installed app with it.
    ///
    /// `on_progress` is called as the download advances. The swap is
    /// recoverable: if anything fails, the installed version stays in place
    /// and keeps working. The running process is not affected until
    /// [`Updater::restart`].
    ///
    /// On macOS the whole `.app` bundle is replaced; on Linux the executable;
    /// on Windows the running executable is renamed aside and the new one
    /// takes its name.
    pub fn install(
        &self,
        release: &Release,
        on_progress: impl FnMut(Progress),
    ) -> Result<(), InstallError> {
        let platform = platform::current().ok_or(InstallError::NotInstalled)?;
        let executable = self
            .executable
            .as_deref()
            .ok_or(InstallError::NotInstalled)?;
        let installation = Installation::locate(executable)?;
        let staging = installation.staging_dir()?;

        let package = staging.path().join(&release.asset.name);
        let expected = self.github.checksum_of(release)?;
        let actual = self.github.download(release, &package, on_progress)?;
        if actual != expected {
            return Err(InstallError::ChecksumMismatch {
                version: release.version.clone(),
            });
        }

        let unpacked = staging.path().join("unpacked");
        archive::extract(&package, &unpacked).map_err(|reason| InstallError::DamagedPackage {
            version: release.version.clone(),
            reason,
        })?;
        let payload = platform.payload_in(&unpacked, &release.asset.name);
        installation
            .replace_with(&payload)
            .map_err(|error| match error {
                installation::ReplaceError::Damaged(reason) => InstallError::DamagedPackage {
                    version: release.version.clone(),
                    reason,
                },
                installation::ReplaceError::Io(error) => InstallError::Replace(error),
            })
    }

    /// Starts the installed app with this process's arguments, then exits
    /// this process.
    ///
    /// Call it after [`Updater::install`] once the client has saved its
    /// state. Returns only if the new process could not be started.
    pub fn restart(&self) -> Result<Infallible, InstallError> {
        let executable = self
            .executable
            .as_deref()
            .ok_or(InstallError::NotInstalled)?;
        std::process::Command::new(executable)
            .args(std::env::args_os().skip(1))
            .spawn()
            .map_err(InstallError::Relaunch)?;
        std::process::exit(0)
    }
}
