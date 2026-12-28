use crate::tree::{NodeId, Tree};
use std::collections::BTreeSet;

/// Items the user has picked for deletion. No item is ever inside another
/// marked one, so sizes can be added up without counting anything twice.
#[derive(Default, Clone)]
pub struct Marks(BTreeSet<NodeId>);

impl Marks {
    /// Marks `id`, replacing any marks inside it. Does nothing if a folder
    /// around it is already marked.
    pub fn add(&mut self, tree: &Tree, id: NodeId) {
        if self.covers(tree, id) {
            return;
        }
        self.0.retain(|&m| !tree.is_inside(m, id));
        self.0.insert(id);
    }

    pub fn remove(&mut self, id: NodeId) {
        self.0.remove(&id);
    }

    pub fn clear(&mut self) {
        self.0.clear();
    }

    pub fn contains(&self, id: NodeId) -> bool {
        self.0.contains(&id)
    }

    /// Marked itself, or inside a marked folder.
    pub fn covers(&self, tree: &Tree, id: NodeId) -> bool {
        !self.0.is_empty() && (self.contains(id) || tree.ancestors(id).any(|a| self.contains(a)))
    }

    /// Forgets marks on things that no longer exist.
    pub fn prune(&mut self, tree: &Tree) {
        self.0.retain(|&m| !tree.node(m).is_removed());
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = NodeId> + '_ {
        self.0.iter().copied()
    }

    pub fn total(&self, tree: &Tree) -> u64 {
        self.iter().map(|m| tree.node(m).alloc).sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tree::tests::{root, sample};

    #[test]
    fn folder_absorbs_marks_inside_it() {
        let mut t = sample();
        let find = |t: &Tree, p: &str| t.find(&root().join(p)).unwrap();
        let (a, y, z) = (find(&t, "a"), find(&t, "a/deep/y.bin"), find(&t, "b/z.iso"));
        let mut m = Marks::default();
        m.add(&t, y);
        m.add(&t, z);
        assert_eq!(m.total(&t), 80);
        m.add(&t, a);
        assert_eq!(m.len(), 2);
        assert_eq!(m.total(&t), 180);
        m.add(&t, y);
        assert_eq!(m.len(), 2);
        assert!(m.covers(&t, y) && !m.contains(y));
        t.remove(a);
        m.prune(&t);
        assert_eq!(m.iter().collect::<Vec<_>>(), [z]);
    }
}
