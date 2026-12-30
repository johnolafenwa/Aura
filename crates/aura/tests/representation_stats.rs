//! Allocation measurements for the Batch 1 representation phase (checkpoint
//! Q9 A, Q15 A, Q16 A). Every program runs on both backends with
//! `AURA_RUNTIME_STATS=1`; the direct backend's union counts pin the ratified
//! inline layout, and the interpreter's counts are reference numbers.

use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

fn aura_bin() -> &'static str {
    env!("CARGO_BIN_EXE_aura")
}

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
        fs::write(&path, source).expect("failed to write source");
        path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Stats {
    union_payload_boxes: u64,
    closure_environments: u64,
    opaque_boxes: u64,
    callable_overflow_allocations: u64,
    cloned_elements: u64,
    retains: u64,
    releases: u64,
    clones: u64,
    freed_boxes: u64,
    conversions: u64,
}

fn parse_stats(stderr: &str, backend: &str) -> Stats {
    let prefix = format!("aura runtime stats ({backend}): ");
    let line = stderr
        .lines()
        .find(|line| line.starts_with(&prefix))
        .unwrap_or_else(|| panic!("no {backend} stats line in stderr:\n{stderr}"));
    let mut stats = Stats::default();
    for field in line[prefix.len()..].split_whitespace() {
        let (name, value) = field.split_once('=').expect("stats field");
        let value: u64 = value.parse().expect("stats value");
        match name {
            "union_payload_boxes" => stats.union_payload_boxes = value,
            "closure_environments" => stats.closure_environments = value,
            "opaque_boxes" => stats.opaque_boxes = value,
            "callable_overflow_allocations" => stats.callable_overflow_allocations = value,
            "cloned_elements" => stats.cloned_elements = value,
            "retains" => stats.retains = value,
            "releases" => stats.releases = value,
            "clones" => stats.clones = value,
            "freed_boxes" => stats.freed_boxes = value,
            "conversions" => stats.conversions = value,
            other => panic!("unexpected stats field `{other}`"),
        }
    }
    stats
}

fn run_with_stats(prefix: &str, source: &str, backend: &str) -> (String, Stats) {
    let temp = TempDir::new(prefix);
    let path = temp.write("main.au", source);
    let output = Command::new(aura_bin())
        .arg("run")
        .arg("--backend")
        .arg(backend)
        .arg(&path)
        .env("AURA_RUNTIME_STATS", "1")
        .output()
        .expect("failed to run aura");
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    assert!(
        output.status.success(),
        "{backend} run should succeed, stderr was:\n{stderr}"
    );
    (
        String::from_utf8_lossy(&output.stdout).to_string(),
        parse_stats(&stderr, backend),
    )
}

fn assert_both_backends(prefix: &str, source: &str, expected_stdout: &str) -> (Stats, Stats) {
    let (mir_stdout, mir) = run_with_stats(prefix, source, "mir");
    let (direct_stdout, direct) = run_with_stats(prefix, source, "direct");
    assert_eq!(mir_stdout, expected_stdout, "interpreter stdout");
    assert_eq!(direct_stdout, expected_stdout, "direct stdout");
    (mir, direct)
}

const SCALAR_UNION_LOCAL: &str = "def main():\n    value: int64 | None = 41\n    match value:\n        case int64 as number:\n            print(number + 1)\n        case None:\n            print(\"none\")\n";

const CLASS_UNION_LOCAL: &str = "class Point:\n    x: int64\n    y: int64\n\ndef main():\n    slot: Point | None = Point(x=3, y=4)\n    match slot:\n        case Point as point:\n            print(point.x + point.y)\n        case None:\n            print(\"none\")\n";

const UNION_CLASS_FIELD: &str = "class Slot:\n    value: int64 | None\n\ndef main():\n    slot = Slot(value=None)\n    match slot.value:\n        case int64 as number:\n            print(number)\n        case None:\n            print(\"empty\")\n    filled = Slot(value=7)\n    match filled.value:\n        case int64 as number:\n            print(number)\n        case None:\n            print(\"empty\")\n";

#[test]
fn stats_report_appears_only_when_requested_on_both_backends() {
    let temp = TempDir::new("repr-stats-shape");
    let path = temp.write("main.au", SCALAR_UNION_LOCAL);
    for backend in ["mir", "direct"] {
        let silent = Command::new(aura_bin())
            .args(["run", "--backend", backend])
            .arg(&path)
            .env_remove("AURA_RUNTIME_STATS")
            .output()
            .expect("failed to run aura");
        assert!(silent.status.success());
        assert!(
            !String::from_utf8_lossy(&silent.stderr).contains("aura runtime stats"),
            "{backend} must not report stats without the request"
        );
        let (_, stats) = run_with_stats("repr-stats-shape", SCALAR_UNION_LOCAL, backend);
        assert_eq!(stats.callable_overflow_allocations, 0);
        assert_eq!(
            stats.closure_environments, 0,
            "{backend} packs no closure here"
        );
    }
}

const OWNED_STRINGS: &str = "def label(name: str) -> str:\n    return name + \"!\"\n\ndef main():\n    mut names: list[str] = []\n    names.append(\"ada\")\n    copy = names[0].clone()\n    print(label(copy))\n    print(names)\n";

#[test]
fn direct_backend_counts_retains_releases_and_clones() {
    let (mir, direct) = assert_both_backends("repr-ownership", OWNED_STRINGS, "ada!\n[ada]\n");
    assert_eq!(
        (mir.retains, mir.releases, mir.clones),
        (0, 0, 0),
        "the interpreter has no boxes to retain or release"
    );
    assert!(direct.releases > 0, "the direct backend releases its boxes");
    assert!(
        direct.clones >= 1,
        "`names[0].clone()` copies the string box"
    );
    assert!(
        direct.releases >= direct.retains,
        "every retain is released: {direct:?}"
    );
}

const LAST_USE_MOVES: &str = "def keep(text: str) -> int64:\n    return len(text)\n\ndef main():\n    name = f\"ab{1}\"\n    print(keep(name))\n    print(keep(name))\n    last = f\"cd{2}\"\n    print(keep(last))\n    _measure = keep\n";

#[test]
fn direct_backend_moves_a_value_at_its_last_use() {
    // A function value reaches `keep`, so it owns its parameter. Only the
    // first call retains `name`. Each last use moves its value into the
    // call, and the callee releases it.
    let (_, direct) = assert_both_backends("repr-last-use", LAST_USE_MOVES, "3\n3\n3\n");
    assert_eq!(
        (direct.opaque_boxes, direct.retains, direct.releases),
        (3, 1, 4),
        "{direct:?}"
    );
    // Without the function value, only direct calls reach `keep`: each
    // caller keeps its string, so nothing is retained, and the caller
    // releases each string once.
    let direct_only = LAST_USE_MOVES.replace("    _measure = keep\n", "");
    let (_, direct) = assert_both_backends("repr-kept", &direct_only, "3\n3\n3\n");
    assert_eq!(
        (direct.opaque_boxes, direct.retains, direct.releases),
        (3, 0, 3),
        "{direct:?}"
    );
}

const MUTABLE_WRITES: &str = "def push(xs: mut list[int64], value: int64):\n    xs.append(value)\n    xs.swap(0, 0)\n\ndef main():\n    mut xs: list[int64] = [0]\n    mut counts: dict[str, int64] = {}\n    for i in range(10):\n        push(xs, i)\n        counts[\"k\"] = i\n    xs.reverse()\n    print(xs.len())\n    print(counts[\"k\"])\n";

#[test]
fn direct_mutable_arguments_and_collection_writes_take_no_reference() {
    // `xs` moves into each call and comes back through the write-back, and
    // each write changes the list's or the dict's box in place, so neither
    // is retained.
    let (_, direct) = assert_both_backends("repr-mutable", MUTABLE_WRITES, "11\n9\n");
    assert_eq!(direct.retains, 0, "{direct:?}");
}

const PAYLOAD_BINDINGS: &str = "enum Op:\n    Add\n    Mul\n\nenum Expr:\n    Num(int64)\n    Var(str)\n    Binary(Op, Expr, Expr)\n\ndef eval(expr: Expr, names: dict[str, int64]) -> int64:\n    match expr:\n        case Expr.Num(value):\n            return value\n        case Expr.Var(name):\n            return names[name]\n        case Expr.Binary(op, left, right):\n            a = eval(left, names)\n            b = eval(right, names)\n            match op:\n                case Op.Add:\n                    return a + b\n                case Op.Mul:\n                    return a * b\n\ndef main():\n    names = {\"x\": 3}\n    expr = Expr.Binary(Op.Mul, Expr.Var(\"x\"), Expr.Binary(Op.Add, Expr.Num(1), Expr.Var(\"x\")))\n    mut total = 0\n    for _ in range(10):\n        total += eval(expr, names)\n    print(total)\n";

#[test]
fn direct_payload_bindings_take_no_reference() {
    // Each binding holds the box its variant keeps the payload in, which
    // the scrutinee keeps while the binding is read. The ten evaluations
    // read 50 payloads and take no reference; building `expr` takes two.
    let (_, direct) = assert_both_backends("repr-payloads", PAYLOAD_BINDINGS, "120\n");
    assert!(direct.retains <= 2, "{direct:?}");
}

const LOOKUP_KEYS: &str = "def field(doc: dict[str, str], name: str) -> int64:\n    match doc.lookup(name):\n        case Lookup.Found(value):\n            return value.len()\n        case Lookup.Missing:\n            return 0\n\ndef bump(counts: mut dict[str, int64], key: str):\n    match mut counts.lookup(key):\n        case Lookup.Found(total):\n            total += 1\n        case Lookup.Missing:\n            counts[key.clone()] = 1\n\ndef slot(index: dict[str, int64], key: str) -> int64:\n    match index.get(key):\n        case Lookup.Found(position):\n            return position\n        case Lookup.Missing:\n            return -1\n\ndef main():\n    doc = {\"a\": \"xy\", \"b\": \"z\"}\n    mut counts: dict[str, int64] = {}\n    mut total = 0\n    for _ in range(10):\n        for key in doc.keys():\n            match doc.lookup(key):\n                case Lookup.Found(value):\n                    total += value.len()\n                case Lookup.Missing:\n                    pass\n        total += field(doc, \"a\") + field(doc, \"c\") + slot(counts, \"a\")\n        bump(counts, \"a\")\n    print(total)\n    print(counts[\"a\"])\n";

#[test]
fn direct_lookup_keys_and_scalar_results_take_no_reference() {
    // Each loan reads its key where the key lies, a shared parameter or
    // the temporary the loop's key moved into, and an `int64` found by
    // `get` is read out of its box, so none is retained.
    let (_, direct) = assert_both_backends("repr-lookup-keys", LOOKUP_KEYS, "94\n10\n");
    assert_eq!(direct.retains, 0, "{direct:?}");
}

#[test]
fn direct_scalar_union_local_allocates_no_union_box() {
    let (mir, direct) = assert_both_backends("repr-scalar-union", SCALAR_UNION_LOCAL, "42\n");
    assert!(
        mir.union_payload_boxes >= 1,
        "the interpreter boxes its union payload"
    );
    assert_eq!(
        direct.union_payload_boxes, 0,
        "an `int64 | None` local stays inline on the direct backend (Q9 A)"
    );
}

#[test]
fn direct_class_union_local_allocates_no_union_box() {
    let (_, direct) = assert_both_backends("repr-class-union", CLASS_UNION_LOCAL, "7\n");
    assert_eq!(
        direct.union_payload_boxes, 0,
        "a `Point | None` local stays inline on the direct backend (Q9 A)"
    );
}

#[test]
fn direct_union_class_field_allocates_no_union_box() {
    let (_, direct) = assert_both_backends("repr-union-field", UNION_CLASS_FIELD, "empty\n7\n");
    assert_eq!(
        direct.union_payload_boxes, 0,
        "a union class field is flattened into the plain class layout (Q9 A)"
    );
}

const UNION_EQUALITY: &str = "def main():\n    value: int64 | None = 5\n    print(value == None)\n    print(value == 5)\n    empty: int64 | None = None\n    print(empty == None)\n";

const UNION_ELEMENT_READ: &str = "def main():\n    items: list[int64 | None] = [7, None]\n    first: int64 | None = items[0]\n    match first:\n        case int64 as number:\n            print(number)\n        case None:\n            print(\"none\")\n";

#[test]
fn direct_union_equality_compares_inline_without_a_union_box() {
    let (_, direct) =
        assert_both_backends("repr-union-equality", UNION_EQUALITY, "false\ntrue\ntrue\n");
    assert_eq!(
        direct.union_payload_boxes, 0,
        "`value == None` and `value == 5` compare tags and members inline (Q9 A)"
    );
}

#[test]
fn direct_union_element_read_reenters_inline_from_the_list() {
    let (_, direct) = assert_both_backends("repr-union-element", UNION_ELEMENT_READ, "7\n");
    assert_eq!(
        direct.union_payload_boxes, 3,
        "the list boxes its two elements and hands out one copy for the read; the inline local adds none"
    );
}

const STRING_UNION_LOCAL: &str = "def main():\n    mut label: str | None = \"ada\"\n    match label:\n        case str as text:\n            print(text)\n        case None:\n            print(\"none\")\n    label = None\n    print(label == None)\n";

const LIST_UNION_LOCAL: &str = "def main():\n    items: list[int64] | None = [1, 2, 3]\n    match items:\n        case list[int64] as values:\n            print(values.len())\n        case None:\n            print(\"none\")\n";

const STRING_CLASS_UNION_TRAIT: &str = "trait Greet:\n    def greet(mut self) -> str\n\nclass Dog:\n    name: str\n    barks: int64\n\nclass Cat:\n    name: str\n\nimpl Greet for Dog:\n    def greet(mut self) -> str:\n        self.barks = self.barks + 1\n        return self.name + \" woof\"\n\nimpl Greet for Cat:\n    def greet(mut self) -> str:\n        return self.name + \" meow\"\n\ndef main():\n    mut pet: Dog | Cat = Dog(name=\"rex\", barks=0)\n    print(pet.greet())\n    match pet:\n        case Dog as dog:\n            print(dog.barks)\n        case Cat as cat:\n            print(cat.name)\n";

#[test]
fn direct_string_union_local_allocates_no_union_box() {
    let (_, direct) = assert_both_backends("repr-string-union", STRING_UNION_LOCAL, "ada\ntrue\n");
    assert_eq!(
        direct.union_payload_boxes, 0,
        "a `str | None` local holds its string as an owned handle word (Q9 A)"
    );
}

#[test]
fn direct_list_union_local_allocates_no_union_box() {
    let (_, direct) = assert_both_backends("repr-list-union", LIST_UNION_LOCAL, "3\n");
    assert_eq!(
        direct.union_payload_boxes, 0,
        "a `list[int64] | None` local holds its list as an owned handle word (Q9 A)"
    );
}

#[test]
fn direct_string_class_union_dispatches_without_a_union_box() {
    let (_, direct) = assert_both_backends(
        "repr-string-class-union",
        STRING_CLASS_UNION_TRAIT,
        "rex woof\n1\n",
    );
    assert_eq!(
        direct.union_payload_boxes, 0,
        "a `Dog | Cat` union of classes holding strings dispatches on its tag inline (Q9 A)"
    );
}

const CALLABLE_LOCAL: &str = "type Adder = Callable[def(value: int64) -> int64]

def make(offset: own int64) -> Adder:
    return Adder(lambda value: value + offset)

def main():
    mut total = 0
    mut index = 0
    while index < 100000:
        add = make(index)
        total = total + add(1)
        index = index + 1
    print(total)
";

const CALLABLE_OVERFLOW: &str = "type Adder = Callable[def(value: int64) -> int64]

def make(a: own int64, b: own int64, c: own int64, d: own int64) -> Adder:
    return Adder(lambda value: value + a + b + c + d)

def main():
    mut total = 0
    mut index = 0
    while index < 1000:
        add = make(index, 1, 2, 3)
        total = total + add(1)
        index = index + 1
    print(total)
";

const CALLABLE_BOUNDARY: &str = "type Step = Callable[def(int64) -> int64]

def main():
    base: int64 = 10
    steps: list[Step] = [Step(lambda v: v + base)]
    for step in steps:
        print(step(3))
    worker: def(int64) -> int64 = lambda value: value + base
    with TaskGroup() as group:
        task = group.start(worker, 41)
        print(task.result_or(0, timeout=1s))
";

#[test]
fn direct_callable_local_allocates_no_environment() {
    let (_, direct) = assert_both_backends("repr-callable-local", CALLABLE_LOCAL, "5000050000\n");
    assert_eq!(
        direct.closure_environments, 0,
        "a one-capture callable packs its environment into its own words (Q15 A)"
    );
    assert_eq!(direct.callable_overflow_allocations, 0);
}

#[test]
fn direct_callable_overflow_allocates_one_block_per_packing() {
    let (_, direct) = assert_both_backends("repr-callable-overflow", CALLABLE_OVERFLOW, "506500\n");
    assert_eq!(
        direct.closure_environments, 0,
        "a four-capture callable still boxes no environment (Q16 A)"
    );
    assert_eq!(
        direct.callable_overflow_allocations, 1000,
        "each four-capture packing takes one checked environment block (Q16 A)"
    );
}

#[test]
fn direct_callable_boundaries_box_once_each() {
    let (_, direct) = assert_both_backends("repr-callable-boundary", CALLABLE_BOUNDARY, "13\n51\n");
    assert_eq!(
        direct.closure_environments, 1,
        "a task start boxes the captures once, and a list store keeps the callable's words"
    );
    assert_eq!(direct.callable_overflow_allocations, 0);
}

/// A class whose collection fields are read, looped over, and appended to
/// from methods and free functions. Each operation should copy only the
/// elements it hands out, never the whole field.
const COLLECTION_FIELD_ACCESS: &str = r#"class Store:
    docs: list[dict[str, int64]] = []
    by_id: dict[str, int64] = {}

    def add(mut self, key: str, value: int64):
        add_doc(self.docs, self.by_id, key, value)

    def loop_total(self) -> int64:
        mut total = 0
        for doc in self.docs:
            total += doc.len()
        return total

    def point_total(self) -> int64:
        mut total = 0
        mut i = 0
        while i < self.docs.len():
            match self.docs.get(i):
                case Lookup.Found(doc):
                    total += doc.len()
                case Lookup.Missing:
                    pass
            if f"k{i}" in self.by_id:
                total += 1
            i += 1
        return total

    def position(self, key: str) -> int64:
        return find_position(self.by_id, key)

def add_doc(
    docs: mut list[dict[str, int64]],
    by_id: mut dict[str, int64],
    key: str,
    value: int64,
):
    mut doc: dict[str, int64] = {}
    doc["a"] = value
    doc["b"] = value
    by_id[key.clone()] = docs.len()
    docs.append(doc)

def find_position(by_id: dict[str, int64], key: str) -> int64:
    match by_id.get(key):
        case Lookup.Found(position):
            return position
        case Lookup.Missing:
            return -1

def main():
    mut store = Store()
    mut i = 0
    while i < 200:
        store.add(f"k{i}", i)
        i += 1
    print(store.loop_total())
    print(store.point_total())
    mut found = 0
    i = 0
    while i < 200:
        found += store.position(f"k{i}")
        i += 1
    print(found)
"#;

#[test]
fn direct_collection_field_access_does_not_clone_the_whole_field() {
    let (_, direct) = assert_both_backends(
        "repr-field-access",
        COLLECTION_FIELD_ACCESS,
        "400\n600\n19900\n",
    );
    // The same work on local variables copies 2,400 elements: each
    // appended document once, and each document handed out by the loop and
    // by `get`. Cloning the whole `docs` or `by_id` field per access copied
    // more than 580,000.
    assert!(
        direct.cloned_elements <= 2_400,
        "collection field access cloned {} elements on the direct backend",
        direct.cloned_elements
    );
}

/// Instances stored in a dictionary field and reached through `lookup`,
/// with shared and mutable methods called on the entry.
const LOOKUP_ENTRY_METHODS: &str = r#"class Bucket:
    items: list[int64] = []

    def size(self) -> int64:
        return self.items.len()

    def add(mut self, value: int64):
        self.items.append(value)

class Registry:
    buckets: dict[str, Bucket] = {}

    def add(mut self, name: str, value: int64):
        if name not in self.buckets:
            self.buckets[name.clone()] = Bucket()
        match mut self.buckets.lookup(name):
            case Lookup.Found(bucket):
                bucket.add(value)
            case Lookup.Missing:
                pass

    def size(self, name: str) -> int64:
        match self.buckets.lookup(name):
            case Lookup.Found(bucket):
                return bucket.size()
            case Lookup.Missing:
                return 0

def main():
    mut registry = Registry()
    mut i = 0
    while i < 200:
        registry.add("a", i)
        i += 1
    mut total = 0
    i = 0
    while i < 200:
        total += registry.size("a")
        i += 1
    print(total)
"#;

#[test]
fn direct_lookup_entry_methods_do_not_clone_the_entry() {
    let (_, direct) = assert_both_backends("repr-lookup-entry", LOOKUP_ENTRY_METHODS, "40000\n");
    // Each call, and the presence probe that begins each `lookup`, used to
    // copy the whole `Bucket`, up to 200 items, and the `in` test copied
    // the whole dictionary: more than 260,000 elements in all.
    assert!(
        direct.cloned_elements <= 1_000,
        "lookup entry methods cloned {} elements on the direct backend",
        direct.cloned_elements
    );
}

const NARROWED_UNION_FIELDS: &str = r#"class Bag:
    items: list[int64]
    tags: dict[str, int64]

class Shelf:
    bag: Bag | None

def main():
    mut shelf = Shelf(bag=Bag(items=[1], tags={"a": 1}))
    if shelf.bag is not None:
        shelf.bag.items.append(2)
        print(shelf.bag.items.len())
        print(len(shelf.bag.tags))
    mut bag: Bag | None = Bag(items=[3], tags={})
    if bag is not None:
        bag.items.append(4)
        print(bag.items)
"#;

#[test]
fn direct_collection_methods_on_narrowed_union_fields_run() {
    // A narrowed `Bag | None` stores its fields behind a union payload, so
    // the direct backend must not move them out of the slot by field name.
    assert_both_backends(
        "repr-narrowed-union-fields",
        NARROWED_UNION_FIELDS,
        "2\n1\n[3, 4]\n",
    );
}

const ALIASED_FIELD_OWNERS: &str = r#"class Bag:
    items: list[int64]

    def overlap(self, other: Bag) -> int64:
        return common(self.items, other.items)

    def size_with(self, other: list[int64]) -> int64:
        return self.items.len() * 10 + other.len()

class Reg:
    order: list[Bag] = []
    by: dict[str, Bag] = {}

def common(xs: list[int64], ys: list[int64]) -> int64:
    return xs.len() * 10 + ys.len()

def pair(x: Bag, y: Bag) -> int64:
    return common(x.items, y.items)

def by_index(x: Reg, y: Reg) -> int64:
    return x.order[0].size_with(y.order[0].items)

def by_entry(x: Reg, y: Reg) -> int64:
    match x.by.lookup("a"):
        case Lookup.Found(bag):
            return bag.size_with(y.by["a"].items)
        case Lookup.Missing:
            return -1

def main():
    b = Bag(items=[1, 2, 3])
    print(b.overlap(b))
    print(pair(b, b))
    mut r = Reg()
    r.order.append(Bag(items=[1, 2]))
    r.by["a"] = Bag(items=[1, 2, 3, 4])
    print(by_index(r, r))
    print(by_entry(r, r))
    print(b.items)
"#;

#[test]
fn direct_lending_does_not_empty_a_field_another_argument_reaches() {
    // Two borrowed parameters can name one instance, so `x.items` and
    // `y.items` may be the same field even though the places differ.
    assert_both_backends(
        "repr-aliased-field-owners",
        ALIASED_FIELD_OWNERS,
        "33\n33\n22\n44\n[1, 2, 3]\n",
    );
}

const NESTED_INDEX_WRITES: &str = r#"def main():
    mut d: dict[str, list[int64]] = {"a": [1]}
    d["a"][0] = 5
    mut nested: dict[str, dict[str, int64]] = {"a": {}}
    nested["a"]["k"] = 3
    mut grid = [[1], [2]]
    i = 1
    grid[i][0] += 40
    print(d)
    print(nested)
    print(grid)
"#;

#[test]
fn direct_nested_index_assignment_writes_the_collection() {
    // The direct backend used to write a temporary copy of `d["a"]`, so the
    // assignment was silently lost.
    assert_both_backends(
        "repr-nested-index-writes",
        NESTED_INDEX_WRITES,
        "{a: [5]}\n{a: {k: 3}}\n[[1], [42]]\n",
    );
}

const STRING_KEY_LOAN_BRANCHES: &str = r#"def first(d: dict[str, list[int64]], flag: bool) -> int64:
    match d.lookup("a"):
        case Lookup.Found(items):
            if flag:
                return items[0]
            print(items)
        case _:
            pass
    return -1

def main():
    mut d: dict[str, list[int64]] = {"a": [1]}
    for n in [1, 2, 3]:
        match d.lookup("a"):
            case Lookup.Found(items):
                if n > 1:
                    print(items.len())
                else:
                    print(0)
            case _:
                pass
    view sh = d["a"]
    if len(d) > 0:
        print(sh)
    else:
        print(0)
    print(first(d, true))
    print(first(d, false))
"#;

#[test]
fn direct_string_key_loan_ending_in_each_branch_releases_its_key() {
    // A loan that ends in both arms of an `if` used to release its string
    // key only on the arm compiled first, so the task leaked the key.
    assert_both_backends(
        "repr-string-key-loan-branches",
        STRING_KEY_LOAN_BRANCHES,
        "0\n1\n1\n[1]\n1\n[1]\n-1\n",
    );
}

/// Loops whose bodies only compare an element, measure it, or look a key up
/// in it, over 1,000 strings and 1,000 dictionaries, ten times each.
const BORROWED_LOOP_READS: &str = r#"def main():
    mut names: list[str] = []
    mut docs: list[dict[str, int64]] = []
    mut i = 0
    while i < 1000:
        names.append(f"user-{i % 10}")
        mut doc: dict[str, int64] = {}
        doc["age"] = i % 50
        docs.append(doc)
        i += 1
    mut hits = 0
    mut total = 0
    mut round = 0
    while round < 10:
        for name in names:
            if name == "user-7":
                hits += 1
            if name.len() > 6:
                hits += 1000
        for doc in docs:
            match doc.get("age"):
                case Lookup.Found(age):
                    total += age
                case Lookup.Missing:
                    pass
        round += 1
    print(hits)
    print(total)
"#;

#[test]
fn direct_borrowed_loop_reads_copy_no_element() {
    let (_, direct) = assert_both_backends(
        "repr-borrowed-loop-reads",
        BORROWED_LOOP_READS,
        "1000\n245000\n",
    );
    // Each of the 20,000 iterations used to copy its element into a fresh
    // box, for 65,003 boxes in all. Reading in place leaves the 15,003 boxes
    // of the setup loop and the boxes of the 10,000 `get` calls, which box
    // their key and their result.
    assert_eq!(
        direct.cloned_elements, 0,
        "a borrowed loop read copied elements on the direct backend"
    );
    assert!(
        direct.opaque_boxes <= 45_003,
        "borrowed loop reads built {} boxes on the direct backend",
        direct.opaque_boxes
    );
}

/// A document store whose documents hold `json.Value`, a recursive enum:
/// fields passed to a `mut` helper, appended to, and changed through a
/// `mut` lookup.
const JSON_DOCUMENT_FIELDS: &str = r#"import json

def keep(docs: mut list[dict[str, json.Value]], by_id: mut dict[str, int64], doc: own dict[str, json.Value]):
    by_id[f"s:{docs.len()}"] = docs.len()
    docs.append(doc)

class Store:
    docs: list[dict[str, json.Value]] = []
    by_id: dict[str, int64] = {}
    values: list[json.Value] = []

    def insert(mut self, doc: own dict[str, json.Value]):
        keep(self.docs, self.by_id, doc)

    def update(mut self, position: int64, changes: dict[str, json.Value]):
        match mut self.docs.lookup(position):
            case Lookup.Found(doc):
                for field, value in own changes.items():
                    doc[field] = value
            case Lookup.Missing:
                pass

def main():
    mut store = Store()
    mut changes: dict[str, json.Value] = {}
    changes["score"] = json.Value.Float(99.5)
    mut i = 0
    while i < 200:
        mut doc: dict[str, json.Value] = {}
        doc["name"] = json.Value.String(f"user-{i}")
        store.insert(doc)
        store.values.append(json.Value.Int(i))
        i += 1
    i = 0
    while i < 200:
        store.update(i, changes)
        i += 1
    print(store.docs.len() + store.values.len() + store.by_id.len())
    match store.docs.get(7):
        case Lookup.Found(doc):
            print(doc.len())
        case Lookup.Missing:
            print(0)
"#;

#[test]
fn direct_json_document_fields_are_lent_not_copied() {
    let (_, direct) = assert_both_backends("repr-json-fields", JSON_DOCUMENT_FIELDS, "600\n2\n");
    // `json.Value` holds `list[json.Value]`, which once read as a type
    // that might hold an instance. No field was lent, so each write copied
    // the whole list: 99,704 elements.
    assert!(
        direct.cloned_elements <= 10,
        "json document fields cloned {} elements on the direct backend",
        direct.cloned_elements
    );
}

const TYPED_LAYOUT_READS: &str = "enum Value:\n    Int(value: int64)\n    Text(value: str)\n\ncopy class Point:\n    x: int64\n    y: int64\n\nclass Condition:\n    column: int64\n    value: Value\n    at: Point\n\ndef weigh(value: Value) -> int64:\n    match value:\n        case Value.Int(number):\n            return number\n        case Value.Text(text):\n            return text.byte_len()\n\ndef main():\n    mut conditions: list[Condition] = []\n    mut points: list[Point] = []\n    for i in range(4):\n        conditions.append(Condition(column=i, value=Value.Int(i), at=Point(x=i, y=i)))\n        points.append(Point(x=i, y=2 * i))\n    conditions[1].value = Value.Text(\"abc\")\n    mut total = 0\n    for condition in conditions:\n        total += condition.column + weigh(condition.value) + condition.at.y\n    while points.len() > 0:\n        point = points.pop()\n        total += point.y\n    print(total)\n    print([Point(x=1, y=2)])\n";

#[test]
fn direct_typed_layouts_convert_only_at_the_print() {
    // Enum fields of a class, records in a list, and popped records move
    // as boxes and bytes; only printing a list of records builds a value
    // from a record's bytes. The interpreter keeps no typed layouts.
    let (mir, direct) = assert_both_backends(
        "repr-conversions",
        TYPED_LAYOUT_READS,
        "32\n[Point(x=1, y=2)]\n",
    );
    assert_eq!(mir.conversions, 0);
    assert_eq!(direct.conversions, 1, "{direct:?}");
}

#[test]
fn a_stored_wide_callable_owns_its_captures_as_runtime_values() {
    let source = r#"type Step = Callable[def(value: int64) -> int64]

def stored(a: int64, b: int64, c: int64, d: int64) -> list[Step]:
    return [Step(lambda value: value + a + b + c + d)]

def main() -> None:
    steps = stored(1, 2, 3, 4)
    print(steps[0](5))
"#;
    let (_, direct) = assert_both_backends("repr-stored-wide-callable", source, "15\n");
    assert_eq!(direct.closure_environments, 1);
    assert_eq!(direct.callable_overflow_allocations, 1);
}

#[test]
fn short_counter_keys_need_no_temporary_boxes_per_call() {
    let sample = |n: i64| {
        let source = format!(
            r#"def tally(counts: mut dict[str, int64], key: own str):
    match mut counts.lookup(key):
        case Lookup.Found(value):
            value += 1
        case Lookup.Missing:
            counts[key] = 1

def repeat(left: own str, right: own str):
    mut counts: dict[str, int64] = {{}}
    for _ in range({n}):
        tally(counts, left.clone())
        tally(counts, left + right)
        tally(counts, left + "/" + right)
    print(counts.values())

def main():
    repeat("red", "é")
"#
        );
        let (output, stats) = run_with_stats("repr-counter-keys", &source, "direct");
        assert_eq!(output, format!("[{n}, {n}, {n}]\n"));
        assert_eq!(stats.freed_boxes, stats.opaque_boxes);
        stats
    };
    let short = sample(2);
    let long = sample(200);
    assert_eq!(long.opaque_boxes, short.opaque_boxes);
    assert_eq!(long.clones, short.clones);
}

#[test]
fn small_bigint_arithmetic_keeps_the_loop_accumulator_inline() {
    let sample = |count: u64| {
        let source = format!(
            "from numbers import BigInt\n\ndef main() -> None:\n    mut total = BigInt.from_int(0)\n    for i in range({count}):\n        total = total + BigInt.from_int(i)\n    print(str(total))\n"
        );
        let (out, stats) = run_with_stats("repr-small-bigint", &source, "direct");
        assert_eq!(out, format!("{}\n", count * (count - 1) / 2));
        stats
    };
    let short = sample(16);
    let long = sample(256);
    assert_eq!(
        long.opaque_boxes, short.opaque_boxes,
        "additional small additions allocate no boxes"
    );
    assert_eq!(long.union_payload_boxes, short.union_payload_boxes);
}

#[test]
fn frozen_children_are_released_without_expanding_the_tree() {
    let source = r#"enum Tree:
    Leaf
    Fork(a: indirect Tree, b: indirect Tree)

def make(depth: int64) -> Tree:
    if depth == 0:
        return Tree.Leaf
    return Tree.Fork(a=make(depth - 1), b=make(depth - 1))

def size(t: Tree) -> int64:
    match t:
        case Tree.Leaf:
            return 1
        case Tree.Fork(a, b):
            return 1 + size(a) + size(b)

def main():
    print(size(make(8)))
"#;
    let (_, direct) = assert_both_backends("repr-frozen-tree", source, "511\n");
    assert_eq!(direct.opaque_boxes, direct.freed_boxes, "{direct:?}");
    assert!(direct.opaque_boxes < 32, "{direct:?}");
}

#[test]
fn repeated_text_variants_copy_only_when_necessary() {
    let source = r#"enum Cell:
    Word(value: str)
    Number(value: int64)

def key(cell: Cell) -> str:
    match cell:
        case Cell.Word(value):
            return value.clone()
        case Cell.Number(value):
            return f"{value}"

def main():
    mut cells: list[Cell] = []
    for _ in range(6):
        cells.append(Cell.Word(value="héllo"))
    mut total = 0
    for _ in range(100):
        total += key(cells[5]).byte_len()
    print(total)
"#;
    let (_, direct) = assert_both_backends("repr-shared-word", source, "600\n");
    assert_eq!(direct.opaque_boxes, direct.freed_boxes, "{direct:?}");
    assert!(direct.opaque_boxes < 32, "{direct:?}");
}

#[test]
fn repeated_text_payload_as_a_dictionary_key_needs_no_box_per_lookup() {
    let source = r#"enum Cell:
    Word(value: str)
    Number(value: int64)


def main():
    mut cells: list[Cell] = []
    for _ in range(8):
        cells.append(Cell.Word(value="héllo"))
    mut weights: dict[str, int64] = {"héllo": 4}
    mut total = 0
    for i in range(128):
        mut name = ""
        match cells[7]:
            case Cell.Word(s):
                name = s.clone()
            case Cell.Number(n):
                name = f"{n}"
        match weights.get(name):
            case Lookup.Found(found):
                total += found
            case Lookup.Missing:
                weights[name.clone()] = i
    print(total)
"#;
    let (_, direct) = assert_both_backends("repr-shared-key", source, "512\n");
    assert_eq!(direct.opaque_boxes, direct.freed_boxes, "{direct:?}");
    assert!(direct.opaque_boxes < 32, "{direct:?}");
}

#[test]
fn borrowed_dictionary_fields_can_be_read_by_an_independent_mutable_receiver() {
    let source = r#"
class Cursor:
    keys: list[str]
    index: int64

    def read(mut self, values: dict[str, int64]) -> int64:
        key = self.keys[self.index].clone()
        self.index += 1
        return values[key]


class Scores:
    values: dict[str, int64]

    def total(self, count: int64) -> int64:
        requires count >= 0 and count <= 100
        mut cursor = Cursor(keys=["a", "b"], index=0)
        mut score = 0
        for _ in range(count):
            cursor.index = 0
            score += cursor.read(self.values)
            score += cursor.read(self.values)
        return score


def main() -> int32:
    scores = Scores(values={"a": 31, "b": -7})
    print(scores.total(80))
    return 0
"#;
    let (_, direct) = assert_both_backends("repr-method-field-reads", source, "1920\n");
    assert_eq!(direct.cloned_elements, 0, "copied the scores during a read");
    // At most one key per read, plus the fixed setup.
    assert!(direct.opaque_boxes <= 175, "{} boxes", direct.opaque_boxes);
}

#[test]
fn unchanged_word_copies_need_no_boxes_along_unedited_paths() {
    let source = include_str!("../../aura-compiler/tests/fixtures/run-pass/edited_words.au");
    let sample = |n: i64| {
        let mut source = source
            .split("def main")
            .next()
            .unwrap()
            .replace("i % 3 == 0", "i == 0")
            .replace("i % 5 == 0", "i == 1")
            .replace("i % 2 == 1", "i == 2");
        source.push_str(&format!(
            "def main():\n    print(select_words({n}).len())\n"
        ));
        let (out, stats) = run_with_stats("repr-edited-words", &source, "direct");
        assert_eq!(out, format!("{n}\n"));
        assert_eq!(stats.freed_boxes, stats.opaque_boxes);
        stats
    };
    let short = sample(4);
    let long = sample(400);
    assert_eq!(long.opaque_boxes, short.opaque_boxes);
    // The destination list still copies each string into its own
    // storage. Only the temporary box goes away.
    assert_eq!((short.clones, long.clones), (4, 400));
}

#[test]
fn json_preorder_visits_use_constant_boxes_on_a_parsed_document() {
    let fixture = include_str!("../../aura-compiler/tests/fixtures/run-pass/json_preorder.au");
    let sample = |n: usize| {
        let mut source = fixture.split("def main").next().unwrap().to_owned();
        let item = r#"{\"k\":[0,\"é\",true,null]}"#;
        let text = vec![item; n].join(",");
        source.push_str(&format!("def main():\n    report(\"[{text}]\")\n"));
        let (out, stats) = run_with_stats("repr-json-preorder", &source, "direct");
        assert_eq!(out, format!("0 {} {} {}\n", 2 * n, 2 * n + 1, 11 * n));
        assert_eq!(stats.freed_boxes, stats.opaque_boxes);
        stats.opaque_boxes
    };
    assert_eq!(sample(120), sample(2));
}

#[test]
fn length_only_regex_replacement_keeps_no_string_box_per_call() {
    let measure = |n: i64| {
        let source = format!(
            r#"import regex

def main():
    match regex.compile(r"([a-z]+)=([0-9]+)"):
        case Result.Ok(pattern):
            mut total = 0
            for _ in range({n}):
                result = pattern.replace_all("a=10 b=2", "$2☀$1")
                total += result.len()
            print(total)
        case Result.Err(regex.Error.Invalid(message)):
            print(message)
"#
        );
        let (out, stats) = run_with_stats("repr-regex-length", &source, "direct");
        assert_eq!(out, format!("{}\n", 8 * n));
        assert_eq!(stats.freed_boxes, stats.opaque_boxes);
        stats.opaque_boxes
    };
    assert_eq!(measure(100), measure(10));
}

#[test]
fn private_format_suffix_needs_only_the_prefix_and_final_result() {
    let sample = |n: usize| {
        let source = format!(
            r#"def main():
    mut size: int64 = 0
    for i in range({n}):
        line = f"{{i}} of {{{n}}}: " + f"{{i}} / {{i}}."
        size += line.byte_len()
    print(size)
"#
        );
        let expected: usize = (0..n)
            .map(|i| format!("{i} of {n}: {i} / {i}.").len())
            .sum();
        let (out, stats) = run_with_stats("repr-format-suffix", &source, "direct");
        assert_eq!(out, format!("{expected}\n"));
        assert_eq!(stats.freed_boxes, stats.opaque_boxes);
        stats.opaque_boxes
    };
    assert!(sample(100) <= sample(10) + 2 * 90);
}

#[test]
fn a_replacement_helper_can_append_without_a_box_per_part() {
    let sample = |n: usize| {
        let source = format!(
            r#"def escape(text: str) -> str:
    return text.replace("&", "&amp;").replace("<", "&lt;")

def write(out: mut list[str], text: str):
    out.append(escape(text))

def render(text: str) -> str:
    mut parts: list[str] = []
    for _ in range({n}):
        write(parts, text)
    return "-".join(parts)

def main():
    print(render("β<&"))
"#
        );
        let (out, stats) = run_with_stats("repr-replacement-join", &source, "direct");
        assert_eq!(out, format!("{}\n", vec!["β&lt;&amp;"; n].join("-")));
        assert_eq!(stats.freed_boxes, stats.opaque_boxes);
        stats.opaque_boxes
    };
    assert_eq!(sample(100), sample(10));
}

#[test]
fn joining_dictionary_text_allocates_no_box_per_read() {
    let sample = |n: usize| {
        let source = format!(
            r#"def escape(s: str) -> str:
    return s.replace("&", "&amp;").replace("<", "&lt;")

def choose_text(first: dict[str, str], second: dict[str, str], key: str) -> str:
    match first.get(key):
        case Lookup.Found(s):
            return s.clone()
        case Lookup.Missing:
            return second[key].clone()

def write(out: mut list[str], names: list[str], first: dict[str, str], second: dict[str, str]):
    for i in range({n}):
        out.append(escape(choose_text(first, second, names[i % 2])))

def render() -> str:
    mut parts: list[str] = []
    write(parts, ["sky", "sea"], {{"sky": "<β"}}, {{"sea": "&海"}})
    return ".".join(parts)

def main():
    print(render())
"#
        );
        let (out, stats) = run_with_stats("repr-dictionary-join", &source, "direct");
        assert_eq!(out, format!("{}\n", vec!["&lt;β.&amp;海"; n / 2].join(".")));
        assert_eq!(stats.freed_boxes, stats.opaque_boxes);
        stats.opaque_boxes
    };
    assert_eq!(sample(100), sample(10));
}

#[test]
fn literal_dictionary_assignments_do_not_clone_the_key_on_every_write() {
    let sample = |n: usize| {
        let source = format!(
            r#"def main():
    mut flags: dict[str, bool] = {{}}
    mut counts: dict[str, int64] = {{}}
    for i in range({n}):
        counts["café"] = i
        flags[""] = i % 2 == 0
    print(counts["café"])
    print(flags[""])
"#
        );
        let (out, stats) = run_with_stats("repr-literal-keys", &source, "direct");
        assert_eq!(out, format!("{}\nfalse\n", n - 1));
        assert_eq!(stats.freed_boxes, stats.opaque_boxes);
        stats.clones
    };
    assert_eq!(sample(100), sample(10));
}

#[test]
fn local_dictionary_joins_allocate_no_box_per_read() {
    let sample = |n: usize| {
        let source = format!(
            r#"def escape(s: str) -> str:
    return s.replace("&", "&amp;").replace("<", "&lt;")

def render(table: dict[str, str], key: str) -> str:
    mut parts: list[str] = []
    for _ in range({n}):
        parts.append(table[key].clone())
        parts.append(escape(table[key].clone()))
    return "/".join(parts)

def main():
    print(render({{"k": "猫<&"}}, "k"))
"#
        );
        let (out, stats) = run_with_stats("repr-local-dictionary-join", &source, "direct");
        assert_eq!(out, format!("{}\n", vec!["猫<&/猫&lt;&amp;"; n].join("/")));
        assert_eq!(stats.freed_boxes, stats.opaque_boxes);
        stats.opaque_boxes
    };
    assert_eq!(sample(100), sample(10));
}
