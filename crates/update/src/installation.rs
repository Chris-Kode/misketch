//! Where the running app bundle is installed, and replacing it in place.
//!
//! macOS cannot rename a folder over another one, so replacing takes two
//! renames: the installed bundle moves into a hidden staging folder next to
//! it, then the new bundle moves to where it was. If the second rename fails,
//! the first is undone. Both renames stay inside one folder, so they are on
//! one file system and never copy.
//!
//! The staging folder is deleted when the update finishes or fails. One left
//! by a crash is removed at a later start.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use tempfile::TempDir;

use crate::InstallError;

const STAGING_PREFIX: &str = ".misketch-update-";
/// A staging folder younger than this may belong to another instance that
/// is installing right now.
const STAGING_GRACE: Duration = Duration::from_secs(60 * 60);

/// The installed `.app` bundle the running executable belongs to.
pub(crate) struct Installation {
    bundle: PathBuf,
}

/// Why replacing failed.
pub(crate) enum ReplaceError {
    /// The package does not contain an app bundle.
    Damaged(String),
    /// The file system refused; the installed bundle is back in place.
    Io(io::Error),
}

impl Installation {
    /// Finds the bundle that `executable` (canonical) runs from
    /// (`<name>.app/Contents/MacOS/<executable>`), and refuses copies that
    /// cannot update themselves.
    pub fn locate(executable: &Path) -> Result<Self, InstallError> {
        if executable.to_string_lossy().contains("/AppTranslocation/") {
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
        Ok(Self {
            bundle: bundle.to_owned(),
        })
    }

    /// Creates the folder an update is downloaded and unpacked into, next to
    /// the bundle. It is removed when dropped.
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

    /// Puts `new_bundle` where the installed bundle is, moving the installed
    /// one into `staging` (from [`Installation::staging_dir`]), which is then
    /// deleted. On failure the installed bundle is put back.
    pub fn replace_with(&self, new_bundle: &Path, staging: TempDir) -> Result<(), ReplaceError> {
        let is_bundle = fs::symlink_metadata(new_bundle).is_ok_and(|metadata| metadata.is_dir())
            && new_bundle.join("Contents/MacOS").is_dir();
        if !is_bundle {
            return Err(ReplaceError::Damaged("it has no misketch.app".to_owned()));
        }
        let previous = staging.path().join("previous.app");
        fs::rename(&self.bundle, &previous).map_err(ReplaceError::Io)?;
        let Err(error) = fs::rename(new_bundle, &self.bundle) else {
            return Ok(());
        };
        match fs::rename(&previous, &self.bundle) {
            Ok(()) => Err(ReplaceError::Io(error)),
            Err(restore) => {
                // Never delete the only remaining copy of the app.
                let kept = staging.keep();
                Err(ReplaceError::Io(io::Error::new(
                    error.kind(),
                    format!(
                        "{error}; the previous version could not be put back ({restore}) and is at {}",
                        kept.join("previous.app").display()
                    ),
                )))
            }
        }
    }

    /// Removes staging folders that earlier updates left behind (a crash or
    /// a forced quit mid-update) once they are an hour old. Best effort.
    pub fn remove_leftovers(&self) {
        let Ok(entries) = fs::read_dir(self.folder()) else {
            return;
        };
        for entry in entries.flatten() {
            let is_staging = entry
                .file_name()
                .to_string_lossy()
                .starts_with(STAGING_PREFIX);
            let stale = entry
                .metadata()
                .and_then(|metadata| metadata.modified())
                .is_ok_and(|modified| modified.elapsed().is_ok_and(|age| age > STAGING_GRACE));
            if is_staging && stale {
                // Whatever cannot be removed now is tried again next start.
                let _ = fs::remove_dir_all(entry.path());
            }
        }
    }

    fn folder(&self) -> &Path {
        self.bundle.parent().unwrap_or(Path::new("."))
    }
}
