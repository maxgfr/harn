use super::*;
fn paths(dir: &Path) -> io::Result<Vec<PathBuf>> {
    match fs::read_dir(dir) {
        Ok(entries) => entries.map(|entry| entry.map(|e| e.path())).collect(),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(vec![]),
        Err(e) => Err(e),
    }
}

fn is_session(path: &Path) -> bool {
    path.extension().is_some_and(|ext| ext == "jsonl")
        && path.symlink_metadata().is_ok_and(|m| m.is_file())
}

impl Session {
    pub fn open(id_or_path: impl AsRef<Path>) -> io::Result<Self> {
        Self::open_at(&harn_home()?, id_or_path.as_ref())
    }

    pub(super) fn open_at(root: &Path, id_or_path: &Path) -> io::Result<Self> {
        let prefix = id_or_path.to_string_lossy();
        if prefix.is_empty() || !prefix.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Self::from_path(id_or_path.into(), false);
        }
        Self::protect_dirs(root)?;
        let mut matches = Vec::new();
        for dir in paths(&root.join("sessions"))?
            .into_iter()
            .filter(|p| p.symlink_metadata().is_ok_and(|m| m.is_dir()))
        {
            for path in paths(&dir)?.into_iter().filter(|p| is_session(p)) {
                if path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .and_then(|s| s.rsplit_once('_'))
                    .is_some_and(|(_, id)| id.starts_with(prefix.as_ref()))
                {
                    matches.push(path);
                }
            }
        }
        match matches.len() {
            0 => Err(io::Error::new(io::ErrorKind::NotFound, "session not found")),
            1 => Self::from_path(matches.remove(0), true),
            _ => Err(io::Error::other(
                "ambiguous session ID; specify a longer prefix",
            )),
        }
    }

    fn from_path(path: PathBuf, managed: bool) -> io::Result<Self> {
        let header = read_header(&mut BufReader::new(open_regular(&path, false)?))?;
        Ok(Self {
            path,
            header,
            managed,
            lease: None,
        })
    }

    pub fn for_usage(cwd: Option<&Path>) -> io::Result<Vec<Self>> {
        Ok(Self::for_usage_counted(cwd)?.0)
    }

    /// Sessions to account for, and how many transcripts are too damaged to tell.
    pub fn for_usage_counted(cwd: Option<&Path>) -> io::Result<(Vec<Self>, usize)> {
        let root = harn_home()?;
        Self::protect_dirs(&root)?;
        let project = cwd.map(crate::hooks::trust::project_root).transpose()?;
        let mut sessions = Vec::new();
        let mut damaged = 0;
        for dir in paths(&root.join("sessions"))?
            .into_iter()
            .filter(|p| p.symlink_metadata().is_ok_and(|m| m.is_dir()))
        {
            for path in paths(&dir)?.into_iter().filter(|p| is_session(p)) {
                let session = match Self::from_path(path.clone(), true) {
                    Ok(s) => s,
                    Err(e) => {
                        // Without one complete line, nothing was ever recorded.
                        damaged += usize::from(
                            fs::read(&path).map_or(true, |bytes| bytes.contains(&b'\n')),
                        );
                        eprintln!(
                            "{}",
                            crate::terminal::stderr(&format!(
                                "harn: skipped session {}: {e}",
                                path.display()
                            ))
                        );
                        continue;
                    }
                };
                if project.as_ref().is_none_or(|root| {
                    session.header.cwd == *root
                        || (session.header.cwd.starts_with(root)
                            && session
                                .header
                                .cwd
                                .ancestors()
                                .find(|dir| dir.join(".git").exists())
                                == Some(root.as_path()))
                }) {
                    sessions.push(session);
                }
            }
        }
        Ok((sessions, damaged))
    }

    pub fn list(cwd: &Path) -> io::Result<Vec<SessionInfo>> {
        Self::list_at(&harn_home()?, cwd)
    }

    fn protect_dirs(root: &Path) -> io::Result<()> {
        let sessions = root.join("sessions");
        match sessions.symlink_metadata() {
            Ok(m) if m.is_dir() => {
                private_dir(root)?;
                private_dir(&sessions)?;
            }
            Ok(_) => return Err(invalid("sessions must be a directory")),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
        Ok(())
    }

    pub(super) fn list_at(root: &Path, cwd: &Path) -> io::Result<Vec<SessionInfo>> {
        Self::protect_dirs(root)?;
        let mut list = Vec::new();
        let mut dirs = vec![slug(cwd)];
        let old = legacy_slug(cwd);
        if old.len() <= 255 {
            dirs.push(old);
        }
        for dir in dirs {
            let dir = root.join("sessions").join(dir);
            if !dir.symlink_metadata().is_ok_and(|m| m.is_dir()) {
                continue;
            }
            private_dir(&dir)?;
            for path in paths(&dir)?.into_iter().filter(|p| is_session(p)) {
                match Self::preview(&path, cwd) {
                    Ok(Some(entry)) => list.push(entry),
                    Ok(None) => {}
                    Err(e) => eprintln!(
                        "harn: {}",
                        crate::terminal::stderr(&format!(
                            "skipped session {}: {e}",
                            path.display()
                        ))
                    ),
                }
            }
        }
        list.sort_by(|a, b| {
            b.0.cmp(&a.0)
                .then_with(|| b.1.session.path.cmp(&a.1.session.path))
        });
        Ok(list.into_iter().map(|(_, info)| info).collect())
    }

    fn preview(path: &Path, cwd: &Path) -> io::Result<Option<(SystemTime, SessionInfo)>> {
        let file = open_regular(path, false)?;
        let modified = file.metadata()?.modified()?;
        let mut reader = BufReader::new(file);
        let header = read_header(&mut reader)?;
        if header.cwd != cwd {
            return Ok(None);
        }
        let model = header.model.parse().map_err(io::Error::other)?;
        let mut line = Vec::new();
        let mut first_user_line = None;
        let mut title = None;
        let mut scanned = 0;
        while reader.read_until(b'\n', &mut line)? > 0 && line.ends_with(b"\n") {
            scanned += line.len();
            if line.starts_with(br#"{"type":"title""#) {
                if let Ok(Entry::Title { title: t }) = serde_json::from_slice(&line) {
                    title = Some(t);
                }
            } else if first_user_line.is_none() && scanned <= 128 * 1024 {
                match serde_json::from_slice(&line)
                    .map_err(|_| invalid("invalid session record"))?
                {
                    Entry::Message { message, .. } if message.role == Role::User => {
                        first_user_line = message.content.iter().find_map(|b| match b {
                            Block::Text { text } => {
                                Some(text.lines().next().unwrap_or("").chars().take(60).collect())
                            }
                            _ => None,
                        });
                    }
                    _ => {}
                }
            }
            line.clear();
        }
        let first_user_line = first_user_line.unwrap_or_default();
        Ok(Some((
            modified,
            SessionInfo {
                session: Self {
                    path: path.to_owned(),
                    header,
                    managed: true,
                    lease: None,
                },
                model,
                first_user_line,
                title,
            },
        )))
    }

    pub fn latest_for(cwd: &Path) -> io::Result<Option<Self>> {
        Ok(Self::list(cwd)?.into_iter().next().map(|info| info.session))
    }
}
