use nix::{
    fcntl::{OFlag, openat, renameat},
    sys::stat::{Mode, mkdirat},
    unistd::{UnlinkatFlags, unlinkat},
};
use std::{
    ffi::{OsStr, OsString},
    fs::{self, File},
    io::{self, Read, Write},
    os::unix::fs::{MetadataExt, PermissionsExt, fchown},
    path::{Component, Path},
};

/// All leaf operations use the same parent handle. For a permission-checked path,
/// descend from the root without following links, including when creating parents.
pub(super) struct Target {
    dir: File,
    name: OsString,
}

impl Target {
    pub fn new(path: &Path, bound: Option<&Path>, create: bool) -> io::Result<Self> {
        let path = match bound {
            Some(target) => target.to_owned(),
            None if path.symlink_metadata().is_ok_and(|m| m.is_symlink()) => path.canonicalize()?,
            None => path.to_owned(),
        };
        let parent = path
            .parent()
            .ok_or_else(|| io::Error::other("missing parent directory"))?;
        let name = path
            .file_name()
            .ok_or_else(|| io::Error::other("missing file name"))?
            .to_owned();
        let dir = if bound.is_some() {
            let flags = OFlag::O_RDONLY | OFlag::O_DIRECTORY | OFlag::O_CLOEXEC | OFlag::O_NOFOLLOW;
            let mut dir = File::open("/")?;
            for component in parent
                .strip_prefix("/")
                .map_err(io::Error::other)?
                .components()
            {
                let Component::Normal(part) = component else {
                    return Err(io::Error::other("invalid bound path"));
                };
                let fd = match openat(&dir, part, flags, Mode::empty()) {
                    Err(nix::errno::Errno::ENOENT) if create => {
                        match mkdirat(&dir, part, Mode::from_bits_truncate(0o777)) {
                            Ok(()) | Err(nix::errno::Errno::EEXIST) => {}
                            Err(e) => return Err(e.into()),
                        }
                        openat(&dir, part, flags, Mode::empty())?
                    }
                    result => result?,
                };
                dir = fd.into();
            }
            dir
        } else {
            if create {
                fs::create_dir_all(parent)?;
            }
            File::open(parent)?
        };
        Ok(Self { dir, name })
    }

    fn open(&self, name: &OsStr, flags: OFlag, mode: nix::libc::mode_t) -> io::Result<File> {
        Ok(openat(
            &self.dir,
            name,
            flags | OFlag::O_NOFOLLOW | OFlag::O_CLOEXEC | OFlag::O_NONBLOCK,
            Mode::from_bits_truncate(mode),
        )?
        .into())
    }

    pub fn reader(&self) -> io::Result<File> {
        self.open(&self.name, OFlag::O_RDONLY, 0)
    }

    pub fn read_text(&self) -> io::Result<String> {
        let mut file = self.reader()?;
        if !file.metadata()?.is_file() {
            return Err(io::Error::other("edit requires a regular file"));
        }
        let mut text = String::new();
        file.read_to_string(&mut text)?;
        Ok(text)
    }

    pub fn replace(&self, bytes: &[u8], expected: Option<&[u8]>) -> io::Result<bool> {
        self.dir.lock()?;
        match nix::sys::stat::fstatat(
            &self.dir,
            self.name.as_os_str(),
            nix::fcntl::AtFlags::AT_SYMLINK_NOFOLLOW,
        ) {
            Ok(s) if (s.st_mode & nix::libc::S_IFMT) != nix::libc::S_IFREG => {
                return Err(io::Error::other("destination must be a regular file"));
            }
            Ok(_) | Err(nix::errno::Errno::ENOENT) => {}
            Err(e) => return Err(e.into()),
        }
        let existing = match self.open(&self.name, OFlag::O_WRONLY, 0) {
            Ok(f) => {
                let meta = f.metadata()?;
                if !meta.is_file() {
                    return Err(io::Error::other("destination must be a regular file"));
                }
                Some(meta)
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => None,
            Err(e) => return Err(e),
        };
        let random = getrandom::u64().map_err(io::Error::other)?;
        let tmp = format!(".harn-{random:016x}.tmp");
        let mut staged = self.open(
            tmp.as_ref(),
            OFlag::O_CREAT | OFlag::O_EXCL | OFlag::O_WRONLY,
            if existing.is_some() { 0o600 } else { 0o666 },
        )?;
        let result = (|| {
            staged.write_all(bytes)?;
            if let Some(meta) = &existing {
                let current = staged.metadata()?;
                if current.uid() != meta.uid() || current.gid() != meta.gid() {
                    fchown(&staged, Some(meta.uid()), Some(meta.gid()))?;
                }
                staged.set_permissions(fs::Permissions::from_mode(meta.mode() & 0o1777))?;
            }
            staged.sync_all()?;
            if let Some(expected) = expected
                && self.read_text()?.as_bytes() != expected
            {
                return Err(io::Error::other("file changed since it was read"));
            }
            renameat(&self.dir, tmp.as_str(), &self.dir, self.name.as_os_str())?;
            Ok(())
        })();
        if result.is_err() {
            let _ = unlinkat(&self.dir, tmp.as_str(), UnlinkatFlags::NoRemoveDir);
        }
        result?;
        self.dir.sync_all()?;
        Ok(existing.is_none())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preserves_mode_and_refuses_stale_edits() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("script");
        fs::write(&p, "before").unwrap();
        fs::set_permissions(&p, fs::Permissions::from_mode(0o6750)).unwrap();
        Target::new(&p, None, false)
            .unwrap()
            .replace(b"after", Some(b"before"))
            .unwrap();
        assert_eq!(p.metadata().unwrap().permissions().mode() & 0o777, 0o750);
        assert!(
            Target::new(&p, None, false)
                .unwrap()
                .replace(b"wrong", Some(b"before"))
                .is_err()
        );
        assert_eq!(fs::read(&p).unwrap(), b"after");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }
}
