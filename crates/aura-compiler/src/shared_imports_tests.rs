//! The cost of loading a program follows its modules, not the import paths
//! between them.

use super::sema::{reachable_from, reachable_namespaces};
use super::{check_path, exported_namespace, run_path, ModuleNamespace, SharedNamespace};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

struct Workspace(PathBuf);

impl Workspace {
    fn new(name: &str) -> Self {
        let root = std::env::temp_dir().join(format!("{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        Self(root)
    }

    fn write(&self, name: &str, source: &str) -> PathBuf {
        let path = self.0.join(name);
        std::fs::create_dir_all(path.parent().expect("a file has a folder")).expect("folder");
        std::fs::write(&path, source).expect("source");
        path
    }
}

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Writes `count` modules that each import the three before them. The number
/// of import paths from the last to the first grows as 1.8 to the power of
/// `count`.
fn write_diamonds(workspace: &Workspace, folder: &str, count: usize) -> PathBuf {
    let mut last = PathBuf::new();
    for index in 0..count {
        let earlier = (index.saturating_sub(3)..index).collect::<Vec<_>>();
        let imports = earlier
            .iter()
            .map(|other| format!("import m{other}\n"))
            .collect::<String>();
        // Each function calls the one before it once, so the program runs in
        // one step for each module.
        let call = earlier
            .last()
            .map_or(String::new(), |other| format!(" + m{other}.step{other}(0)"));
        let main = if index + 1 == count {
            format!("\n\ndef main():\n    print(step{index}(1) % 1000)\n")
        } else {
            String::new()
        };
        last = workspace.write(
            &format!("{folder}/m{index}.au"),
            &format!(
                "{imports}\n\npublic class Part{index}:\n    public size: int64\n\n\npublic def step{index}(x: int64) -> int64:\n    return x + 1{call}\n{main}"
            ),
        );
    }
    last
}

fn distinct(roots: &BTreeMap<String, SharedNamespace>) -> Vec<&ModuleNamespace> {
    reachable_namespaces(roots.values()).collect()
}

#[test]
fn a_module_imported_along_many_paths_has_one_namespace() {
    let workspace = Workspace::new("aura-shared-imports");
    // About 10 to the power of 15 import paths lead to `m0`.
    let entry = write_diamonds(&workspace, "src", 60);
    let program = check_path(&entry).expect("the diamonds check");

    let namespaces = distinct(&program.imported_modules);
    let paths = namespaces
        .iter()
        .map(|namespace| namespace.path.as_str())
        .collect::<BTreeSet<_>>();
    assert_eq!(namespaces.len(), 59);
    assert_eq!(paths.len(), 59);

    let direct = &program.imported_modules["m57"];
    let through = &program.imported_modules["m58"].imported_modules["m57"];
    assert!(direct.shares_with(through));
    assert!(direct.shares_with(&program.module_registry["m57"]));
}

#[test]
fn a_program_with_many_import_paths_runs() {
    let workspace = Workspace::new("aura-shared-imports-run");
    let entry = write_diamonds(&workspace, "src", 40);
    let output = run_path(&entry).expect("the diamonds run");
    assert_eq!(output.stdout, "41\n");
}

#[test]
fn a_dependency_package_shares_its_modules() {
    let workspace = Workspace::new("aura-shared-imports-package");
    write_diamonds(&workspace, "parts/src", 40);
    workspace.write(
        "parts/Aura.toml",
        "[package]\nname = \"parts\"\nversion = \"0.1.0\"\nedition = \"2026\"\n",
    );
    workspace.write(
        "app/Aura.toml",
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2026\"\n\n[dependencies]\nparts = { path = \"../parts\" }\n",
    );
    let entry = workspace.write(
        "app/src/main.au",
        "import parts.m38\n\n\ndef main():\n    print(parts.m38.step38(1))\n",
    );
    let program = check_path(&entry).expect("the dependency checks");
    // A package adds its own prefix to what it imports, so each import
    // statement can have a namespace of its own.
    let count = distinct(&program.imported_modules).len();
    assert!(count <= 3 * 40, "{count} namespaces for 39 modules");
    let output = run_path(&entry).expect("the dependency runs");
    assert_eq!(output.stdout, "40\n");
}

fn empty(path: &str) -> ModuleNamespace {
    let program = super::check_source("def main():\n    pass\n").expect("checks");
    exported_namespace(&[path.to_string()], &program)
}

#[test]
fn changing_a_shared_namespace_leaves_other_importers_alone() {
    let original = SharedNamespace::from(empty("part"));
    let mut changed = original.clone();
    assert!(changed.shares_with(&original));
    changed.path = "other.part".to_string();
    assert!(!changed.shares_with(&original));
    assert_eq!(original.path, "part");
    assert_eq!(changed.into_inner().path, "other.part");
}

#[test]
fn a_walk_visits_each_namespace_once_in_first_visit_order() {
    let shared = SharedNamespace::from(empty("shared"));
    let mut left = empty("left");
    left.modules.insert("nested".into(), empty("nested").into());
    left.imported_modules
        .insert("shared".into(), shared.clone());
    let mut right = empty("right");
    right.imported_modules.insert("shared".into(), shared);
    let mut root = empty("root");
    root.imported_modules.insert("left".into(), left.into());
    root.imported_modules.insert("right".into(), right.into());
    let visited = reachable_from(&root)
        .map(|namespace| namespace.path.as_str())
        .collect::<Vec<_>>();
    assert_eq!(visited, ["root", "left", "nested", "shared", "right"]);
}

#[test]
fn an_import_keeps_its_alias_and_reexports_through_shared_modules() {
    let workspace = Workspace::new("aura-shared-imports-names");
    workspace.write(
        "base.au",
        "public enum Mode:\n    On\n    Off\n\n\npublic def flip(mode: Mode) -> Mode:\n    match mode:\n        case On:\n            return Mode.Off\n        case Off:\n            return Mode.On\n",
    );
    workspace.write(
        "middle.au",
        "import base as b\n\n\npublic def start() -> b.Mode:\n    return b.flip(b.Mode.Off)\n",
    );
    let entry = workspace.write(
        "main.au",
        "import base\nimport middle\n\n\ndef main():\n    match base.flip(middle.start()):\n        case base.Mode.On:\n            print(\"on\")\n        case base.Mode.Off:\n            print(\"off\")\n",
    );
    let output = run_path(Path::new(&entry)).expect("aliases resolve");
    assert_eq!(output.stdout, "off\n");
}
