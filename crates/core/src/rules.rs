//! Recognises well-known space users. The knowledge itself is in `rules.toml`.

use crate::platform::{self, Guard};
use crate::tree::{NodeId, Tree, same_name};
use serde::Deserialize;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

#[derive(Deserialize, Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[serde(rename_all = "lowercase")]
pub enum Verdict {
    Safe,
    Yours,
    Leave,
}

#[derive(Deserialize, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    pub title: String,
    pub verdict: Verdict,
    #[serde(default)]
    pub note: String,
    os: Option<String>,
    #[serde(default)]
    paths: Vec<String>,
    #[serde(default)]
    dir_names: Vec<String>,
    #[serde(default)]
    file_ext: Vec<String>,
    #[serde(default)]
    min_mb: u64,
    sibling: Option<String>,
    contains: Option<String>,
    #[serde(default)]
    project: bool,
    #[serde(default)]
    contents: bool,
    #[serde(default)]
    older_than_days: u32,
    #[serde(default)]
    one_by_one: bool,
}

impl Rule {
    /// Whether it makes sense to mark every hit at once. Things like virtual
    /// machines or films deserve a decision each.
    pub fn in_bulk(&self) -> bool {
        !self.one_by_one
            && (self.verdict == Verdict::Safe || (self.verdict == Verdict::Yours && (self.project || self.contents)))
    }
}

#[derive(Deserialize)]
struct RuleFile {
    rule: Vec<Rule>,
}

#[derive(Clone, Debug)]
pub struct Finding {
    pub rule: Rule,
    /// Largest first. None is inside another, across all findings.
    pub nodes: Vec<NodeId>,
    pub total: u64,
}

/// The built-in rules for this operating system.
pub fn built_in() -> Vec<Rule> {
    parse(include_str!("rules.toml")).expect("rules.toml is checked by a test")
}

fn parse(text: &str) -> Result<Vec<Rule>, toml::de::Error> {
    let mut rules = toml::from_str::<RuleFile>(text)?.rule;
    rules.retain(|r| r.os.as_deref().is_none_or(|os| os == platform::OS));
    Ok(rules)
}

/// Everything in `tree` the rules recognise, biggest first.
pub fn evaluate(tree: &Tree, rules: &[Rule], now: u32) -> Vec<Finding> {
    evaluate_with(tree, rules, now, &platform::rule_vars())
}

fn evaluate_with(tree: &Tree, rules: &[Rule], now: u32, vars: &[(&str, PathBuf)]) -> Vec<Finding> {
    let mut by_path: HashMap<NodeId, usize> = HashMap::new();
    for (i, rule) in rules.iter().enumerate() {
        for pattern in &rule.paths {
            for node in resolve(tree, pattern, vars) {
                by_path.entry(node).or_insert(i);
            }
        }
    }
    let guarded: HashSet<NodeId> = platform::protected_paths(tree.root_path())
        .iter()
        .filter(|p| p.guard == Guard::Tree)
        .filter_map(|p| tree.find(&p.path))
        .collect();

    let mut hits: Vec<Vec<NodeId>> = vec![Vec::new(); rules.len()];
    let start = Place { node: Tree::ROOT, guarded: false, app_data: false };
    let mut stack = vec![start];
    while let Some(at) = stack.pop() {
        let guarded = at.guarded || guarded.contains(&at.node);
        let mut skip: HashSet<NodeId> = HashSet::new();
        if let Some(&i) = by_path.get(&at.node) {
            let rule = &rules[i];
            if !rule.contents {
                hits[i].push(at.node);
                continue;
            }
            let cutoff = now.saturating_sub(rule.older_than_days * 86_400);
            let old = |n: &NodeId| rule.older_than_days == 0 || tree.node(*n).modified < cutoff;
            skip.extend(tree.children(at.node).filter(old));
            hits[i].extend(&skip);
        } else if !guarded && let Some(i) = rules.iter().position(|r| by_name(tree, r, &at)) {
            hits[i].push(at.node);
            continue;
        }
        let app_data = at.app_data || is_app_area(tree.name(at.node));
        stack.extend(
            tree.children(at.node)
                .filter(|c| !skip.contains(c))
                .map(|node| Place { node, guarded, app_data }),
        );
    }

    let mut findings: Vec<Finding> = rules
        .iter()
        .zip(hits)
        .map(|(rule, mut nodes)| {
            nodes.retain(|&n| tree.node(n).alloc > 0);
            nodes.sort_by_key(|&n| (std::cmp::Reverse(tree.node(n).alloc), n));
            let total = nodes.iter().map(|&n| tree.node(n).alloc).sum();
            Finding { rule: rule.clone(), nodes, total }
        })
        .filter(|f| !f.nodes.is_empty())
        .collect();
    findings.sort_by_key(|f| std::cmp::Reverse(f.total));
    findings
}

struct Place {
    node: NodeId,
    guarded: bool,
    app_data: bool,
}

fn is_app_area(name: &str) -> bool {
    name.starts_with('.') || ["AppData", "ProgramData"].iter().any(|n| same_name(n, name))
}

fn by_name(tree: &Tree, rule: &Rule, at: &Place) -> bool {
    let node = tree.node(at.node);
    if node.alloc < rule.min_mb << 20 || (rule.project && at.app_data) {
        return false;
    }
    let name = tree.name(at.node);
    let named = if node.is_dir() {
        rule.dir_names.iter().any(|d| same_name(d, name))
    } else {
        node.is_file()
            && !rule.file_ext.is_empty()
            && name.rsplit_once('.').is_some_and(|(_, ext)| rule.file_ext.iter().any(|e| e.eq_ignore_ascii_case(ext)))
    };
    let next_to = |s: &String| tree.parent(at.node).is_some_and(|p| tree.child_named(p, s).is_some());
    named
        && rule.sibling.as_ref().is_none_or(next_to)
        && rule.contains.as_ref().is_none_or(|c| tree.child_named(at.node, c).is_some())
}

/// Nodes matching a pattern such as `{local}/Packages/*/LocalState`.
fn resolve(tree: &Tree, pattern: &str, vars: &[(&str, PathBuf)]) -> Vec<NodeId> {
    let mut parts = pattern.split('/').peekable();
    let base = parts.next().and_then(|v| v.strip_prefix('{')?.strip_suffix('}'));
    let Some((_, base)) = vars.iter().find(|(name, _)| Some(*name) == base) else { return Vec::new() };
    // The fixed part is looked up as one path, because the scan may have
    // started somewhere in the middle of it.
    let mut path = base.clone();
    while let Some(part) = parts.next_if(|p| !p.contains('*')) {
        path.push(part);
    }
    let mut found: Vec<NodeId> = tree.find(&path).into_iter().collect();
    for part in parts {
        found = found
            .into_iter()
            .flat_map(|n| tree.children(n))
            .filter(|&c| wildcard(part, tree.name(c)))
            .collect();
    }
    found
}

fn wildcard(pattern: &str, name: &str) -> bool {
    match pattern.split_once('*') {
        None => same_name(pattern, name),
        Some((start, end)) => {
            name.len() >= start.len() + end.len()
                && name.get(..start.len()).is_some_and(|s| same_name(s, start))
                && name.get(name.len() - end.len()..).is_some_and(|s| same_name(s, end))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tree::{Entry, tests::root};

    const MB: u64 = 1 << 20;
    const NOW: u32 = 1_800_000_000;

    fn aged(mut e: Entry, days: u32) -> Entry {
        e.modified = NOW - days * 86_400;
        e
    }

    fn run(rules: &str, top: Vec<Entry>) -> Vec<(String, Vec<String>)> {
        let tree = Tree::new(root(), Entry::dir("", top));
        let vars = [("home", root().join("me"))];
        evaluate_with(&tree, &parse(rules).unwrap(), NOW, &vars)
            .into_iter()
            .map(|f| {
                let rel = |n: &NodeId| {
                    let p = tree.path(*n);
                    p.strip_prefix(root()).unwrap().to_string_lossy().replace('\\', "/")
                };
                (f.rule.title, f.nodes.iter().map(rel).collect())
            })
            .collect()
    }

    fn found(title: &str, nodes: &[&str]) -> (String, Vec<String>) {
        (title.into(), nodes.iter().map(|s| s.to_string()).collect())
    }

    #[test]
    fn built_in_rules_are_valid() {
        let rules = built_in();
        assert!(!rules.is_empty());
        for r in &rules {
            let ways = [&r.paths, &r.dir_names, &r.file_ext].iter().filter(|v| !v.is_empty()).count();
            assert_eq!(ways, 1, "{} must match in exactly one way", r.title);
            assert!(r.older_than_days == 0 || r.contents, "{}", r.title);
        }
    }

    #[test]
    fn personal_files_are_not_marked_in_bulk() {
        let rules = built_in();
        let rule = |title: &str| rules.iter().find(|r| r.title == title).expect(title);
        assert!(!rule("Old downloads").in_bulk());
        assert!(rule("node_modules").in_bulk() && rule("Gradle caches").in_bulk());
    }

    /// Whatever is offered for deletion must get past the guard, and "leave
    /// alone" items must not.
    #[test]
    #[cfg(windows)]
    fn built_in_paths_agree_with_the_guard() {
        for r in built_in() {
            for pattern in &r.paths {
                let mut path = PathBuf::new();
                for part in pattern.split('/') {
                    match part.strip_prefix('{').and_then(|p| p.strip_suffix('}')) {
                        Some(v) => path = platform::rule_vars().into_iter().find(|(n, _)| *n == v).expect(v).1,
                        None => path.push(part.replace('*', "any")),
                    }
                }
                if r.contents {
                    path.push("something");
                }
                let allowed = crate::delete::allowed_by_rules(&path);
                assert_eq!(allowed, r.verdict != Verdict::Leave, "{}: {}", r.title, path.display());
            }
        }
    }

    #[test]
    fn fixed_paths_wildcards_and_first_match() {
        let rules = r#"
            [[rule]]
            title = "cache"
            verdict = "safe"
            paths = ["{home}/apps/*/cache"]
            [[rule]]
            title = "big"
            verdict = "yours"
            file_ext = ["iso"]
            min_mb = 10
        "#;
        let app = |n: &str| Entry::dir(n, vec![Entry::dir("cache", vec![Entry::file("in.iso", 50 * MB)])]);
        let top = vec![
            Entry::dir("me", vec![Entry::dir("apps", vec![app("one"), app("two")]), Entry::file("X.ISO", 20 * MB)]),
            Entry::file("small.iso", MB),
        ];
        assert_eq!(run(rules, top), [found("cache", &["me/apps/one/cache", "me/apps/two/cache"]), found("big", &["me/X.ISO"])]);
    }

    #[test]
    fn contents_older_than() {
        let rules = r#"
            [[rule]]
            title = "old"
            verdict = "safe"
            contents = true
            older_than_days = 2
            paths = ["{home}/temp"]
            [[rule]]
            title = "iso"
            verdict = "yours"
            file_ext = ["iso"]
        "#;
        let temp = vec![
            aged(Entry::file("stale", 5), 3),
            aged(Entry::file("fresh", 6), 1),
            aged(Entry::file("fresh.iso", 7), 0),
            Entry::dir("mixed", vec![aged(Entry::file("a", 1), 9), aged(Entry::file("b", 1), 0)]),
        ];
        let got = run(rules, vec![Entry::dir("me", vec![Entry::dir("temp", temp)])]);
        assert_eq!(got, [found("iso", &["me/temp/fresh.iso"]), found("old", &["me/temp/stale"])]);
    }

    #[test]
    fn project_folders_need_their_marker_and_skip_app_data() {
        let rules = r#"
            [[rule]]
            title = "node"
            verdict = "yours"
            project = true
            dir_names = ["node_modules"]
            sibling = "package.json"
        "#;
        let project = |n: &str| {
            let nested = Entry::dir("node_modules", vec![Entry::file("x", 10)]);
            Entry::dir(n, vec![Entry::file("package.json", 1), nested])
        };
        let top = vec![
            project("site"),
            Entry::dir("orphan", vec![Entry::dir("node_modules", vec![Entry::file("x", 10)])]),
            Entry::dir("AppData", vec![project("editor")]),
            Entry::dir(".vscode", vec![project("extension")]),
        ];
        assert_eq!(run(rules, top), [found("node", &["site/node_modules"])]);
    }

    #[test]
    fn works_when_the_scan_starts_inside_a_known_folder() {
        let text = "[[rule]]\ntitle = \"c\"\nverdict = \"safe\"\npaths = [\"{home}/a/cache\"]";
        let tree = Tree::new(root().join("me").join("a"), Entry::dir("a", vec![Entry::dir("cache", vec![Entry::file("f", 1)])]));
        let hits = evaluate_with(&tree, &parse(text).unwrap(), NOW, &[("home", root().join("me"))]);
        assert_eq!(hits.len(), 1);
    }
}
