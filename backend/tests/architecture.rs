//! アーキテクチャテスト (Java 版 ArchitectureTest / ArchUnit の置き換え)。
//!
//! `src/` のソースを syn で解析し、`crate::<モジュール>` への参照から最上位モジュール間の依存グラフを作って、
//! Java 版のレイヤー規則と同じ内容を検査する。テストコード (`#[cfg(test)]` の要素と src/test_support/) は対象外。
//!
//! Rust のモジュールと Java 版のレイヤーの対応:
//! controller → Controller, service → Service, repository → Repository, model → Model,
//! security → Security, exception → Exception, util / web → Util, config / db / logging / state → Config

#![allow(clippy::unwrap_used, clippy::expect_used)] // テストコード

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use syn::visit::Visit;

type Graph = BTreeMap<String, BTreeSet<String>>;

/// モジュールごとの参照先 (最上位モジュール名、および model::entity のような 2 階層の名前)。
struct Dependencies {
    top_level: Graph,
    two_level: Graph,
}

struct Collector {
    paths: Vec<Vec<String>>,
}

fn is_cfg_test(attrs: &[syn::Attribute]) -> bool {
    attrs.iter().any(|attr| {
        attr.path().is_ident("cfg")
            && attr
                .parse_args::<syn::Meta>()
                .is_ok_and(|meta| meta.path().is_ident("test"))
    })
}

impl Collector {
    fn use_tree(&mut self, prefix: &mut Vec<String>, tree: &syn::UseTree) {
        match tree {
            syn::UseTree::Path(path) => {
                prefix.push(path.ident.to_string());
                self.use_tree(prefix, &path.tree);
                prefix.pop();
            }
            syn::UseTree::Name(name) => {
                let mut full = prefix.clone();
                full.push(name.ident.to_string());
                self.paths.push(full);
            }
            syn::UseTree::Rename(rename) => {
                let mut full = prefix.clone();
                full.push(rename.ident.to_string());
                self.paths.push(full);
            }
            syn::UseTree::Glob(_) => self.paths.push(prefix.clone()),
            syn::UseTree::Group(group) => {
                for item in &group.items {
                    self.use_tree(prefix, item);
                }
            }
        }
    }
}

impl<'ast> Visit<'ast> for Collector {
    fn visit_item(&mut self, item: &'ast syn::Item) {
        let attrs = match item {
            syn::Item::Mod(m) => &m.attrs,
            syn::Item::Fn(f) => &f.attrs,
            syn::Item::Impl(i) => &i.attrs,
            syn::Item::Use(u) => &u.attrs,
            _ => return syn::visit::visit_item(self, item),
        };
        if !is_cfg_test(attrs) {
            syn::visit::visit_item(self, item);
        }
    }

    fn visit_item_use(&mut self, item: &'ast syn::ItemUse) {
        self.use_tree(&mut Vec::new(), &item.tree);
    }

    fn visit_path(&mut self, path: &'ast syn::Path) {
        self.paths
            .push(path.segments.iter().map(|s| s.ident.to_string()).collect());
        syn::visit::visit_path(self, path);
    }
}

fn rust_files(dir: &Path, files: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            rust_files(&path, files);
        } else if path.extension().is_some_and(|e| e == "rs") {
            files.push(path);
        }
    }
}

fn dependencies() -> Dependencies {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    rust_files(&src, &mut files);
    let mut top_level = Graph::new();
    let mut two_level = Graph::new();
    for file in files {
        let relative = file.strip_prefix(&src).unwrap();
        let first = relative.components().next().unwrap().as_os_str().to_str().unwrap();
        let module = first.trim_end_matches(".rs").to_owned();
        // クレートのルート (組み立て役) と起動処理、テスト用の補助は対象外
        if ["lib", "main", "bin", "test_support"].contains(&module.as_str()) {
            continue;
        }
        let syntax = syn::parse_file(&std::fs::read_to_string(&file).unwrap()).unwrap();
        let mut collector = Collector { paths: Vec::new() };
        collector.visit_file(&syntax);
        for path in collector.paths {
            if path.first().map(String::as_str) != Some("crate") || path.len() < 2 || path[1] == module {
                continue;
            }
            top_level.entry(module.clone()).or_default().insert(path[1].clone());
            if let Some(second) = path.get(2) {
                two_level
                    .entry(module.clone())
                    .or_default()
                    .insert(format!("{}::{second}", path[1]));
            }
        }
    }
    Dependencies { top_level, two_level }
}

/// 依存元の一覧 (依存先 → 依存元)。
fn dependents(graph: &Graph, target: &str) -> BTreeSet<String> {
    graph
        .iter()
        .filter(|(_, deps)| deps.contains(target))
        .map(|(module, _)| module.clone())
        .collect()
}

fn set(names: &[&str]) -> BTreeSet<String> {
    names.iter().map(|n| (*n).to_owned()).collect()
}

/// Rule 1: レイヤーの依存方向
#[test]
fn layered_architecture() {
    let graph = dependencies().top_level;
    let config = ["config", "db", "logging", "state"];
    let rules: [(&str, Vec<&str>); 4] = [
        // Controller は Config (クレートのルート) からのみ
        ("controller", vec![]),
        ("service", [&["controller", "security"][..], &config].concat()),
        // Security は認証のためにユーザーを直接読む (Java 版と同じ設計上の例外)
        ("repository", [&["service", "security"][..], &config].concat()),
        (
            "model",
            [
                &[
                    "controller",
                    "service",
                    "repository",
                    "security",
                    "exception",
                    "util",
                    "web",
                ][..],
                &config,
            ]
            .concat(),
        ),
    ];
    for (layer, allowed) in rules {
        let violations: Vec<String> = dependents(&graph, layer).difference(&set(&allowed)).cloned().collect();
        assert!(
            violations.is_empty(),
            "{layer} に依存してはならないモジュール: {violations:?}"
        );
    }
}

/// Rule 2: Controller は Repository を直接呼んではならない
#[test]
fn controllers_must_not_access_repositories() {
    let graph = dependencies().top_level;
    assert!(!graph.get("controller").is_some_and(|deps| deps.contains("repository")));
}

/// Rule 3: Controller は Entity を直接参照してはならない (DTO を使う)
#[test]
fn entities_must_not_leak_into_controllers() {
    let graph = dependencies().two_level;
    assert!(
        !graph
            .get("controller")
            .is_some_and(|deps| deps.contains("model::entity"))
    );
}

/// Rule 7: 最上位モジュール間に循環依存があってはならない
#[test]
fn no_cyclic_dependencies() {
    let graph = dependencies().top_level;
    fn visit(graph: &Graph, node: &str, stack: &mut Vec<String>, done: &mut BTreeSet<String>) -> Option<Vec<String>> {
        if let Some(start) = stack.iter().position(|n| n == node) {
            let mut cycle = stack[start..].to_vec();
            cycle.push(node.to_owned());
            return Some(cycle);
        }
        if done.contains(node) {
            return None;
        }
        stack.push(node.to_owned());
        for next in graph.get(node).into_iter().flatten() {
            if let Some(cycle) = visit(graph, next, stack, done) {
                return Some(cycle);
            }
        }
        stack.pop();
        done.insert(node.to_owned());
        None
    }
    let mut done = BTreeSet::new();
    for node in graph.keys() {
        let cycle = visit(&graph, node, &mut Vec::new(), &mut done);
        assert!(cycle.is_none(), "循環依存: {}", cycle.unwrap_or_default().join(" -> "));
    }
}

/// 検査自体が機能していることの確認 (依存関係が取れていること)
#[test]
fn dependencies_are_collected() {
    let deps = dependencies();
    assert!(deps.top_level["controller"].contains("state"));
    assert!(deps.top_level["service"].contains("repository"));
    assert!(deps.two_level["repository"].contains("model::entity"));
    // テストコードの参照は含めない
    assert!(!deps.top_level.values().any(|d| d.contains("test_support")));
}
