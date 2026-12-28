//! Saved scans, and what changed between one of them and now.

use crate::scan;
use crate::tree::{NodeId, Tree, same_name};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

/// Files at least this big are remembered individually.
pub const BIG_FILE: u64 = 50 << 20;
const KEEP: usize = 20;
const MAGIC: &[u8; 8] = b"RCSNAP01";
const EXT: &str = "rcsnap";

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Header {
    pub root: PathBuf,
    pub taken_at: u32,
    pub total: u64,
    /// Space used on the whole drive, if known.
    pub drive_used: Option<u64>,
    /// Scans with and without administrator rights see different folders.
    pub elevated: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
struct Item {
    name: String,
    size: u64,
    children: u32,
    is_dir: bool,
}

/// All folders plus the big files, each folder followed by its contents.
#[derive(Clone, Debug, PartialEq)]
pub struct Snapshot {
    pub header: Header,
    items: Vec<Item>,
}

impl Snapshot {
    pub fn take(tree: &Tree, drive_used: Option<u64>, elevated: bool) -> Self {
        let mut items = Vec::new();
        let kept = |id: &NodeId| {
            let n = tree.node(*id);
            n.is_dir() || n.alloc >= BIG_FILE
        };
        let mut stack = vec![Tree::ROOT];
        while let Some(id) = stack.pop() {
            let first = stack.len();
            stack.extend(tree.children(id).filter(kept));
            let n = tree.node(id);
            items.push(Item {
                name: tree.name(id).to_string(),
                size: n.alloc,
                children: (stack.len() - first) as u32,
                is_dir: n.is_dir(),
            });
        }
        let header = Header {
            root: tree.root_path().to_path_buf(),
            taken_at: scan::now(),
            total: tree.node(Tree::ROOT).alloc,
            drive_used,
            elevated,
        };
        Snapshot { header, items }
    }

    /// Writes to `dir` and drops the oldest snapshots of the same root.
    pub fn save(&self, dir: &Path) -> io::Result<PathBuf> {
        std::fs::create_dir_all(dir)?;
        let root_id = &blake3::hash(self.header.root.to_string_lossy().to_lowercase().as_bytes()).to_hex()[..12];
        let path = dir.join(format!("{root_id}-{}.{EXT}", self.header.taken_at));
        let header = postcard::to_stdvec(&self.header).map_err(io::Error::other)?;
        let body = postcard::to_stdvec(&self.items).map_err(io::Error::other)?;
        // Write aside and rename, so a crash can't leave half a snapshot.
        let partial = path.with_extension("partial");
        let mut f = std::fs::File::create(&partial)?;
        f.write_all(MAGIC)?;
        f.write_all(&(header.len() as u32).to_le_bytes())?;
        f.write_all(&header)?;
        f.write_all(&lz4_flex::block::compress_prepend_size(&body))?;
        f.sync_all()?;
        drop(f);
        std::fs::rename(&partial, &path)?;
        for old in list(dir, &self.header.root).into_iter().skip(KEEP) {
            let _ = std::fs::remove_file(old.path);
        }
        Ok(path)
    }

    pub fn load(path: &Path) -> io::Result<Self> {
        let mut f = std::fs::File::open(path)?;
        let header = read_header(&mut f)?;
        let mut packed = Vec::new();
        f.read_to_end(&mut packed)?;
        let body = lz4_flex::block::decompress_size_prepended(&packed).map_err(damaged)?;
        let items: Vec<Item> = postcard::from_bytes(&body).map_err(damaged)?;
        // Every item but the root is someone's child; anything else would
        // send the readers below out of bounds.
        let children: u64 = items.iter().map(|i| u64::from(i.children)).sum();
        if items.len() as u64 != children + 1 {
            return Err(damaged("wrong item count"));
        }
        Ok(Snapshot { header, items })
    }

    /// For each item, the positions of its children.
    fn child_lists(&self) -> Vec<Vec<u32>> {
        let mut lists = vec![Vec::new(); self.items.len()];
        // Items are in the order a stack hands them out: a folder, then its
        // last child with everything inside, then the one before, and so on.
        let mut waiting: Vec<u32> = Vec::new();
        for (i, item) in self.items.iter().enumerate() {
            if let Some(parent) = waiting.pop() {
                lists[parent as usize].push(i as u32);
            }
            waiting.extend(std::iter::repeat_n(i as u32, item.children as usize));
        }
        lists
    }
}

fn damaged(e: impl ToString) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, format!("This saved scan is damaged ({}).", e.to_string()))
}

fn read_header(f: &mut impl Read) -> io::Result<Header> {
    let mut start = [0u8; 12];
    f.read_exact(&mut start)?;
    let len = u32::from_le_bytes([start[8], start[9], start[10], start[11]]) as usize;
    if &start[..8] != MAGIC || len > 1 << 20 {
        return Err(damaged("not a saved scan"));
    }
    let mut buf = vec![0; len];
    f.read_exact(&mut buf)?;
    postcard::from_bytes(&buf).map_err(damaged)
}

#[derive(Clone, Debug)]
pub struct Saved {
    pub path: PathBuf,
    pub header: Header,
}

/// Saved scans of `root`, newest first. Unreadable files are ignored.
pub fn list(dir: &Path, root: &Path) -> Vec<Saved> {
    let Ok(files) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut found: Vec<Saved> = files
        .flatten()
        .map(|f| f.path())
        .filter(|p| p.extension().is_some_and(|e| e == EXT))
        .filter_map(|path| {
            let header = read_header(&mut std::fs::File::open(&path).ok()?).ok()?;
            let same = same_name(&header.root.to_string_lossy(), &root.to_string_lossy());
            same.then_some(Saved { path, header })
        })
        .collect();
    found.sort_by_key(|s| std::cmp::Reverse(s.header.taken_at));
    found
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    New,
    Gone,
    Resized,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Growth {
    pub path: PathBuf,
    /// `None` once it's gone.
    pub node: Option<NodeId>,
    pub change: Change,
    /// How much this row accounts for. Changes with a row of their own
    /// further down are not included, so all rows add up to the total.
    pub delta: i64,
    /// Some of the folder's change is listed in other rows.
    pub partial: bool,
}

/// Explains the difference between `old` and `tree` as a short list of
/// places, each as deep as the change can be pinned down. Changes under
/// `min` bytes are reported together at the folder they share.
pub fn growth(old: &Snapshot, tree: &Tree, min: u64) -> Vec<Growth> {
    let diff = Diff { old, lists: old.child_lists(), tree, min };
    let mut rows = Vec::new();
    diff.explain(0, Tree::ROOT, tree.root_path(), &mut rows);
    rows.sort_by_key(|r| std::cmp::Reverse(r.delta));
    rows
}

struct Diff<'a> {
    old: &'a Snapshot,
    lists: Vec<Vec<u32>>,
    tree: &'a Tree,
    min: u64,
}

impl Diff<'_> {
    fn explain(&self, old: u32, new: NodeId, path: &Path, rows: &mut Vec<Growth>) {
        let mut before: HashMap<String, u32> = self.lists[old as usize]
            .iter()
            .map(|&i| (key(&self.old.items[i as usize].name), i))
            .collect();
        let mut left = self.tree.node(new).alloc as i64 - self.old.items[old as usize].size as i64;
        let mut partial = false;
        let big = |d: i64| d.unsigned_abs() >= self.min;

        for child in self.tree.children(new) {
            let node = self.tree.node(child);
            let was = before.remove(&key(self.tree.name(child)));
            // A file that merely wasn't big enough to be remembered is not new.
            if was.is_none() && !node.is_dir() && node.alloc < BIG_FILE {
                continue;
            }
            let was_size = was.map_or(0, |i| self.old.items[i as usize].size);
            let delta = node.alloc as i64 - was_size as i64;
            if !big(delta) {
                continue;
            }
            left -= delta;
            partial = true;
            let child_path = path.join(self.tree.name(child));
            match was {
                Some(i) if node.is_dir() && self.old.items[i as usize].is_dir => self.explain(i, child, &child_path, rows),
                _ => {
                    let change = if was.is_some() { Change::Resized } else { Change::New };
                    rows.push(Growth { path: child_path, node: Some(child), change, delta, partial: false });
                }
            }
        }
        for i in before.into_values() {
            let item = &self.old.items[i as usize];
            let delta = -(item.size as i64);
            if big(delta) {
                left -= delta;
                partial = true;
                rows.push(Growth { path: path.join(&item.name), node: None, change: Change::Gone, delta, partial: false });
            }
        }
        if left != 0 && (big(left) || !partial) {
            rows.push(Growth { path: path.to_path_buf(), node: Some(new), change: Change::Resized, delta: left, partial });
        }
    }
}

fn key(name: &str) -> String {
    if cfg!(windows) { name.to_lowercase() } else { name.to_string() }
}

/// Big files created after `since`, largest first.
pub fn created_since(tree: &Tree, since: u32) -> Vec<NodeId> {
    tree.largest_files(500, |_, n| n.alloc >= BIG_FILE && n.created >= since)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tree::{Entry, tests::root};

    const MB: u64 = 1 << 20;

    fn tree(top: Vec<Entry>) -> Tree {
        Tree::new(root(), Entry::dir("", top))
    }

    fn before() -> Tree {
        tree(vec![
            Entry::dir("docs", vec![Entry::file("big.iso", 100 * MB), Entry::file("note", MB)]),
            Entry::dir("cache", vec![Entry::dir("deep", vec![Entry::file("many", 10 * MB)])]),
            Entry::dir("old", vec![Entry::file("x", 70 * MB)]),
            Entry::dir("same", vec![Entry::dir("s1", vec![Entry::file("x", 5 * MB)]), Entry::dir("s2", vec![])]),
        ])
    }

    #[test]
    fn save_load_and_list() {
        let dir = tempfile::tempdir().unwrap();
        let mut snap = Snapshot::take(&before(), Some(9), true);
        for t in 0..25 {
            snap.header.taken_at = 1000 + t;
            snap.save(dir.path()).unwrap();
        }
        std::fs::write(dir.path().join(format!("junk.{EXT}")), b"not a snapshot").unwrap();
        let saved = list(dir.path(), &root());
        assert_eq!(saved.len(), KEEP);
        assert_eq!(saved[0].header, snap.header);
        assert_eq!(Snapshot::load(&saved[0].path).unwrap(), snap);
        assert!(list(dir.path(), &root().join("elsewhere")).is_empty());
    }

    #[test]
    fn damaged_files_are_errors_not_crashes() {
        let dir = tempfile::tempdir().unwrap();
        let path = Snapshot::take(&before(), None, false).save(dir.path()).unwrap();
        let good = std::fs::read(&path).unwrap();
        for cut in [0, 5, 12, 30, good.len() - 3] {
            std::fs::write(&path, &good[..cut]).unwrap();
            assert!(Snapshot::load(&path).is_err(), "cut at {cut}");
        }
    }

    #[test]
    fn nothing_changed() {
        let snap = Snapshot::take(&before(), None, false);
        assert_eq!(growth(&snap, &before(), MB), []);
    }

    #[test]
    fn growth_is_pinned_down_and_adds_up() {
        let snap = Snapshot::take(&before(), None, false);
        let now = tree(vec![
            Entry::dir("docs", vec![Entry::file("big.iso", 160 * MB), Entry::file("note", MB)]),
            Entry::dir("cache", vec![Entry::dir("deep", vec![Entry::file("many", 40 * MB)])]),
            Entry::dir("new", vec![Entry::file("movie", 80 * MB)]),
            Entry::dir("same", vec![Entry::dir("s1", vec![Entry::file("x", 6 * MB)]), Entry::dir("s2", vec![Entry::file("y", MB)])]),
        ]);
        let rows = growth(&snap, &now, 2 * MB);
        let got: Vec<_> = rows
            .iter()
            .map(|r| {
                let rel = r.path.strip_prefix(root()).unwrap().to_string_lossy().replace('\\', "/");
                (rel, r.change, r.delta / MB as i64, r.partial)
            })
            .collect();
        let row = |p: &str, c, d| (p.to_string(), c, d, false);
        assert_eq!(
            got,
            [
                row("new", Change::New, 80),
                row("docs/big.iso", Change::Resized, 60),
                row("cache/deep", Change::Resized, 30),
                // Two 1 MB changes, too small on their own.
                row("same", Change::Resized, 2),
                row("old", Change::Gone, -70),
            ]
        );
        let total: i64 = rows.iter().map(|r| r.delta).sum();
        assert_eq!(total, now.node(Tree::ROOT).alloc as i64 - snap.header.total as i64);
    }

    #[test]
    fn a_file_crossing_the_threshold_is_not_called_new() {
        let snap = Snapshot::take(&tree(vec![Entry::dir("d", vec![Entry::file("log", 45 * MB)])]), None, false);
        let now = tree(vec![Entry::dir("d", vec![Entry::file("log", 49 * MB)])]);
        let rows = growth(&snap, &now, MB);
        assert_eq!(rows.len(), 1);
        assert_eq!((rows[0].change, rows[0].delta), (Change::Resized, 4 * MB as i64));
        assert!(rows[0].path.ends_with("d"));
    }

    #[test]
    fn newly_created() {
        let mut fresh = Entry::file("fresh", 60 * MB);
        fresh.created = 500;
        let mut old = Entry::file("old", 60 * MB);
        old.created = 100;
        let t = tree(vec![fresh, old]);
        let names: Vec<_> = created_since(&t, 200).into_iter().map(|n| t.name(n).to_string()).collect();
        assert_eq!(names, ["fresh"]);
    }
}
