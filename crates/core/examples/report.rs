//! Read-only: scans a folder or drive and prints what the app would show.
//! `cargo run --release -p rusty-cleanup-core --example report -- C:\ [growth|dupes]`

use rusty_cleanup_core::{Tree, drives, dupes, format, rules, scan, snapshot::{self, Snapshot}, treemap};
use std::path::PathBuf;
use std::time::Instant;

fn main() {
    let root = PathBuf::from(std::env::args().nth(1).expect("which folder?"));
    let extra = std::env::args().nth(2).unwrap_or_default();
    let find_dupes = extra == "dupes";
    let t = Instant::now();
    let tree = scan::scan(&root, &Default::default()).unwrap();
    println!("scan        {:?}, {} entries", t.elapsed(), tree.len());
    let top = tree.node(Tree::ROOT);
    println!("total       {} on disk, {} apparent, {} files", format::size(top.alloc), format::size(top.logical), top.files);
    println!("bytes       {} apparent", top.logical);
    println!("unreadable  {}", tree.ids().filter(|&i| tree.node(i).is_unreadable()).count());
    if let Some(d) = drives::list().iter().find(|d| d.mount == root) {
        println!("drive used  {}", format::size(d.used()));
    }

    let timed = |what: &str, f: &mut dyn FnMut()| {
        let t = Instant::now();
        f();
        println!("{what:<11} {:?}", t.elapsed());
    };
    let mut findings = Vec::new();
    timed("rules", &mut || findings = rules::evaluate(&tree, &rules::built_in(), scan::now()));
    timed("largest", &mut || drop(tree.largest_files(2000, |_, _| true)));
    timed("treemap", &mut || drop(treemap::layout(&tree, Tree::ROOT, treemap::Rect::new(0.0, 0.0, 1200.0, 900.0))));
    timed("snapshot", &mut || drop(Snapshot::take(&tree, None, false)));

    println!("\nLargest folders two levels down");
    let mut two: Vec<_> = tree.children(Tree::ROOT).flat_map(|c| tree.children(c)).collect();
    two.extend(tree.children(Tree::ROOT));
    two.sort_by_key(|&n| std::cmp::Reverse(tree.node(n).alloc));
    for n in two.iter().take(14) {
        println!("{:>10}  {}", format::size(tree.node(*n).alloc), tree.path(*n).display());
    }
    println!("\nSuggestions");
    for f in &findings {
        println!("{:>10}  {:<6} {} ({})", format::size(f.total), format!("{:?}", f.rule.verdict), f.rule.title, f.nodes.len());
    }
    if extra == "growth" {
        let dir = rusty_cleanup_core::platform::app_data_dir().unwrap().join("snapshots");
        for saved in snapshot::list(&dir, &root) {
            println!("\nSince {}", format::date_time(saved.header.taken_at, 0));
            let old = Snapshot::load(&saved.path).unwrap();
            for g in snapshot::growth(&old, &tree, 50 << 20).iter().take(40) {
                println!("{:>10}  {:?} {}", format::delta(g.delta), g.change, g.path.display());
            }
        }
    }
    if find_dupes {
        let t = Instant::now();
        let groups = dupes::find(dupes::candidates(&tree, 50 << 20), &Default::default()).unwrap();
        println!("\nDuplicates of 50 MB or more: {} sets in {:?}", groups.len(), t.elapsed());
        for g in groups.iter().take(8) {
            println!("{:>10}  {} x {}", format::size(g.wasted), g.files.len(), tree.path(g.files[0]).display());
        }
    }
}
