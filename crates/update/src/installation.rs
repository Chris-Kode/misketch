//! Where the running client is installed, and replacing it in place.
//!
//! Replacing is recoverable on every platform:
//!
//! - Linux renames the new executable over the old one. The rename is
//!   atomic, and the running process keeps its open copy.
//! - macOS and Windows cannot rename over a folder or a running executable,
//!   so the installation is first renamed aside to `<name>.old`, then the new
//!   one is renamed into place. If that fails, the old one is renamed back.
//!
//! Everything is staged in a hidden folder next to the installation, so the
//! renames stay on one file system. A failed or interrupted update leaves at
//! most that folder and `<name>.old`, which the next start removes.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use tempfile::TempDir;

use crate::InstallError;
use crate::platform::{self, Layout};

const STAGING_PREFIX: &str = ".misketch-update-";
/// A staging folder younger than this may belong to another instance that
/// is installing right now.
const STAGING_GRACE: Duration = Duration::from_secs(60 * 60);

/// The installed app: what gets replaced, and how.
pub(crate) struct Installation {
    /// The executable on Linux and Windows; the `.app` bundle on macOS.
    target: PathBuf,
    layout: Layout,
}

/// Why replacing failed.
pub(crate) enum ReplaceError {
    /// The package does not contain what it should.
    Damaged(String),
    /// The file system refused; the old version is back in place.
    Io(io::Error),
}

impl Installation {
    /// Finds the installation that `executable` (canonical) belongs to, and
    /// refuses the ones that cannot or should not update themselves.
    pub fn locate(executable: &Path) -> Result<Self, InstallError> {
        let layout = platform::current()
            .ok_or(InstallError::NotInstalled)?
            .layout;
        let target = match layout {
            Layout::Bundle => bundle_of(executable)?,
            Layout::Executable => {
                if managed_by_package_manager(executable) {
                    return Err(InstallError::ManagedByPackageManager {
                        path: executable.to_owned(),
                    });
                }
                executable.to_owned()
            }
            Layout::LockedExecutable => executable.to_owned(),
        };
        Ok(Self { target, layout })
    }

    /// Creates the folder an update is downloaded and unpacked into. It is
    /// removed when dropped.
    pub fn staging_dir(&self) -> Result<TempDir, InstallError> {
        let folder = self.folder();
        tempfile::Builder::new()
            .prefix(STAGING_PREFIX)
            .tempdir_in(folder)
            .map_err(|error| match error.kind() {
                io::ErrorKind::PermissionDenied | io::ErrorKind::ReadOnlyFilesystem => {
                    InstallError::NotWritable {
                        path: folder.to_owned(),
                    }
                }
                _ => InstallError::Replace(error),
            })
    }

    /// Puts `payload` (the new executable or bundle) where the installation
    /// is. On failure the installation is unchanged.
    pub fn replace_with(&self, payload: &Path) -> Result<(), ReplaceError> {
        let metadata = fs::symlink_metadata(payload)
            .map_err(|_| ReplaceError::Damaged(format!("it has no {}", file_name(payload))))?;
        let expected_kind = match self.layout {
            Layout::Bundle => metadata.is_dir(),
            Layout::Executable | Layout::LockedExecutable => metadata.is_file(),
        };
        if !expected_kind {
            return Err(ReplaceError::Damaged(format!(
                "{} has the wrong type",
                file_name(payload)
            )));
        }
        match self.layout {
            Layout::Executable => {
                make_executable(payload).map_err(ReplaceError::Io)?;
                fs::rename(payload, &self.target).map_err(ReplaceError::Io)
            }
            Layout::Bundle | Layout::LockedExecutable => {
                self.swap_aside(payload).map_err(ReplaceError::Io)
            }
        }
    }

    /// Removes what earlier updates left: `<name>.old` and staging folders
    /// older than an hour. Best effort; a leftover that is still in use (the
    /// previous executable on Windows, right after a restart) stays until a
    /// later start.
    pub fn remove_leftovers(&self) {
        remove_all(&self.aside());
        let Ok(entries) = fs::read_dir(self.folder()) else {
            return;
        };
        for entry in entries.flatten() {
            let stale = entry
                .metadata()
                .and_then(|metadata| metadata.modified())
                .is_ok_and(|modified| modified.elapsed().is_ok_and(|age| age > STAGING_GRACE));
            if stale
                && entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with(STAGING_PREFIX)
            {
                remove_all(&entry.path());
            }
        }
    }

    fn swap_aside(&self, payload: &Path) -> io::Result<()> {
        let aside = self.aside();
        remove_all(&aside);
        fs::rename(&self.target, &aside)?;
        if let Err(error) = fs::rename(payload, &self.target) {
            return match fs::rename(&aside, &self.target) {
                Ok(()) => Err(error),
                Err(restore) => Err(io::Error::new(
                    error.kind(),
                    format!(
                        "{error}; the previous version could not be put back ({restore}) and is at {}",
                        aside.display()
                    ),
                )),
            };
        }
        // On Windows the previous executable is still running and cannot be
        // removed yet; the next start does it.
        remove_all(&aside);
        Ok(())
    }

    fn folder(&self) -> &Path {
        self.target.parent().unwrap_or(Path::new("."))
    }

    fn aside(&self) -> PathBuf {
        let mut name = self.target.file_name().unwrap_or_default().to_owned();
        name.push(".old");
        self.target.with_file_name(name)
    }
}

/// The `.app` bundle that `executable` runs from
/// (`<bundle>.app/Contents/MacOS/<executable>`).
fn bundle_of(executable: &Path) -> Result<PathBuf, InstallError> {
    let path = executable.to_string_lossy();
    if path.contains("/AppTranslocation/") {
        return Err(InstallError::Translocated);
    }
    let in_bundle = executable
        .parent()
        .is_some_and(|folder| folder.ends_with("Contents/MacOS"));
    let bundle = executable
        .ancestors()
        .nth(3)
        .filter(|bundle| {
            in_bundle
                && bundle
                    .extension()
                    .is_some_and(|extension| extension == "app")
        })
        .ok_or(InstallError::NotInstalled)?;
    Ok(bundle.to_owned())
}

/// Whether `executable` sits where distribution packages, Nix, Snap or
/// Flatpak put programs. Those are updated by their package manager, which
/// would otherwise overwrite or be confused by our update.
fn managed_by_package_manager(executable: &Path) -> bool {
    let managed_roots = [
        "/usr/",
        "/nix/",
        "/gnu/store/",
        "/snap/",
        "/var/lib/flatpak/",
        "/app/",
    ];
    let path = executable.to_string_lossy();
    !path.starts_with("/usr/local/") && managed_roots.iter().any(|root| path.starts_with(root))
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

fn remove_all(path: &Path) {
    let removed = match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_dir() => fs::remove_dir_all(path),
        Ok(_) => fs::remove_file(path),
        Err(_) => return,
    };
    // A leftover in use stays until a later start.
    drop(removed);
}

#[cfg(unix)]
fn make_executable(path: &Path) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o755))
}

#[cfg(not(unix))]
fn make_executable(_path: &Path) -> io::Result<()> {
    Ok(())
}
