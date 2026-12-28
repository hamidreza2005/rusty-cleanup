//! The deletion log: a text file with one JSON record per line, only ever
//! added to. Each item gets a line before it is touched and one after, so
//! even a crash halfway leaves a trace.

use crate::delete::Mode;
use crate::scan;
use serde::{Deserialize, Serialize};
use std::fs::OpenOptions;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

pub const FILE: &str = "deletions.jsonl";

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
pub enum How {
    RecycleBin,
    Permanent,
    /// The whole Recycle Bin of a drive was emptied.
    EmptiedBin,
}

impl From<Mode> for How {
    fn from(mode: Mode) -> Self {
        match mode {
            Mode::RecycleBin => How::RecycleBin,
            Mode::Permanent => How::Permanent,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    /// About to be deleted. Still the last word on an item only if the app
    /// was cut off before it could write down the result.
    Started,
    Deleted,
    /// Some of it went, some is still there.
    Partly,
    /// Nothing went.
    Failed,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, Debug)]
pub struct Entry {
    /// Unix seconds.
    pub at: u32,
    pub how: How,
    pub status: Status,
    /// What was deleted, or the drive whose bin was emptied.
    pub path: String,
    /// Bytes that went. For [`Status::Started`], the size of the item.
    pub size: u64,
    /// How many things couldn't be deleted.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub problems: usize,
    /// Why the first of them couldn't.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

fn is_zero(n: &usize) -> bool {
    *n == 0
}

impl Entry {
    pub fn started(how: How, path: &Path, size: u64) -> Self {
        let path = path.display().to_string();
        Entry { at: scan::now(), how, status: Status::Started, path, size, problems: 0, reason: None }
    }
}

/// Where deletions are written down.
#[derive(Clone, Debug)]
pub struct Log {
    file: Option<PathBuf>,
}

impl Log {
    /// `data_dir` is the app's own folder, `None` if there isn't one.
    pub fn new(data_dir: Option<&Path>) -> Self {
        Log { file: data_dir.map(|d| d.join(FILE)) }
    }

    pub fn file(&self) -> Option<&Path> {
        self.file.as_deref()
    }

    pub fn add(&self, entry: &Entry) -> io::Result<()> {
        let path = self.file.as_ref().ok_or_else(|| io::Error::other("there is no folder to keep it in"))?;
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let mut line = serde_json::to_vec(entry)?;
        line.push(b'\n');
        let mut f = OpenOptions::new().read(true).append(true).create(true).open(path)?;
        // A line cut off by a crash or full disk must not swallow this one.
        if f.seek(SeekFrom::End(0))? > 0 {
            let mut last = [0];
            f.seek(SeekFrom::End(-1))?;
            f.read_exact(&mut last)?;
            if last != *b"\n" {
                line.insert(0, b'\n');
            }
        }
        f.write_all(&line)
    }

    /// Everything deleted so far, newest first. Lines that make no sense are
    /// skipped; no file yet means nothing was deleted yet.
    pub fn read(&self) -> io::Result<Vec<Entry>> {
        let Some(path) = &self.file else { return Ok(Vec::new()) };
        let text = match std::fs::read(path) {
            Ok(text) => text,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(e),
        };
        let mut entries: Vec<Entry> = Vec::new();
        for line in text.split(|&b| b == b'\n') {
            let Ok(new) = serde_json::from_slice::<Entry>(line) else { continue };
            // A result takes the place of the line that announced it.
            let open = |e: &&mut Entry| e.status == Status::Started && e.path == new.path && e.how == new.how;
            match entries.iter_mut().rev().find(open) {
                Some(started) if new.status != Status::Started => *started = new,
                _ => entries.push(new),
            }
        }
        entries.reverse();
        Ok(entries)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(path: &str, status: Status) -> Entry {
        Entry { status, ..Entry::started(How::Permanent, Path::new(path), 7) }
    }

    fn log() -> (tempfile::TempDir, Log) {
        let dir = tempfile::tempdir().unwrap();
        // The folder doesn't exist before the first deletion.
        let log = Log::new(Some(&dir.path().join("new")));
        (dir, log)
    }

    #[test]
    fn results_replace_announcements_newest_first() {
        let (_dir, log) = log();
        assert_eq!(log.read().unwrap(), []);
        let odd = "C:\\a \"quoted\"\nسند.pdf";
        for e in [
            entry(odd, Status::Started),
            entry(odd, Status::Deleted),
            entry("b", Status::Started),
            Entry { problems: 2, reason: Some("In use".into()), ..entry("b", Status::Partly) },
            entry("cut off", Status::Started),
        ] {
            log.add(&e).unwrap();
        }
        let seen: Vec<_> = log.read().unwrap().into_iter().map(|e| (e.path, e.status, e.problems)).collect();
        let expected = [("cut off", Status::Started, 0), ("b", Status::Partly, 2), (odd, Status::Deleted, 0)];
        assert_eq!(seen, expected.map(|(p, s, n)| (p.to_string(), s, n)));
    }

    #[test]
    fn a_damaged_line_costs_only_itself() {
        let (_dir, log) = log();
        log.add(&entry("a", Status::Deleted)).unwrap();
        let mut f = OpenOptions::new().append(true).open(log.file().unwrap()).unwrap();
        f.write_all(b"{\"at\":1,\"how\":\"perm").unwrap();
        log.add(&entry("b", Status::Deleted)).unwrap();
        let paths: Vec<_> = log.read().unwrap().into_iter().map(|e| e.path).collect();
        assert_eq!(paths, ["b", "a"]);
    }

    #[test]
    fn without_a_folder_adding_fails_loudly() {
        assert!(Log::new(None).add(&entry("a", Status::Deleted)).is_err());
    }
}
