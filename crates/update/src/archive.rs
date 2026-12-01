//! Unpacks update packages (`.tar.gz`) defensively.
//!
//! A package is checked against its published checksum before it is
//! unpacked, but unpacking still trusts nothing in it: every entry must stay
//! inside the destination, only regular files, folders and relative symbolic
//! links that stay inside the package are accepted, and the total unpacked
//! size is capped.

use std::fs::{self, File};
use std::path::{Component, Path, PathBuf};

/// Far above any real misketch package; stops a decompression bomb from
/// filling the disk.
const MAX_UNPACKED_BYTES: u64 = 2 * 1024 * 1024 * 1024;

/// Unpacks the `.tar.gz` `package` into `destination` (created if
/// missing).
///
/// Returns why the package was refused, for the log.
pub(crate) fn extract(package: &Path, destination: &Path) -> Result<(), String> {
    fs::create_dir_all(destination)
        .map_err(|error| format!("cannot create {}: {error}", destination.display()))?;
    let file = File::open(package).map_err(|error| format!("cannot open the package: {error}"))?;
    extract_tar_gz(file, destination)
}

fn extract_tar_gz(file: File, destination: &Path) -> Result<(), String> {
    let mut archive = tar::Archive::new(flate2::read::GzDecoder::new(file));
    archive.set_preserve_permissions(true);
    archive.set_overwrite(false);
    let mut budget = MAX_UNPACKED_BYTES;
    let entries = archive
        .entries()
        .map_err(|error| format!("unreadable archive: {error}"))?;
    for entry in entries {
        let mut entry = entry.map_err(|error| format!("unreadable archive entry: {error}"))?;
        let path = entry
            .path()
            .map_err(|error| format!("unreadable entry name: {error}"))?
            .into_owned();
        let relative = contained(&path)?;
        match entry.header().entry_type() {
            tar::EntryType::Regular | tar::EntryType::Continuous => {
                budget = budget
                    .checked_sub(entry.size())
                    .ok_or("the package unpacks to more than 2 GiB")?;
            }
            tar::EntryType::Directory => {}
            tar::EntryType::Symlink => {
                let target = entry
                    .link_name()
                    .map_err(|error| format!("unreadable link in {}: {error}", path.display()))?
                    .ok_or_else(|| format!("{} is a link without a target", path.display()))?;
                link_stays_inside(&relative, &target)?;
            }
            // Extended headers carry long names and metadata for the next
            // entry; the tar reader applies them itself.
            tar::EntryType::XGlobalHeader
            | tar::EntryType::XHeader
            | tar::EntryType::GNULongName => continue,
            other => {
                return Err(format!(
                    "{} has an unsupported type ({other:?})",
                    path.display()
                ));
            }
        }
        // `unpack_in` also refuses entries that would land outside
        // `destination`, including through links unpacked earlier.
        let unpacked = entry
            .unpack_in(destination)
            .map_err(|error| format!("cannot unpack {}: {error}", path.display()))?;
        if !unpacked {
            return Err(format!("{} points outside the package", path.display()));
        }
    }
    Ok(())
}

/// `path` as a plain relative path, or why it is refused: absolute paths,
/// drive prefixes and `..` could write outside the destination.
fn contained(path: &Path) -> Result<PathBuf, String> {
    let mut relative = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Normal(part) => relative.push(part),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(format!("{} points outside the package", path.display()));
            }
        }
    }
    if relative.as_os_str().is_empty() {
        return Err("the package has an entry without a name".to_owned());
    }
    Ok(relative)
}

/// Accepts a symbolic link at `link` (relative to the package root) only if
/// `target` is relative and resolves inside the package. App bundles use
/// such links for frameworks; nothing else needs them.
fn link_stays_inside(link: &Path, target: &Path) -> Result<(), String> {
    let refuse = || Err(format!("{} links outside the package", link.display()));
    let mut depth = link.components().count() - 1;
    for component in target.components() {
        match component {
            Component::Normal(_) => depth += 1,
            Component::CurDir => {}
            Component::ParentDir => match depth.checked_sub(1) {
                Some(shallower) => depth = shallower,
                None => return refuse(),
            },
            Component::RootDir | Component::Prefix(_) => return refuse(),
        }
    }
    Ok(())
}
