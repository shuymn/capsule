use crate::{LIMIT, wire::Snapshot};
use std::{
    ffi::OsStr,
    fs::{self, OpenOptions},
    io::Read,
    os::unix::{
        ffi::OsStrExt,
        fs::{MetadataExt, OpenOptionsExt},
    },
    path::{Path, PathBuf},
};

pub type Stamp = (u64, u64, i64, i64, u64);

pub fn stamp(path: &Path) -> Option<Stamp> {
    let m = path.metadata().ok()?;
    Some((m.dev(), m.ino(), m.mtime(), m.mtime_nsec(), m.len()))
}

fn open_read(path: &Path, flags: i32) -> Option<Vec<u8>> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | flags)
        .open(path)
        .ok()?;
    if !file.metadata().ok()?.is_file() {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(LIMIT as u64 + 1).read_to_end(&mut bytes).ok()?;
    (bytes.len() <= LIMIT).then_some(bytes)
}

pub fn read(path: &Path) -> Option<Vec<u8>> {
    open_read(path, 0)
}

fn clean_parents(cwd: &Path, rel: &Path) -> bool {
    rel.ancestors()
        .skip(1)
        .take_while(|p| !p.as_os_str().is_empty())
        .all(|p| cwd.join(p).symlink_metadata().is_ok_and(|m| m.is_dir()))
}

pub fn is_regular(cwd: &Path, rel: &Path) -> bool {
    clean_parents(cwd, rel) && cwd.join(rel).symlink_metadata().is_ok_and(|m| m.is_file())
}

pub fn read_regular(cwd: &Path, rel: &Path) -> Option<Vec<u8>> {
    clean_parents(cwd, rel).then(|| open_read(&cwd.join(rel), libc::O_NOFOLLOW))?
}

fn text(path: &Path) -> Option<String> {
    Some(String::from_utf8_lossy(&read(path)?).trim().to_owned())
}

fn repository(cwd: &Path) -> Option<(&Path, PathBuf)> {
    for dir in cwd.ancestors().take(128) {
        let path = dir.join(".git");
        let Ok(m) = path.metadata() else { continue };
        if m.is_dir() {
            return Some((dir, path));
        }
        if m.is_file()
            && let Some(bytes) = read(&path)
            && let Some(target) = bytes.strip_prefix(b"gitdir: ")
        {
            return Some((dir, dir.join(OsStr::from_bytes(target.trim_ascii_end()))));
        }
    }
    None
}

fn operation(dir: &Path) -> Option<String> {
    for (name, current, total) in [
        ("rebase-merge", "msgnum", "end"),
        ("rebase-apply", "next", "last"),
    ] {
        let d = dir.join(name);
        if !d.is_dir() {
            continue;
        }
        let label = if name == "rebase-apply" && d.join("applying").exists() {
            "AM"
        } else {
            "REBASING"
        };
        let number = |p: &str| text(&d.join(p))?.parse::<usize>().ok();
        return Some(match (number(current), number(total)) {
            (Some(n), Some(m)) => format!("({label} {n}/{m})"),
            _ => format!("({label})"),
        });
    }
    [
        ("MERGE_HEAD", "MERGING"),
        ("CHERRY_PICK_HEAD", "CHERRY-PICKING"),
        ("REVERT_HEAD", "REVERTING"),
        ("BISECT_LOG", "BISECTING"),
    ]
    .into_iter()
    .find(|(file, _)| dir.join(file).exists())
    .map(|(_, label)| format!("({label})"))
}

fn oid(s: &str) -> Option<String> {
    (matches!(s.len(), 40 | 64) && s.bytes().all(|b| b.is_ascii_hexdigit())).then(|| s.to_owned())
}

#[derive(Default, PartialEq, Clone)]
pub struct Head {
    pub root: Option<PathBuf>,
    pub branch: Option<String>,
    pub oid: Option<String>,
    pub state: Option<String>,
}

#[derive(Default)]
pub struct Context {
    pub directory: String,
    pub readonly: bool,
    pub head: Head,
}

impl Context {
    pub fn scan(s: &Snapshot, git: bool) -> Self {
        let cwd = &s.cwd;
        let mut head = Head::default();
        let directory = if let Some((root, dir)) = repository(cwd) {
            if git {
                head.root = Some(root.to_owned());
                head.state = operation(&dir);
                if let Some(value) = text(&dir.join("HEAD")) {
                    if let Some(name) = value.strip_prefix("ref: refs/heads/") {
                        head.branch = Some(name.into());
                    } else {
                        head.oid = oid(&value);
                    }
                }
            }
            if cwd == root {
                root.file_name()
                    .unwrap_or(root.as_os_str())
                    .to_string_lossy()
                    .into_owned()
            } else {
                cwd.strip_prefix(root)
                    .expect("repository root is a cwd ancestor")
                    .to_string_lossy()
                    .into_owned()
            }
        } else if let Some(home) = s.env("HOME").filter(|h| !h.is_empty())
            && let Ok(suffix) = cwd.strip_prefix(home)
        {
            Path::new("~")
                .join(suffix)
                .to_string_lossy()
                .trim_end_matches('/')
                .to_owned()
        } else {
            cwd.to_string_lossy().into_owned()
        };
        Self {
            directory,
            readonly: fs::metadata(cwd).is_ok_and(|m| m.permissions().readonly()),
            head,
        }
    }
}

#[derive(Default)]
pub struct Git {
    pub head: Head,
    pub indicators: String,
}

impl Git {
    pub fn new(mut head: Head, status: Option<&str>) -> Self {
        let mut counts = [0usize; 7];
        let (mut ahead, mut behind) = (0, 0);
        for line in status.unwrap_or_default().lines() {
            if let Some(name) = line.strip_prefix("# branch.head ") {
                head.branch = (name != "(detached)").then(|| name.to_owned());
            } else if head.branch.is_none()
                && let Some(id) = line.strip_prefix("# branch.oid ")
            {
                head.oid = oid(id);
            } else if let Some(ab) = line
                .strip_prefix("# branch.ab +")
                .and_then(|s| s.split_once(" -"))
            {
                ahead = ab.0.parse().unwrap_or(0);
                behind = ab.1.parse().unwrap_or(0);
            } else if let Some(n) = line.strip_prefix("# stash ") {
                counts[1] = n.parse().unwrap_or(0);
            } else {
                match line.as_bytes() {
                    [b'u', b' ', ..] => counts[0] += 1,
                    [b'?', b' ', ..] => counts[6] += 1,
                    [kind @ (b'1' | b'2'), b' ', x, y, ..] => {
                        counts[2] += usize::from(*x == b'D' || *y == b'D');
                        counts[3] += usize::from(*kind == b'2');
                        counts[4] += usize::from(*y != b'.');
                        counts[5] += usize::from(*x != b'.');
                    }
                    _ => {}
                }
            }
        }
        let mut indicators: String = "=$✘»!+?"
            .chars()
            .zip(counts)
            .filter_map(|(c, n)| (n > 0).then_some(c))
            .collect();
        indicators.push_str(match (ahead > 0, behind > 0) {
            (true, true) => "⇕",
            (true, false) => "⇡",
            (false, true) => "⇣",
            _ => "",
        });
        Self { head, indicators }
    }
}
