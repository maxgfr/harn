use std::{
    fs,
    io::{self, Read, Write},
    os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt, fchown},
    path::Path,
};

pub(super) fn read_text(path: &Path) -> io::Result<String> {
    let mut file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(nix::libc::O_NONBLOCK)
        .open(path)?;
    if !file.metadata()?.is_file() {
        return Err(io::Error::other("edit requires a regular file"));
    }
    let mut text = String::new();
    file.read_to_string(&mut text)?;
    Ok(text)
}

/// Replace a directory entry only after the complete new contents are durable.
pub(super) fn replace(path: &Path, bytes: &[u8], expected: Option<&[u8]>) -> io::Result<bool> {
    let path = match path.symlink_metadata() {
        Ok(meta) if meta.is_symlink() => path.canonicalize()?,
        Ok(_) => path.to_owned(),
        Err(e) if e.kind() == io::ErrorKind::NotFound => path.to_owned(),
        Err(e) => return Err(e),
    };
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::other("missing parent directory"))?;
    let dir = fs::File::open(parent)?;
    // Serialize cooperating harn writers across rename.
    dir.lock()?;
    let existing = match path.symlink_metadata() {
        Ok(meta) if meta.is_file() => {
            fs::OpenOptions::new()
                .write(true)
                .custom_flags(nix::libc::O_NOFOLLOW | nix::libc::O_NONBLOCK)
                .open(&path)?;
            Some(meta)
        }
        Ok(_) => return Err(io::Error::other("destination must be a regular file")),
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => return Err(e),
    };
    let mut temp = tempfile::Builder::new()
        .permissions(fs::Permissions::from_mode(if existing.is_some() {
            0o600
        } else {
            0o666
        }))
        .tempfile_in(parent)?;
    temp.write_all(bytes)?;
    let created = existing.is_none();
    if let Some(meta) = existing {
        let staged = temp.as_file().metadata()?;
        if staged.uid() != meta.uid() || staged.gid() != meta.gid() {
            fchown(temp.as_file(), Some(meta.uid()), Some(meta.gid()))?;
        }
        // A content edit invalidates the privilege granted to the old executable.
        temp.as_file()
            .set_permissions(fs::Permissions::from_mode(meta.mode() & 0o1777))?;
    }
    temp.as_file().sync_all()?;
    if let Some(expected) = expected
        && read_text(&path)?.as_bytes() != expected
    {
        return Err(io::Error::other("file changed since it was read"));
    }
    temp.persist(&path)?;
    dir.sync_all()?;
    Ok(created)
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
        replace(&p, b"after", Some(b"before")).unwrap();
        assert_eq!(p.metadata().unwrap().permissions().mode() & 0o777, 0o750);
        assert!(replace(&p, b"wrong", Some(b"before")).is_err());
        assert_eq!(fs::read(&p).unwrap(), b"after");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }
}
