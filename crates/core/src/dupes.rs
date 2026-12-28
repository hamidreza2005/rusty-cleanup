//! Finds files with identical contents, reading as little as possible.

use crate::platform::{self, Guard};
use crate::tree::{NodeId, Tree};
use rayon::prelude::*;
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};

const EDGE: u64 = 64 << 10;

#[derive(Default)]
pub struct DupeProgress {
    /// Bytes read so far, and the most that may need reading. The second
    /// number is only known once the quick comparison is done.
    pub done: AtomicU64,
    pub todo: AtomicU64,
    pub unreadable: AtomicU64,
    cancelled: AtomicBool,
}

impl DupeProgress {
    pub fn cancel(&self) {
        self.cancelled.store(true, Relaxed);
    }
    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Relaxed)
    }
}

#[derive(Clone, Debug)]
pub struct DupeGroup {
    /// Newest first.
    pub files: Vec<NodeId>,
    /// Size of one copy.
    pub size: u64,
    /// What deleting all but one would free.
    pub wasted: u64,
}

/// A file worth comparing. Detached from the tree so the search can run
/// while the tree stays in use.
#[derive(Clone, Debug)]
pub struct Candidate {
    pub node: NodeId,
    pub path: PathBuf,
    size: u64,
    alloc: u64,
    modified: u32,
}

/// Files of at least `min` bytes that share their size with another file.
/// Leaves out system folders, links and files that exist only in the cloud.
pub fn candidates(tree: &Tree, min: u64) -> Vec<Candidate> {
    let guarded: HashSet<NodeId> = platform::protected_paths(tree.root_path())
        .iter()
        .filter(|p| p.guard == Guard::Tree)
        .filter_map(|p| tree.find(&p.path))
        .collect();
    let mut by_size: HashMap<u64, Vec<NodeId>> = HashMap::new();
    let mut stack = vec![Tree::ROOT];
    while let Some(id) = stack.pop() {
        if guarded.contains(&id) {
            continue;
        }
        let n = tree.node(id);
        if n.is_file() && n.logical >= min.max(1) && !n.is_cloud() && !n.is_lossy() {
            by_size.entry(n.logical).or_default().push(id);
        }
        stack.extend(tree.children(id));
    }
    by_size
        .into_values()
        .filter(|g| g.len() > 1)
        .flatten()
        .map(|node| {
            let n = tree.node(node);
            Candidate { node, path: tree.path(node), size: n.logical, alloc: n.alloc, modified: n.modified }
        })
        .collect()
}

/// Groups candidates with identical contents, most wasteful first. `None` if
/// cancelled.
pub fn find(candidates: Vec<Candidate>, progress: &DupeProgress) -> Option<Vec<DupeGroup>> {
    let hashed = |list: Vec<Candidate>, hash: &(dyn Fn(&Candidate) -> io::Result<blake3::Hash> + Sync)| {
        let mut groups: HashMap<(u64, blake3::Hash), Vec<Candidate>> = HashMap::new();
        let hashes: Vec<_> = list
            .into_par_iter()
            .filter_map(|c| match hash(&c) {
                Ok(h) => Some(((c.size, h), c)),
                Err(_) => {
                    if !progress.is_cancelled() {
                        progress.unreadable.fetch_add(1, Relaxed);
                    }
                    None
                }
            })
            .collect();
        for (key, c) in hashes {
            groups.entry(key).or_default().push(c);
        }
        groups.into_values().filter(|g| g.len() > 1).collect::<Vec<_>>()
    };

    // Most same-sized files already differ at one end.
    let quick = hashed(candidates, &|c| hash_edges(c, progress));
    if progress.is_cancelled() {
        return None;
    }
    let (small, large): (Vec<_>, Vec<_>) =
        quick.into_iter().map(drop_hard_links).filter(|g| g.len() > 1).partition(|g| g[0].size <= 2 * EDGE);
    let large: Vec<Candidate> = large.into_iter().flatten().collect();
    progress.todo.store(progress.done.load(Relaxed) + large.iter().map(|c| c.size).sum::<u64>(), Relaxed);
    // For small files the edges were the whole file.
    let mut same = small;
    same.extend(hashed(large, &|c| hash_all(&c.path, progress)));
    if progress.is_cancelled() {
        return None;
    }

    let mut groups: Vec<DupeGroup> = same
        .into_iter()
        .map(|mut g| {
            g.sort_by(|a, b| b.modified.cmp(&a.modified).then_with(|| a.path.cmp(&b.path)));
            let sizes = g.iter().map(|c| c.alloc);
            let wasted = sizes.clone().sum::<u64>() - sizes.max().unwrap_or(0);
            DupeGroup { size: g[0].size, wasted, files: g.into_iter().map(|c| c.node).collect() }
        })
        .collect();
    groups.sort_by_key(|g| std::cmp::Reverse(g.wasted));
    Some(groups)
}

/// Two names for the same file share their space, so neither is a waste.
fn drop_hard_links(group: Vec<Candidate>) -> Vec<Candidate> {
    let mut seen = HashSet::new();
    group
        .into_iter()
        .filter(|c| same_file::Handle::from_path(&c.path).is_ok_and(|h| seen.insert(h)))
        .collect()
}

/// Fails if the file is no longer the size it had when it was scanned.
fn open(c: &Candidate) -> io::Result<File> {
    let f = File::open(&c.path)?;
    if f.metadata()?.len() != c.size {
        return Err(io::Error::other("changed since the scan"));
    }
    Ok(f)
}

fn hash_edges(c: &Candidate, progress: &DupeProgress) -> io::Result<blake3::Hash> {
    if progress.is_cancelled() {
        return Err(io::ErrorKind::Interrupted.into());
    }
    let mut f = open(c)?;
    let mut buf = Vec::with_capacity(2 * EDGE as usize);
    if c.size <= 2 * EDGE {
        f.read_to_end(&mut buf)?;
    } else {
        f.by_ref().take(EDGE).read_to_end(&mut buf)?;
        f.seek(SeekFrom::End(-(EDGE as i64)))?;
        f.take(EDGE).read_to_end(&mut buf)?;
    }
    progress.done.fetch_add(buf.len() as u64, Relaxed);
    Ok(blake3::hash(&buf))
}

fn hash_all(path: &Path, progress: &DupeProgress) -> io::Result<blake3::Hash> {
    let mut f = File::open(path)?;
    let mut hasher = blake3::Hasher::new();
    let mut buf = vec![0; 1 << 20];
    loop {
        if progress.is_cancelled() {
            return Err(io::ErrorKind::Interrupted.into());
        }
        match f.read(&mut buf)? {
            0 => return Ok(hasher.finalize()),
            n => {
                hasher.update(&buf[..n]);
                progress.done.fetch_add(n as u64, Relaxed);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scan::{Progress, scan};
    use std::fs::write;

    #[test]
    fn finds_only_real_copies() {
        let dir = tempfile::tempdir().unwrap();
        let r = dir.path();
        std::fs::create_dir(r.join("sub")).unwrap();
        let big: Vec<u8> = (0..400_000u32).map(|i| (i % 251) as u8).collect();
        write(r.join("a.bin"), &big).unwrap();
        write(r.join("sub/copy of a.bin"), &big).unwrap();
        // Same size and same ends, different middle.
        let mut middle = big.clone();
        middle[200_000] ^= 1;
        write(r.join("impostor.bin"), &middle).unwrap();
        // Same file under two names.
        write(r.join("linked"), vec![7; 300_000]).unwrap();
        std::fs::hard_link(r.join("linked"), r.join("linked too")).unwrap();
        // Small enough to be read whole in the quick pass.
        write(r.join("s1"), vec![3; 5_000]).unwrap();
        write(r.join("s2"), vec![3; 5_000]).unwrap();
        write(r.join("tiny1"), b"x").unwrap();
        write(r.join("tiny2"), b"x").unwrap();

        let tree = scan(r, &Progress::default()).unwrap();
        let progress = DupeProgress::default();
        let groups = find(candidates(&tree, 1000), &progress).unwrap();
        let names: Vec<Vec<&str>> = groups
            .iter()
            .map(|g| {
                let mut v: Vec<_> = g.files.iter().map(|&f| tree.name(f)).collect();
                v.sort();
                v
            })
            .collect();
        assert_eq!(names, [vec!["a.bin", "copy of a.bin"], vec!["s1", "s2"]]);
        assert_eq!(groups[0].size, 400_000);
        assert!(groups[0].wasted >= 400_000 && groups[0].wasted < 450_000);
        assert_eq!(progress.done.load(Relaxed), progress.todo.load(Relaxed));
    }

    #[test]
    fn cancelling() {
        let p = DupeProgress::default();
        p.cancel();
        assert!(find(Vec::new(), &p).is_none());
    }
}
