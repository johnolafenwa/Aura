use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use aura_compiler::{analyze_path_source, check_path, run_path};

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(prefix: &str) -> Self {
        let unique = format!(
            "{}-{}-{}",
            prefix,
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .expect("system time should be after unix epoch")
                .as_nanos()
        );
        let path = std::env::temp_dir().join(unique);
        fs::create_dir_all(&path).expect("failed to create temp dir");
        Self { path }
    }

    fn write(&self, relative: &str, source: &str) -> PathBuf {
        let path = self.path.join(relative);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("failed to create parent dirs");
        }
        fs::write(&path, source).expect("failed to write module source");
        path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

#[test]
fn from_import_runs_public_function_across_modules() {
    let temp = TempDir::new("aura-modules-from-import");
    temp.write(
        "helpers/math.au",
        r#"public def add(left: int32, right: int32) -> int32:
    return left + right
"#,
    );
    let main_path = temp.write(
        "main.au",
        r#"from helpers.math import add

def main() -> int32:
    print(add(left=2, right=3))
    return 0
"#,
    );

    let output = run_path(&main_path).expect("module import should run");
    assert_eq!(output.stdout, "5\n");
}

#[test]
fn metrics_int64_overflow_fails_at_runtime_without_exposing_a_wider_value() {
    let temp = TempDir::new("aura-metrics-int64-overflow");
    let main_path = temp.write(
        "main.au",
        r#"import metrics

def main() -> int32:
    metrics.reset()
    metrics.increment("requests", 9223372036854775807)
    metrics.increment("requests", 1)
    print(metrics.get("requests"))
    return 0
"#,
    );

    let error = run_path(&main_path).expect_err("metrics overflow should fail at runtime");
    assert!(
        error.message.contains("metric value overflowed `int64`"),
        "unexpected metrics overflow diagnostic: {}",
        error.message
    );
}

#[test]
fn dotted_import_binds_module_namespace() {
    let temp = TempDir::new("aura-modules-dotted-import");
    temp.write(
        "helpers/math.au",
        r#"public def double(value: int32) -> int32:
    return value * 2
"#,
    );
    let main_path = temp.write(
        "main.au",
        r#"import helpers.math

def main() -> int32:
    print(helpers.math.double(value=4))
    return 0
"#,
    );

    let output = run_path(&main_path).expect("dotted module import should run");
    assert_eq!(output.stdout, "8\n");
}

#[test]
fn module_alias_binds_complete_namespace_without_path_root() {
    let temp = TempDir::new("aura-modules-module-alias");
    temp.write(
        "helpers/math.au",
        r#"public def double(value: int32) -> int32:
    return value * 2
"#,
    );
    let main_path = temp.write(
        "main.au",
        r#"import helpers.math as hm

def main() -> int32:
    print(hm.double(value=6))
    return 0
"#,
    );

    let output = run_path(&main_path).expect("module alias should run");
    assert_eq!(output.stdout, "12\n");

    let invalid_path = temp.write(
        "invalid.au",
        r#"import helpers.math as hm

def main() -> int32:
    print(helpers.math.double(value=6))
    return 0
"#,
    );
    let error = check_path(&invalid_path).expect_err("aliased import must not bind its path root");
    assert!(
        error.message.contains("unknown name `helpers`"),
        "unexpected diagnostic: {}",
        error.message
    );
}

#[test]
fn from_import_aliases_mix_with_direct_entries_and_preserve_nominal_identity() {
    let temp = TempDir::new("aura-modules-from-import-alias");
    temp.write(
        "pkg/types.au",
        r#"public class Counter:
    public value: int32

    public def read(self) -> int32:
        return self.value

public def twice(value: int32) -> int32:
    return value * 2

public def increment(value: int32) -> int32:
    return value + 1
"#,
    );
    let main_path = temp.write(
        "main.au",
        r#"from pkg.types import Counter as Meter, twice as double, increment

def read_meter(value: Meter) -> int32:
    return value.read()

def main() -> int32:
    meter = Meter(value=double(value=4))
    print(read_meter(meter))
    print(increment(value=8))
    return 0
"#,
    );

    let output = run_path(&main_path).expect("mixed from-import aliases should run");
    assert_eq!(output.stdout, "8\n9\n");

    let invalid_path = temp.write(
        "invalid.au",
        r#"from pkg.types import twice as double

def main() -> int32:
    return twice(value=4)
"#,
    );
    let error = check_path(&invalid_path)
        .expect_err("a from-import alias must not also bind the target name");
    assert!(
        error.message.contains("unknown function `twice`"),
        "unexpected diagnostic: {}",
        error.message
    );
}

#[test]
fn parenthesized_from_imports_span_lines_and_accept_a_trailing_comma() {
    let temp = TempDir::new("aura-modules-parenthesized-import");
    temp.write(
        "pkg/types.au",
        r#"public class Counter:
    public value: int32

public def twice(value: int32) -> int32:
    return value * 2
"#,
    );
    let main_path = temp.write(
        "main.au",
        r#"from pkg.types import (
    Counter as Meter,
    twice,
)

def main() -> int32:
    meter = Meter(value=twice(value=4,),)
    print(meter.value)
    return 0
"#,
    );

    let output = run_path(&main_path).expect("a parenthesized from-import should run");
    assert_eq!(output.stdout, "8\n");

    let invalid_path = temp.write(
        "invalid.au",
        r#"from pkg.types import (twice, missing)

def main() -> int32:
    return twice(value=4)
"#,
    );
    let error =
        check_path(&invalid_path).expect_err("a parenthesized import still resolves every name");
    assert!(
        error.message.contains("no export named `missing`"),
        "unexpected diagnostic: {}",
        error.message
    );
}

#[test]
fn import_aliases_preserve_visibility_and_reject_module_scope_collisions() {
    let temp = TempDir::new("aura-modules-alias-visibility");
    temp.write(
        "pkg/secrets.au",
        r#"def hidden() -> int32:
    return 7

public def visible() -> int32:
    return hidden()
"#,
    );
    let private_path = temp.write(
        "private.au",
        r#"from pkg.secrets import hidden as reveal

def main() -> int32:
    return reveal()
"#,
    );
    let private_error = check_path(&private_path).expect_err("alias must preserve visibility");
    assert!(
        private_error
            .message
            .contains("item `hidden` is private in module `pkg.secrets`"),
        "unexpected diagnostic: {}",
        private_error.message
    );

    let collision_path = temp.write(
        "collision.au",
        r#"from pkg.secrets import visible as execute

def execute() -> int32:
    return 0

def main() -> int32:
    return execute()
"#,
    );
    let collision_error =
        check_path(&collision_path).expect_err("alias must share the item namespace");
    assert_eq!(collision_error.code, "AU2999");
    assert!(
        collision_error.message.contains("duplicate item `execute`"),
        "unexpected diagnostic: {}",
        collision_error.message
    );

    let duplicate_import_path = temp.write(
        "duplicate_import.au",
        r#"from pkg.secrets import visible as execute
from pkg.secrets import visible as execute

def main() -> int32:
    return execute()
"#,
    );
    let duplicate_import_error = check_path(&duplicate_import_path)
        .expect_err("aliases from separate declarations must share one import namespace");
    assert_eq!(duplicate_import_error.code, "AU2999");
    assert!(
        duplicate_import_error
            .message
            .contains("duplicate import binding `execute`"),
        "unexpected diagnostic: {}",
        duplicate_import_error.message
    );
}

#[test]
fn builtin_module_and_member_aliases_resolve() {
    let temp = TempDir::new("aura-modules-builtin-aliases");
    let main_path = temp.write(
        "main.au",
        r#"import path as paths
from path import join as combine

def main() -> int32:
    print(paths.join("a", "b"))
    print(combine("c", "d"))
    return 0
"#,
    );

    let output = run_path(&main_path).expect("builtin aliases should run");
    // `path.join` uses the host's separator.
    let separator = std::path::MAIN_SEPARATOR;
    assert_eq!(output.stdout, format!("a{separator}b\nc{separator}d\n"));
}

#[test]
fn dotted_import_supports_public_classes_and_methods() {
    let temp = TempDir::new("aura-modules-dotted-import-classes");
    temp.write(
        "pkg/types.au",
        r#"public class Counter:
    public value: int32

    public def read(self) -> int32:
        return self.value
"#,
    );
    let main_path = temp.write(
        "main.au",
        r#"import pkg.types

def main() -> int32:
    counter = pkg.types.Counter(value=4)
    print(counter.read())
    return 0
"#,
    );

    let output = run_path(&main_path).expect("dotted class import should run");
    assert_eq!(output.stdout, "4\n");
}

#[test]
fn dotted_import_supports_namespace_qualified_type_annotations() {
    let temp = TempDir::new("aura-modules-qualified-annotations");
    temp.write(
        "pkg/types.au",
        r#"public class Counter:
    public value: int32

    public def read(self) -> int32:
        return self.value
"#,
    );
    let main_path = temp.write(
        "main.au",
        r#"import pkg.types

def main() -> int32:
    counter: pkg.types.Counter = pkg.types.Counter(value=9)
    print(counter.read())
    return 0
"#,
    );

    let output = run_path(&main_path).expect("qualified type annotations should run");
    assert_eq!(output.stdout, "9\n");
}

#[test]
fn nested_package_module_can_be_checked_and_analyzed_directly() {
    let temp = TempDir::new("aura-modules-nested-direct");
    temp.write(
        "pkg/named.au",
        r#"public trait Named:
    def name(self) -> str
"#,
    );
    let user_path = temp.write(
        "pkg/user.au",
        r#"from pkg.named import Named

public class User:
    public label: str

impl Named for User:
    def name(self) -> str:
        return self.label.clone()
"#,
    );

    let program = check_path(&user_path).expect("nested package module should type-check");
    assert_eq!(program.module_name, "pkg.user");

    let source = fs::read_to_string(&user_path).expect("user module source should be readable");
    let analysis = analyze_path_source(&user_path, &source);
    assert!(
        analysis.diagnostics.is_empty(),
        "analysis should not report false import errors: {:?}",
        analysis.diagnostics
    );
}

#[test]
fn dotted_import_supports_enum_variants_and_qualified_match_patterns() {
    let temp = TempDir::new("aura-modules-dotted-import-enums");
    temp.write(
        "pkg/types.au",
        r#"public enum Status:
    Ready
    Busy
"#,
    );
    let main_path = temp.write(
        "main.au",
        r#"import pkg.types

def main() -> int32:
    status = pkg.types.Status.Ready
    print(status == pkg.types.Status.Ready)
    match status:
        case pkg.types.Status.Ready:
            print(1)
        case pkg.types.Status.Busy:
            print(2)
    return 0
"#,
    );

    let output = run_path(&main_path).expect("dotted enum import should run");
    assert_eq!(output.stdout, "true\n1\n");
}

#[test]
fn imported_public_function_can_call_public_sibling_function() {
    let temp = TempDir::new("aura-modules-sibling-call");
    temp.write(
        "helpers/math.au",
        r#"public def leaf() -> int32:
    return 42

public def wrapper() -> int32:
    return leaf()
"#,
    );
    let main_path = temp.write(
        "main.au",
        r#"from helpers.math import wrapper

def main() -> int32:
    print(wrapper())
    return 0
"#,
    );

    let program = check_path(&main_path).expect("program should type-check");
    assert!(
        program
            .module_registry
            .get("helpers.math")
            .and_then(|namespace| namespace.all_functions.get("leaf"))
            .is_some(),
        "module registry should preserve helper function metadata"
    );

    let output = run_path(&main_path).expect("imported sibling function call should run");
    assert_eq!(output.stdout, "42\n");
}

#[test]
fn spawned_module_functions_and_associated_methods_run_across_modules() {
    let temp = TempDir::new("aura-modules-task-start-targets");
    temp.write(
        "helpers/work.au",
        r#"public def add_one(value: int32) -> int32:
    return value + 1

public class Worker:
    public def run(value: int32) -> int32:
        return value + 2
"#,
    );
    let main_path = temp.write(
        "main.au",
        r#"import helpers.work

def main() -> int32:
    with TaskGroup() as group:
        first = group.start(helpers.work.add_one, 4)
        second = group.start(helpers.work.Worker.run, 5)
        third = group.start(helpers.work.add_one, 6)
        fourth = group.start(helpers.work.Worker.run, 7)
        match first.result():
            case TaskResult.Ready(value):
                print(value)
            case _:
                print("unexpected")
        match second.result():
            case TaskResult.Ready(value):
                print(value)
            case _:
                print("unexpected")
        match third.result():
            case TaskResult.Ready(value):
                print(value)
            case _:
                print("unexpected")
        match fourth.result():
            case TaskResult.Ready(value):
                print(value)
            case _:
                print("unexpected")
    return 0
"#,
    );

    let output = run_path(&main_path).expect("spawned module call targets should run");
    assert_eq!(output.stdout, "5\n7\n7\n9\n");
}

#[test]
fn imported_public_function_can_construct_public_class_and_call_method() {
    let temp = TempDir::new("aura-modules-constructor-method");
    temp.write(
        "helpers/counter.au",
        r#"public class Counter:
    public value: int32

    public def read(self) -> int32:
        return self.value

public def make() -> Counter:
    return Counter(value=4)

public def read_created() -> int32:
    return make().read()
"#,
    );
    let main_path = temp.write(
        "main.au",
        r#"from helpers.counter import read_created

def main() -> int32:
    print(read_created())
    return 0
"#,
    );

    let output = run_path(&main_path).expect("imported constructor/method flow should run");
    assert_eq!(output.stdout, "4\n");
}

#[test]
fn imported_module_can_use_its_private_class_at_runtime() {
    let temp = TempDir::new("aura-modules-private-class");
    temp.write(
        "store/db.au",
        r#"class Collection:
    count: int32

    def insert(mut self) -> int32:
        self.count = self.count + 1
        return self.count

public class Database:
    collection: Collection

    public def insert(mut self) -> int32:
        return self.collection.insert()

public def open() -> Database:
    return Database(collection=Collection(count=0))
"#,
    );
    let main_path = temp.write(
        "main.au",
        r#"from store.db import open

def main() -> int32:
    mut db = open()
    db.insert()
    print(db.insert())
    return 0
"#,
    );

    let output =
        run_path(&main_path).expect("a module's private class should run behind its public API");
    assert_eq!(output.stdout, "2\n");
}

#[test]
fn transitively_imported_module_can_use_private_resource_and_generic_classes() {
    let temp = TempDir::new("aura-modules-private-class-transitive");
    temp.write(
        "lib/inner.au",
        r#"class Handle:
    name: str

    def close(mut self) -> None:
        print("closed " + self.name)

class Box[T]:
    item: T

    def get(own self) -> T:
        return self.item

public def use_handle() -> int32:
    with Handle(name="h") as h:
        print(h.name)
    b = Box[int32](item=7)
    return b.get()
"#,
    );
    temp.write(
        "lib/outer.au",
        r#"import lib.inner

public def go() -> int32:
    return lib.inner.use_handle()
"#,
    );
    let main_path = temp.write(
        "main.au",
        r#"from lib.outer import go

def main() -> int32:
    print(go())
    return 0
"#,
    );

    let output = run_path(&main_path).expect("private classes in a transitive import should run");
    assert_eq!(output.stdout, "h\nclosed h\n7\n");
}

#[test]
fn transitive_reexported_imports_run() {
    let temp = TempDir::new("aura-modules-transitive-reexport");
    temp.write(
        "pkg/base.au",
        r#"public def answer() -> int32:
    return 42
"#,
    );
    temp.write(
        "pkg/reexport.au",
        r#"from pkg.base import answer

public def wrapped() -> int32:
    return answer()
"#,
    );
    let main_path = temp.write(
        "main.au",
        r#"from pkg.reexport import wrapped

def main() -> int32:
    print(wrapped())
    return 0
"#,
    );

    let output = run_path(&main_path).expect("transitive re-export should run");
    assert_eq!(output.stdout, "42\n");
}

#[test]
fn namespace_imports_inside_imported_modules_resolve_in_their_own_scope() {
    let temp = TempDir::new("aura-modules-nested-namespace-scope");
    temp.write(
        "pkg/types.au",
        r#"public class Counter:
    public value: int32
"#,
    );
    temp.write(
        "pkg/helpers.au",
        r#"import pkg.types

public def make_counter() -> pkg.types.Counter:
    return pkg.types.Counter(value=7)
"#,
    );
    let main_path = temp.write(
        "main.au",
        r#"from pkg.helpers import make_counter

def main() -> int32:
    counter = make_counter()
    print(counter.value)
    return 0
"#,
    );

    let output = run_path(&main_path).expect("namespace imports in imported modules should run");
    assert_eq!(output.stdout, "7\n");
}

#[test]
fn namespace_imports_inside_imported_modules_resolve_in_function_bodies() {
    let temp = TempDir::new("aura-modules-nested-namespace-body");
    temp.write(
        "pkg/types.au",
        r#"public class Counter:
    public value: int32
"#,
    );
    temp.write(
        "pkg/helpers.au",
        r#"import pkg.types

public def read_value() -> int32:
    counter = pkg.types.Counter(value=7)
    return counter.value
"#,
    );
    let main_path = temp.write(
        "main.au",
        r#"from pkg.helpers import read_value

def main() -> int32:
    print(read_value())
    return 0
"#,
    );

    let output =
        run_path(&main_path).expect("namespace imports in imported module bodies should run");
    assert_eq!(output.stdout, "7\n");
}

#[test]
fn imported_trait_impls_apply_across_module_boundaries() {
    let temp = TempDir::new("aura-modules-imported-trait-impls");
    temp.write(
        "pkg/named.au",
        r#"public trait Named:
    def name(self) -> str
"#,
    );
    temp.write(
        "pkg/user.au",
        r#"from pkg.named import Named

public class User:
    public label: str

impl Named for User:
    def name(self) -> str:
        return self.label.clone()
"#,
    );
    let main_path = temp.write(
        "main.au",
        r#"from pkg.named import Named
from pkg.user import User

def show[T: Named](value: T) -> str:
    return value.name()

def main() -> int32:
    print(show(value=User(label="Ada")))
    print(User(label="Ada").name())
    return 0
"#,
    );

    let output = run_path(&main_path).expect("imported trait impls should run");
    assert_eq!(output.stdout, "Ada\nAda\n");
}

#[test]
fn importing_private_top_level_function_fails() {
    let temp = TempDir::new("aura-modules-private-import");
    temp.write(
        "helpers/secret.au",
        r#"def hidden() -> int32:
    return 7
"#,
    );
    let main_path = temp.write(
        "main.au",
        r#"from helpers.secret import hidden

def main() -> int32:
    print(hidden())
    return 0
"#,
    );

    let error = check_path(&main_path).expect_err("private import should fail");
    assert!(
        error
            .to_string()
            .contains("item `hidden` is private in module `helpers.secret`"),
        "unexpected diagnostic: {}",
        error
    );
}

#[test]
fn calling_private_method_from_another_module_fails() {
    let temp = TempDir::new("aura-modules-private-method");
    temp.write(
        "helpers/counter.au",
        r#"public class Counter:
    public value: int32

    public def read(self) -> int32:
        return self.value

    def hidden(self) -> int32:
        return self.value
"#,
    );
    let main_path = temp.write(
        "main.au",
        r#"from helpers.counter import Counter

def main() -> int32:
    counter = Counter(value=1)
    print(counter.hidden())
    return 0
"#,
    );

    let error = check_path(&main_path).expect_err("private method call should fail");
    assert!(
        error
            .to_string()
            .contains("method `hidden` is private on `Counter`"),
        "unexpected diagnostic: {}",
        error
    );
}

#[test]
fn imported_default_arguments_resolve_in_their_own_module() {
    let temp = TempDir::new("aura-modules-default-scope");
    temp.write(
        "lib/conf.au",
        r#"import math

STEP: int64 = 3

public def advance(n: int64, by: int64 = STEP) -> int64:
    return n + by

public def rounded(x: float64, floor: int64 = math.floor(2.7)) -> int64:
    return math.floor(x) + floor
"#,
    );
    let main_path = temp.write(
        "main.au",
        r#"import lib.conf

LIMIT: int64 = 7

def capped(n: int64 = LIMIT) -> int64:
    return n

def main():
    STEP = 100
    print(lib.conf.advance(1))
    print(lib.conf.rounded(4.5))
    print(capped())
    print(STEP)
"#,
    );

    // A default names its own module's constants and imports. A caller's
    // local with the same name must not replace them.
    let output = run_path(&main_path).expect("module defaults should run");
    assert_eq!(output.stdout, "4\n6\n7\n100\n");
}

#[test]
fn from_imported_class_in_a_method_signature_matches_across_three_modules() {
    let temp = TempDir::new("aura-modules-reexported-signature-type");
    temp.write("a.au", "public class Record:\n    public level: str\n");
    temp.write(
        "b.au",
        r#"from a import Record

public class Stats:
    public count: int64

    public def add(mut self, record: Record):
        self.count += 1
"#,
    );
    for (name, source) in [
        (
            "from_both.au",
            "from a import Record\nfrom b import Stats\n\ndef main():\n    mut stats = Stats(count=0)\n    stats.add(Record(level=\"info\"))\n    print(stats.count)\n",
        ),
        (
            "module_import.au",
            "from b import Stats\nimport a\n\ndef main():\n    mut stats = Stats(count=0)\n    stats.add(a.Record(level=\"info\"))\n    print(stats.count)\n",
        ),
        (
            "only_stats.au",
            "from b import Stats\n\ndef main():\n    mut stats = Stats(count=2)\n    print(stats.count)\n",
        ),
    ] {
        let main_path = temp.write(name, source);
        let output = run_path(&main_path)
            .unwrap_or_else(|error| panic!("{name} should run: {}", error.message));
        let expected = if name == "only_stats.au" { "2\n" } else { "1\n" };
        assert_eq!(output.stdout, expected, "{name}");
    }
}

#[test]
fn trap_in_an_imported_module_points_at_that_module() {
    let temp = TempDir::new("aura-modules-trap-location");
    temp.write(
        "lib.au",
        "public def first(xs: list[int64]) -> int64:\n    return xs[5]\n",
    );
    let main_source = "from lib import first\n\ndef main():\n    print(first([1, 2]))\n";
    let main_path = temp.write("main.au", main_source);
    let error = run_path(&main_path).expect_err("index 5 of a two-element list traps");
    let main_display = main_path.display().to_string();
    let rendered = error.render_with_source(&main_display, main_source);
    assert!(
        rendered.contains("lib.au:2:15") && rendered.contains("return xs[5]"),
        "{rendered}"
    );
    let structured = error.structured(&main_display);
    assert!(structured
        .primary_span
        .expect("trap has a span")
        .path
        .ends_with("lib.au"));
}

#[test]
fn a_task_started_in_a_module_runs_that_modules_function() {
    // The entry file has a function of the same name. Its other parameters
    // made lowering panic, and with equal ones it ran instead.
    for entry in [
        "def work(seen: Queue[str]):\n    _ = seen.put(\"entry\")\n",
        "def work(first: int32, second: int32):\n    print(first + second)\n",
    ] {
        let temp = TempDir::new("aura-modules-task-same-name");
        temp.write(
            "helper.au",
            "def work(seen: Queue[str]):\n    _ = seen.put(\"helper\")\n\npublic def run() -> str:\n    seen = Queue[str]()\n    with TaskGroup() as group:\n        group.start_soon(work, seen)\n    return seen.get_or(\"nothing\")\n",
        );
        let main_path = temp.write(
            "main.au",
            &format!("import helper\n\n{entry}\ndef main() -> int32:\n    print(helper.run())\n    return 0\n"),
        );
        let output = run_path(&main_path).expect("the task should run");
        assert_eq!(output.stdout, "helper\n");
    }
}
