//! Review and fingerprint project-owned customizations using directory-relative, no-follow opens.
use crate::config::{harn_home, private_dir};
use nix::{
    dir::Dir,
    fcntl::{OFlag, openat},
    sys::stat::Mode,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    ffi::OsStr,
    fs::{self, File},
    io::{self, Read, Write},
    os::unix::{ffi::OsStrExt, fs::OpenOptionsExt},
    path::{Path, PathBuf},
    process::Command,
};

const CONFIGS: &[&str] = &[
    ".harn/config.json",
    ".harn/SYSTEM.md",
    ".harn/APPEND_SYSTEM.md",
    ".claude/settings.json",
    ".claude/settings.local.json",
    ".codex/hooks.json",
];
const DIRS: &[&str] = &[
    ".harn/commands",
    ".harn/hooks",
    ".claude/commands",
    ".claude/hooks",
    ".codex/hooks",
];

pub fn project_root(cwd: &Path) -> io::Result<PathBuf> {
    let cwd = cwd.canonicalize()?;
    if !cwd.is_dir() {
        return Err(io::Error::other("expected a project directory"));
    }
    if cwd.ancestors().any(|p| p.join(".git").exists()) {
        let out = Command::new("/usr/bin/git")
            .env_clear()
            .current_dir(&cwd)
            .args(["rev-parse", "--show-toplevel"])
            .output()?;
        if out.status.success() {
            let path = OsStr::from_bytes(out.stdout.strip_suffix(b"\n").unwrap_or(&out.stdout));
            return Path::new(path).canonicalize();
        }
    }
    Ok(cwd)
}

#[derive(Clone, Debug, Serialize, Deserialize, Eq, PartialEq)]
pub struct Fingerprint {
    pub config: Option<String>,
    pub manifest: String,
}

pub struct Snapshot {
    pub root: PathBuf,
    pub fingerprint: Fingerprint,
    pub files: Vec<PathBuf>,
    pub(crate) contents: BTreeMap<PathBuf, Vec<u8>>,
}

pub(crate) fn open(dir: &File, name: &OsStr, directory: bool) -> io::Result<File> {
    let mut flags = OFlag::O_RDONLY | OFlag::O_NOFOLLOW | OFlag::O_CLOEXEC | OFlag::O_NONBLOCK;
    if directory {
        flags |= OFlag::O_DIRECTORY;
    }
    Ok(File::from(openat(dir, name, flags, Mode::empty())?))
}

struct Walker {
    files: BTreeMap<PathBuf, Option<Vec<u8>>>,
    remaining: u64,
    count: usize,
}

impl Walker {
    fn visit(&mut self, file: File, path: PathBuf, tree: bool) -> io::Result<()> {
        self.count += 1;
        if self.count > 4096 || path.components().count() > 64 {
            return Err(io::Error::other("project customization tree too large"));
        }
        let meta = file.metadata()?;
        if tree && meta.is_dir() {
            let mut dir = Dir::from_fd(file.try_clone()?.into())?;
            for entry in dir.iter() {
                let entry = entry?;
                let name = OsStr::from_bytes(entry.file_name().to_bytes());
                if name == "." || name == ".." {
                    continue;
                }
                self.visit(open(&file, name, false)?, path.join(name), true)?;
            }
        } else if meta.is_file() {
            let limit = if tree {
                self.remaining
            } else {
                self.remaining.min(super::LIMIT as u64)
            };
            let mut data = vec![];
            file.take(limit + 1).read_to_end(&mut data)?;
            if data.len() as u64 > limit {
                return Err(io::Error::other("project customization exceeds size limit"));
            }
            self.remaining -= data.len() as u64;
            self.files.insert(path, Some(data));
        } else {
            return Err(io::Error::other(format!(
                "expected regular customization file: {}",
                path.display()
            )));
        }
        Ok(())
    }
}

pub fn has_customizations(root: &Path) -> bool {
    let user_root = crate::config::home_dir()
        .and_then(|p| p.canonicalize())
        .is_ok_and(|p| p == root);
    CONFIGS
        .iter()
        .chain(DIRS)
        .filter(|p| !user_root || !p.starts_with(".claude/"))
        .any(|p| {
            let path = root.join(p);
            path.parent()
                .is_some_and(|p| p.symlink_metadata().is_ok_and(|m| m.is_symlink()))
                || path.symlink_metadata().is_ok()
        })
}

impl Snapshot {
    pub fn read(root: &Path) -> io::Result<Self> {
        let base = fs::OpenOptions::new()
            .read(true)
            .custom_flags(nix::libc::O_NOFOLLOW | nix::libc::O_DIRECTORY)
            .open(root)?;
        let home = crate::config::home_dir()?.canonicalize()?;
        let mut walker = Walker {
            files: BTreeMap::new(),
            remaining: 32 << 20,
            count: 0,
        };
        for name in CONFIGS.iter().chain(DIRS) {
            let path = Path::new(name);
            let tree = DIRS.contains(name);
            // The user's Claude directory is outside project discovery.
            if path.starts_with(".claude") && home == root {
                continue;
            }
            let entry = open(&base, path.parent().unwrap().as_os_str(), true)
                .and_then(|dir| open(&dir, path.file_name().unwrap(), tree));
            match entry {
                Ok(f) => walker.visit(f, path.into(), tree)?,
                Err(e) if e.kind() == io::ErrorKind::NotFound => {
                    if !tree {
                        walker.files.insert(path.into(), None);
                    }
                }
                Err(e) => return Err(io::Error::other(format!("{}: {e}", path.display()))),
            }
        }
        let mut digest = Sha256::new();
        let mut files = vec![];
        let mut contents = BTreeMap::new();
        for (path, data) in walker.files {
            let name = path.as_os_str().as_bytes();
            digest.update((name.len() as u64).to_be_bytes());
            digest.update(name);
            if let Some(bytes) = data {
                digest.update([1]);
                digest.update((bytes.len() as u64).to_be_bytes());
                digest.update(&bytes);
                files.push(path.clone());
                if CONFIGS.iter().any(|s| path == Path::new(s))
                    || (path.extension() == Some("md".as_ref())
                        && (path.starts_with(".harn/commands")
                            || path.starts_with(".claude/commands")))
                {
                    contents.insert(path, bytes);
                }
            } else {
                digest.update([0]);
            }
        }
        let config = contents
            .get(Path::new(".harn/config.json"))
            .map(|b| hex(&Sha256::digest(b)));
        Ok(Self {
            root: root.into(),
            files,
            contents,
            fingerprint: Fingerprint {
                config,
                manifest: hex(&digest.finalize()),
            },
        })
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

type Grants = BTreeMap<PathBuf, Fingerprint>;

fn read_store(home: &Path) -> io::Result<Grants> {
    match fs::OpenOptions::new()
        .read(true)
        .custom_flags(nix::libc::O_NOFOLLOW | nix::libc::O_NONBLOCK)
        .open(home.join("trust.json"))
        .and_then(super::read_bytes)
    {
        Ok(data) => serde_json::from_slice(&data).map_err(io::Error::other),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Grants::new()),
        Err(e) => Err(e),
    }
}

fn locked(home: &Path, write: bool) -> io::Result<File> {
    let f = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags(nix::libc::O_NOFOLLOW)
        .open(home.join("trust.lock"))?;
    if write {
        f.lock()?;
    } else {
        f.lock_shared()?;
    }
    Ok(f)
}

pub fn grants() -> io::Result<Grants> {
    let home = harn_home()?;
    if !home.join("trust.json").try_exists()? {
        return Ok(Grants::new());
    }
    let _lock = locked(&home, false)?;
    read_store(&home)
}

pub fn update(root: &Path, fingerprint: Option<&Fingerprint>) -> io::Result<()> {
    let home = harn_home()?;
    private_dir(&home)?;
    let _lock = locked(&home, true)?;
    let mut grants = read_store(&home)?;
    if let Some(f) = fingerprint {
        if &Snapshot::read(root)?.fingerprint != f {
            return Err(io::Error::other("project_trust_changed"));
        }
        grants.insert(root.into(), f.clone());
    } else {
        grants.remove(root);
    }
    let mut file = tempfile::NamedTempFile::new_in(&home)?;
    crate::config::private_file(file.as_file())?;
    serde_json::to_writer_pretty(&mut file, &grants)?;
    file.write_all(b"\n")?;
    if file.as_file().metadata()?.len() > super::LIMIT as u64 {
        return Err(io::Error::other("trust store size limit reached"));
    }
    file.as_file().sync_all()?;
    file.persist(home.join("trust.json"))?;
    File::open(home)?.sync_all()
}
