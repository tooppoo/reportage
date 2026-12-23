//! Copy inputs without dereferencing source symlinks and install explicit shared links.
use std::fs::{self, File, OpenOptions, Permissions};
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::Path;

use rustix::fs::{AtFlags, Dir, FileType, Mode, OFlags, open, openat, statat};

use crate::config::{PlacementMethod, WorkspacePlacement};

use super::Workspace;

impl Workspace {
    pub(super) fn place(&mut self, base: &Path, placement: &WorkspacePlacement) -> io::Result<()> {
        let destination = self.root().join(placement.destination.as_str());
        if self.parent_path_is_blocked(&placement.destination) {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "destination parent is blocked",
            ));
        }
        // A new workspace and conflict-free placement plan make these creates
        // independent. Never replace an existing file, directory or symlink.
        match placement.method {
            PlacementMethod::Copy => {
                let source = open_source(base, placement.source.as_path())?;
                // TMPDIR can itself be inside the configured source tree. In
                // that case copying the tree would recursively copy our output.
                let source_path = base.join(placement.source.as_path()).canonicalize()?;
                if !source_path.starts_with(base) {
                    return Err(escaped_source());
                }
                if self.root().canonicalize()?.starts_with(&source_path) {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "copy source contains the case workspace",
                    ));
                }
                self.copy_node(source, &destination)
            }
            PlacementMethod::Symlink => {
                let source = base.join(placement.source.as_path()).canonicalize()?;
                if !source.starts_with(base) {
                    return Err(escaped_source());
                }
                let metadata = source.metadata()?;
                if !metadata.is_file() && !metadata.is_dir() {
                    return Err(unsupported_source());
                }
                symlink(source, destination)
            }
        }
    }

    fn copy_node(&mut self, mut source: File, destination: &Path) -> io::Result<()> {
        let metadata = source.metadata()?;
        let mode = metadata.permissions().mode() & 0o777;
        if metadata.is_file() {
            let mut target = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(destination)?;
            io::copy(&mut source, &mut target)?;
            target.set_permissions(Permissions::from_mode(mode))?;
            return Ok(());
        }
        if !metadata.is_dir() {
            return Err(unsupported_source());
        }

        fs::create_dir(destination)?;
        // Recursion and cleanup need owner access until the final mode is applied.
        fs::set_permissions(destination, Permissions::from_mode(0o700))?;
        let target = File::open(destination)?;
        for entry in Dir::read_from(&source)? {
            let entry = entry?;
            let name = entry.file_name();
            if matches!(name.to_bytes(), b"." | b"..") {
                continue;
            }
            let name = std::ffi::OsStr::from_bytes(name.to_bytes());
            open_child(&source, Path::new(name), false)
                .and_then(|child| self.copy_node(child, &destination.join(name)))
                .map_err(|error| {
                    io::Error::new(error.kind(), format!("source entry {name:?}: {error}"))
                })?;
        }
        // Keep a handle only to directories whose final mode may block cleanup.
        // The handle identifies our copy even if a later action replaces its path
        // with a link to a shared source.
        if mode & 0o700 != 0o700 {
            self.cleanup_dirs.push(target.try_clone()?);
        }
        target.set_permissions(Permissions::from_mode(mode))
    }
}

/// Walk from the canonical config directory without following any symlink.
/// A source tree can contain arbitrary UTF-8 or non-UTF-8 file names.
fn open_source(base: &Path, relative: &Path) -> io::Result<File> {
    let mut directory: File = open(
        base,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )?
    .into();
    let mut parts = relative.components().peekable();
    while let Some(part) = parts.next() {
        directory = open_child(
            &directory,
            Path::new(part.as_os_str()),
            parts.peek().is_some(),
        )?;
    }
    Ok(directory)
}

fn open_child(directory: &File, name: &Path, require_directory: bool) -> io::Result<File> {
    let stat = statat(directory, name, AtFlags::SYMLINK_NOFOLLOW)?;
    let kind = FileType::from_raw_mode(stat.st_mode);
    if kind == FileType::Symlink {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "copy source contains a symlink",
        ));
    }
    if !matches!(kind, FileType::RegularFile | FileType::Directory) {
        return Err(unsupported_source());
    }
    let mut flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
    if require_directory || kind == FileType::Directory {
        flags |= OFlags::DIRECTORY;
    }
    let file: File = openat(directory, name, flags, Mode::empty())?.into();
    let metadata = file.metadata()?;
    if !metadata.is_file() && !metadata.is_dir() {
        return Err(unsupported_source());
    }
    Ok(file)
}

fn unsupported_source() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        "source must be a regular file or directory",
    )
}

fn escaped_source() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        "source resolves outside the config directory",
    )
}
