use std::ffi::OsStr;
use std::path::{Component, Path, PathBuf};

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct NodeId(pub u32);

pub mod flags {
    pub const DIR: u16 = 1;
    /// Symlink or junction. Never followed, always zero-sized.
    pub const LINK: u16 = 2;
    /// A folder whose contents could not be listed.
    pub const UNREADABLE: u16 = 4;
    /// Content is only in the cloud; reading it would download it.
    pub const CLOUD: u16 = 8;
    /// Deleted since the scan.
    pub const REMOVED: u16 = 16;
    /// The real name is not valid Unicode, so the stored one can't be used
    /// to reach the file.
    pub const LOSSY: u16 = 32;
    /// Another drive or shared folder connected here. Never entered, always
    /// zero-sized.
    pub const MOUNT: u16 = 64;
}

#[derive(Clone, Debug)]
pub struct Node {
    name_off: u32,
    name_len: u16,
    flags: u16,
    parent: u32,
    first_child: u32,
    child_count: u32,
    /// Files in this subtree (1 for a file).
    pub files: u32,
    /// Unix seconds. For a folder, the latest change anywhere inside it.
    pub modified: u32,
    pub created: u32,
    /// Space used on disk.
    pub alloc: u64,
    /// Apparent size.
    pub logical: u64,
}

impl Node {
    fn has(&self, flag: u16) -> bool {
        self.flags & flag != 0
    }
    pub fn is_dir(&self) -> bool {
        self.has(flags::DIR)
    }
    pub fn is_link(&self) -> bool {
        self.has(flags::LINK)
    }
    pub fn is_file(&self) -> bool {
        !self.has(flags::DIR | flags::LINK | flags::MOUNT)
    }
    pub fn is_mount(&self) -> bool {
        self.has(flags::MOUNT)
    }
    pub fn is_unreadable(&self) -> bool {
        self.has(flags::UNREADABLE)
    }
    pub fn is_cloud(&self) -> bool {
        self.has(flags::CLOUD)
    }
    pub fn is_removed(&self) -> bool {
        self.has(flags::REMOVED)
    }
    pub fn is_lossy(&self) -> bool {
        self.has(flags::LOSSY)
    }
}

/// What the scanner produces for one entry, before it is packed into a [`Tree`].
#[derive(Clone, Debug, Default)]
pub struct Entry {
    pub name: Box<str>,
    pub flags: u16,
    pub files: u32,
    pub modified: u32,
    pub created: u32,
    pub alloc: u64,
    pub logical: u64,
    pub children: Vec<Entry>,
}

impl Entry {
    pub fn file(name: &str, size: u64) -> Self {
        Entry { name: name.into(), files: 1, alloc: size, logical: size, ..Default::default() }
    }

    /// A folder with its totals worked out from `children`, largest first.
    pub fn dir(name: &str, mut children: Vec<Entry>) -> Self {
        children.sort_by(|a, b| b.alloc.cmp(&a.alloc).then_with(|| a.name.cmp(&b.name)));
        children.shrink_to_fit();
        let mut e = Entry { name: name.into(), flags: flags::DIR, ..Default::default() };
        for c in &children {
            e.files += c.files;
            e.alloc += c.alloc;
            e.logical += c.logical;
            e.modified = e.modified.max(c.modified);
        }
        e.children = children;
        e
    }
}

/// A scanned folder tree. Nodes live in one array and the children of a
/// folder are contiguous, so millions of entries stay cheap.
pub struct Tree {
    nodes: Vec<Node>,
    names: String,
    root_path: PathBuf,
}

const NO_PARENT: u32 = u32::MAX;

impl Tree {
    pub const ROOT: NodeId = NodeId(0);

    pub fn new(root_path: PathBuf, root: Entry) -> Self {
        let mut tree = Tree { nodes: Vec::new(), names: String::new(), root_path };
        let node = tree.make_node(&root, NO_PARENT);
        tree.nodes.push(node);
        tree.append_children(0, root.children);
        tree.nodes.shrink_to_fit();
        tree.names.shrink_to_fit();
        tree
    }

    fn make_node(&mut self, e: &Entry, parent: u32) -> Node {
        let name_off = u32::try_from(self.names.len()).expect("over 4 GB of file names");
        self.names.push_str(&e.name);
        Node {
            name_off,
            name_len: e.name.len() as u16,
            flags: e.flags,
            parent,
            first_child: 0,
            child_count: 0,
            files: e.files,
            modified: e.modified,
            created: e.created,
            alloc: e.alloc,
            logical: e.logical,
        }
    }

    /// Breadth-first, so each folder's children end up side by side.
    fn append_children(&mut self, parent: u32, children: Vec<Entry>) {
        let mut queue = std::collections::VecDeque::from([(parent, children)]);
        while let Some((parent, children)) = queue.pop_front() {
            let first = self.nodes.len() as u32;
            let p = &mut self.nodes[parent as usize];
            p.first_child = first;
            p.child_count = children.len() as u32;
            for (i, mut child) in children.into_iter().enumerate() {
                let grandchildren = std::mem::take(&mut child.children);
                let node = self.make_node(&child, parent);
                self.nodes.push(node);
                if !grandchildren.is_empty() {
                    queue.push_back((first + i as u32, grandchildren));
                }
            }
        }
    }

    pub fn root_path(&self) -> &Path {
        &self.root_path
    }

    pub fn node(&self, id: NodeId) -> &Node {
        &self.nodes[id.0 as usize]
    }

    pub fn name(&self, id: NodeId) -> &str {
        let n = self.node(id);
        &self.names[n.name_off as usize..n.name_off as usize + n.name_len as usize]
    }

    pub fn parent(&self, id: NodeId) -> Option<NodeId> {
        let p = self.node(id).parent;
        (p != NO_PARENT).then_some(NodeId(p))
    }

    /// `id`'s parent, grandparent, and so on up to the root.
    pub fn ancestors(&self, id: NodeId) -> impl Iterator<Item = NodeId> + '_ {
        std::iter::successors(self.parent(id), |&p| self.parent(p))
    }

    pub fn is_inside(&self, id: NodeId, folder: NodeId) -> bool {
        self.ancestors(id).any(|a| a == folder)
    }

    pub fn path(&self, id: NodeId) -> PathBuf {
        let mut parts: Vec<&str> = Vec::new();
        let mut at = id;
        while let Some(p) = self.parent(at) {
            parts.push(self.name(at));
            at = p;
        }
        let mut path = self.root_path.clone();
        path.extend(parts.iter().rev());
        path
    }

    /// Children still present, in the order the scan found them (largest first).
    pub fn children(&self, id: NodeId) -> impl Iterator<Item = NodeId> + '_ {
        let n = self.node(id);
        (n.first_child..n.first_child + n.child_count)
            .map(NodeId)
            .filter(|&c| !self.node(c).is_removed())
    }

    /// Children largest first, correct even after deletions.
    pub fn children_by_size(&self, id: NodeId) -> Vec<NodeId> {
        let mut v: Vec<_> = self.children(id).collect();
        v.sort_by_key(|&c| std::cmp::Reverse(self.node(c).alloc));
        v
    }

    pub fn child_named(&self, id: NodeId, name: &str) -> Option<NodeId> {
        self.children(id).find(|&c| same_name(self.name(c), name))
    }

    /// Position among its siblings when scanned. Unlike the current order by
    /// size, this doesn't change when things are deleted.
    pub fn scan_index(&self, id: NodeId) -> u32 {
        self.parent(id).map_or(0, |p| id.0 - self.node(p).first_child)
    }

    pub fn has_children(&self, id: NodeId) -> bool {
        self.children(id).next().is_some()
    }

    /// Every node still present.
    pub fn ids(&self) -> impl Iterator<Item = NodeId> + '_ {
        (0..self.nodes.len() as u32).map(NodeId).filter(|&i| !self.node(i).is_removed())
    }

    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    /// The node at an absolute path, if it was scanned.
    pub fn find(&self, path: &Path) -> Option<NodeId> {
        let mut parts = path.components();
        for want in self.root_path.components() {
            if !same_component(want, parts.next()?) {
                return None;
            }
        }
        let mut at = Self::ROOT;
        for part in parts {
            at = self.child_named(at, part.as_os_str().to_str()?)?;
        }
        Some(at)
    }

    /// Largest files, biggest first.
    pub fn largest_files(&self, limit: usize, keep: impl Fn(NodeId, &Node) -> bool) -> Vec<NodeId> {
        let mut v: Vec<NodeId> = self
            .ids()
            .filter(|&id| {
                let n = self.node(id);
                n.is_file() && keep(id, n)
            })
            .collect();
        let by_size = |id: &NodeId| std::cmp::Reverse(self.node(*id).alloc);
        if v.len() > limit && limit > 0 {
            v.select_nth_unstable_by_key(limit - 1, by_size);
            v.truncate(limit);
        }
        v.sort_by_key(by_size);
        v
    }

    fn each_in_subtree(&self, id: NodeId, mut f: impl FnMut(NodeId)) {
        let mut stack = vec![id];
        while let Some(at) = stack.pop() {
            f(at);
            stack.extend(self.children(at));
        }
    }

    /// Records that `id` no longer exists and takes its size off every parent.
    pub fn remove(&mut self, id: NodeId) {
        if self.node(id).is_removed() {
            return;
        }
        let Node { files, alloc, logical, .. } = *self.node(id);
        let above: Vec<_> = self.ancestors(id).collect();
        for a in above {
            let n = &mut self.nodes[a.0 as usize];
            n.files -= files;
            n.alloc -= alloc;
            n.logical -= logical;
        }
        self.drop_subtree(id);
    }

    fn drop_subtree(&mut self, id: NodeId) {
        let mut all = Vec::new();
        self.each_in_subtree(id, |n| all.push(n));
        for n in all {
            self.nodes[n.0 as usize].flags |= flags::REMOVED;
        }
    }

    /// Swaps in a fresh scan of folder `id`, keeping the same id.
    pub fn replace(&mut self, id: NodeId, fresh: Entry) {
        let old = self.node(id).clone();
        let children: Vec<_> = self.children(id).collect();
        for c in children {
            self.drop_subtree(c);
        }
        let above: Vec<_> = self.ancestors(id).collect();
        for a in above {
            let n = &mut self.nodes[a.0 as usize];
            n.files = n.files - old.files + fresh.files;
            n.alloc = n.alloc - old.alloc + fresh.alloc;
            n.logical = n.logical - old.logical + fresh.logical;
        }
        let n = &mut self.nodes[id.0 as usize];
        n.flags = fresh.flags | (old.flags & flags::LOSSY);
        n.files = fresh.files;
        n.alloc = fresh.alloc;
        n.logical = fresh.logical;
        n.modified = fresh.modified;
        n.child_count = 0;
        self.append_children(id.0, fresh.children);
    }
}

/// Name comparison the way the platform's file system does it.
pub fn same_name(a: &str, b: &str) -> bool {
    if cfg!(windows) {
        a.eq_ignore_ascii_case(b)
            || (!(a.is_ascii() && b.is_ascii()) && a.to_lowercase() == b.to_lowercase())
    } else {
        a == b
    }
}

pub fn same_component(a: Component, b: Component) -> bool {
    let (a, b): (&OsStr, &OsStr) = (a.as_os_str(), b.as_os_str());
    a == b || matches!((a.to_str(), b.to_str()), (Some(a), Some(b)) if same_name(a, b))
}

/// Is `path` equal to `folder` or somewhere inside it?
pub fn path_within(path: &Path, folder: &Path) -> bool {
    let mut parts = path.components();
    folder.components().all(|f| parts.next().is_some_and(|p| same_component(p, f)))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub fn root() -> PathBuf {
        PathBuf::from(if cfg!(windows) { r"C:\" } else { "/" })
    }

    pub fn sample() -> Tree {
        Tree::new(
            root(),
            Entry::dir(
                "",
                vec![
                    Entry::file("small.txt", 5),
                    Entry::dir("a", vec![Entry::file("x.iso", 100), Entry::dir("deep", vec![Entry::file("y.bin", 30)])]),
                    Entry::dir("b", vec![Entry::file("z.iso", 50)]),
                ],
            ),
        )
    }

    fn at(t: &Tree, rel: &str) -> NodeId {
        t.find(&root().join(rel)).unwrap_or_else(|| panic!("{rel} not found"))
    }

    /// Every folder's totals equal the sum of its children.
    fn check_totals(t: &Tree) {
        for id in t.ids().filter(|&i| t.node(i).is_dir()) {
            let sum: u64 = t.children(id).map(|c| t.node(c).alloc).sum();
            let files: u32 = t.children(id).map(|c| t.node(c).files).sum();
            assert_eq!((t.node(id).alloc, t.node(id).files), (sum, files), "{}", t.path(id).display());
        }
    }

    #[test]
    fn totals_and_order() {
        let t = sample();
        assert_eq!(t.node(Tree::ROOT).alloc, 185);
        assert_eq!(t.node(Tree::ROOT).files, 4);
        let names: Vec<_> = t.children(Tree::ROOT).map(|c| t.name(c)).collect();
        assert_eq!(names, ["a", "b", "small.txt"]);
        check_totals(&t);
    }

    #[test]
    fn paths_round_trip() {
        let t = sample();
        for id in t.ids() {
            assert_eq!(t.find(&t.path(id)), Some(id));
        }
        assert_eq!(t.find(&root().join("nope")), None);
        assert_eq!(t.path(at(&t, "a/deep/y.bin")), root().join("a").join("deep").join("y.bin"));
    }

    #[test]
    #[cfg(windows)]
    fn find_ignores_case_like_windows() {
        let t = sample();
        assert_eq!(t.find(Path::new(r"c:\A\DEEP")), Some(at(&t, r"a\deep")));
    }

    #[test]
    fn removing_updates_parents() {
        let mut t = sample();
        let deep = at(&t, "a/deep");
        t.remove(deep);
        t.remove(deep);
        assert_eq!(t.node(at(&t, "a")).alloc, 100);
        assert_eq!(t.node(Tree::ROOT).alloc, 155);
        assert_eq!(t.find(&root().join("a/deep/y.bin")), None);
        assert_eq!(t.ids().count(), 6);
        check_totals(&t);
    }

    #[test]
    fn replacing_a_folder() {
        let mut t = sample();
        let a = at(&t, "a");
        t.replace(a, Entry::dir("a", vec![Entry::file("only", 7)]));
        assert_eq!(t.node(Tree::ROOT).alloc, 62);
        assert_eq!(t.name(a), "a");
        assert_eq!(t.find(&root().join("a/x.iso")), None);
        assert_eq!(t.path(at(&t, "a/only")), root().join("a").join("only"));
        let order: Vec<_> = t.children_by_size(Tree::ROOT).iter().map(|&c| t.name(c)).collect();
        assert_eq!(order, ["b", "a", "small.txt"]);
        check_totals(&t);
    }

    #[test]
    fn largest() {
        let t = sample();
        let names = |v: Vec<NodeId>| v.into_iter().map(|i| t.name(i).to_string()).collect::<Vec<_>>();
        assert_eq!(names(t.largest_files(2, |_, _| true)), ["x.iso", "z.iso"]);
        assert_eq!(names(t.largest_files(9, |id, _| t.name(id).ends_with(".bin"))), ["y.bin"]);
    }

    #[test]
    fn within() {
        let r = root();
        assert!(path_within(&r.join("a/b"), &r.join("a")));
        assert!(path_within(&r.join("a"), &r.join("a")));
        assert!(!path_within(&r.join("ab"), &r.join("a")));
        assert!(!path_within(&r, &r.join("a")));
    }
}
