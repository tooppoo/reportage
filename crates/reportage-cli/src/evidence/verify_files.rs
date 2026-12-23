//! Descriptor-relative reads. Each component is opened without following symlinks;
//! the final descriptor is checked before reading it.
use std::fs::File;
use std::io;
use std::path::Path;

#[cfg(unix)]
use rustix::fs::{Mode, OFlags, open, openat};

pub struct Bundle {
    #[cfg(unix)]
    root: File,
}

impl Bundle {
    #[cfg(unix)]
    pub fn open(path: &Path) -> io::Result<Self> {
        let root = open(
            path,
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        )?;
        Ok(Self { root: root.into() })
    }

    #[cfg(not(unix))]
    pub fn open(_: &Path) -> io::Result<Self> {
        Err(io::ErrorKind::Unsupported.into())
    }

    #[cfg(unix)]
    pub fn file(&self, path: &str) -> io::Result<File> {
        let mut components = path.split('/').peekable();
        let mut directory = self.root.try_clone()?;
        while let Some(component) = components.next() {
            if !safe_component(component) {
                return Err(io::ErrorKind::InvalidInput.into());
            }
            let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::NONBLOCK;
            if components.peek().is_some() {
                directory = openat(
                    &directory,
                    component,
                    flags | OFlags::DIRECTORY,
                    Mode::empty(),
                )?
                .into();
            } else {
                return open_regular(&directory, component, flags);
            }
        }
        Err(io::ErrorKind::InvalidInput.into())
    }

    #[cfg(not(unix))]
    pub fn file(&self, _: &str) -> io::Result<File> {
        Err(io::ErrorKind::Unsupported.into())
    }
}

pub fn safe_component(component: &str) -> bool {
    !component.is_empty()
        && component != "."
        && component != ".."
        && !component.contains(['/', '\0'])
}

/// Linux can inspect the inode without opening it for I/O, then reopen the pinned
/// regular file through procfs. A special file never receives a read-open.
#[cfg(target_os = "linux")]
fn open_regular(directory: &File, component: &str, flags: OFlags) -> io::Result<File> {
    use std::os::fd::AsRawFd;
    let pinned: File = openat(
        directory,
        component,
        OFlags::PATH | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )?
    .into();
    let file_type = pinned.metadata()?.file_type();
    if file_type.is_symlink() {
        return Err(rustix::io::Errno::LOOP.into());
    }
    if !file_type.is_file() {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let descriptor = format!("/proc/self/fd/{}", pinned.as_raw_fd());
    // This is the verifier's own descriptor, not a path supplied by the manifest.
    // Unlike a bundle symlink it intentionally resolves to the already checked inode.
    let file = open(&descriptor, flags - OFlags::NOFOLLOW, Mode::empty()).map_err(|error| {
        if error == rustix::io::Errno::NOENT {
            io::Error::from(io::ErrorKind::Unsupported)
        } else {
            error.into()
        }
    })?;
    Ok(file.into())
}

/// On other Unix systems preflight the type without following links. The open
/// itself refuses links and the resulting descriptor is checked again.
#[cfg(all(unix, not(target_os = "linux")))]
fn open_regular(directory: &File, component: &str, flags: OFlags) -> io::Result<File> {
    use rustix::fs::{AtFlags, FileType, statat};
    let stat = statat(directory, component, AtFlags::SYMLINK_NOFOLLOW)?;
    match FileType::from_raw_mode(stat.st_mode) {
        FileType::RegularFile => {}
        FileType::Symlink => return Err(rustix::io::Errno::LOOP.into()),
        _ => return Err(io::ErrorKind::InvalidData.into()),
    }
    let file: File = openat(directory, component, flags, Mode::empty())?.into();
    if !file.metadata()?.is_file() {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(file)
}
