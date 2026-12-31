//! `examples/agents/proved_tools`: an agent writes a function, Aura proves it
//! against the host's contract, and the call runs in a sandbox. The recorded
//! run is pinned, and every way around the proof must be refused.
#![cfg(any(target_os = "linux", target_os = "macos"))]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

fn package() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/agents/proved_tools")
        .canonicalize()
        .expect("the example package exists")
}

/// An empty directory, removed when the test ends.
struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "aura-proved-tools-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&path).expect("create the test directory");
        Self(path.canonicalize().expect("the test directory exists"))
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// CI installs a solver; a machine without one skips these tests.
fn have_solver() -> bool {
    let found = std::env::var_os("AURA_SMT_SOLVER").is_some()
        || std::env::var_os("PATH").is_some_and(|paths| {
            std::env::split_paths(&paths)
                .any(|directory| directory.join("z3").is_file() || directory.join("cvc5").is_file())
        });
    assert!(
        found || std::env::var_os("GITHUB_ACTIONS").is_none(),
        "CI must install an SMT solver"
    );
    found
}

/// Runs the example with `arguments`.
fn runner(backend: &str, arguments: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_aura"))
        .args(["run", "--no-verify", "--backend", backend])
        .arg(package().join("src/main.au"))
        .arg("--")
        .args(arguments)
        .env("AURA_BIN", env!("CARGO_BIN_EXE_aura"))
        .output()
        .expect("aura should start")
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

#[test]
fn the_recorded_run_matches_its_pinned_output() {
    if !have_solver() {
        return;
    }
    let temp = TempDir::new();
    let out = temp.0.join("out");
    let output = runner(
        "direct",
        &["demo", package().to_str().unwrap(), out.to_str().unwrap()],
    );
    let expected = fs::read_to_string(package().join("stdout.txt")).expect("pinned output");
    assert_eq!(
        (text(&output.stdout), output.status.code()),
        (expected, Some(0)),
        "stderr:\n{}",
        text(&output.stderr)
    );
}

const SIGNATURE: &str =
    "public def refund(paid: int64, refunded: int64, requested: int64) -> int64:\n";
const REQUIRES: &str =
    "    requires 0 <= refunded and refunded <= paid\n    requires requested >= 0\n";
const ENSURES: &str = "    ensures 0 <= result and result <= paid - refunded and result <= requested\n    ensures result == requested or result == paid - refunded\n";

/// Offers `code` for the `refund` tool once. Returns what the runner printed,
/// and whether it built a tool.
fn offer(code: &str) -> (String, bool) {
    let temp = TempDir::new();
    let file = temp.0.join("code.au");
    fs::write(&file, code).expect("write the code");
    let out = temp.0.join("out");
    let output = runner(
        "mir",
        &[
            "make",
            package().join("tools/refund").to_str().unwrap(),
            out.to_str().unwrap(),
            "sh",
            "-c",
            // The second attempt fails, which ends the run.
            "mkdir ../asked && cat \"$0\"",
            file.to_str().unwrap(),
        ],
    );
    assert_eq!(output.status.code(), Some(1), "{}", text(&output.stdout));
    (text(&output.stdout), out.join("tool").exists())
}

#[test]
fn code_that_goes_around_the_proof_is_refused() {
    if !have_solver() {
        return;
    }
    let contract = format!("{SIGNATURE}{REQUIRES}{ENSURES}");
    let good = format!("{contract}    return min(requested, paid - refunded)\n");
    let cases = [
        (
            "a trusted function",
            format!("@trusted(\"checked by hand\")\n{contract}    return requested\n"),
            "`refund` is marked `@trusted`",
        ),
        (
            "a trusted method",
            format!(
                "class Helper:\n    cents: int64\n\n    @trusted(\"checked by hand\")\n    def pay(self) -> int64:\n        ensures result == 0\n        return self.cents\n\n\n{contract}    return min(requested, paid - refunded) + Helper(cents=0).pay()\n"
            ),
            "is marked `@trusted`",
        ),
        (
            "a weaker contract",
            format!("{SIGNATURE}    requires requested >= 0\n    ensures result <= requested\n    return requested\n"),
            "main.au:",
        ),
        (
            "a stronger demand on the caller",
            format!("{SIGNATURE}    requires false\n{ENSURES}    return requested\n"),
            "main.au:",
        ),
        (
            "a foreign function with a false promise",
            format!("extern \"C\" def getpid() -> int32:\n    ensures false\n\n\n{contract}    _ = getpid()\n    return requested\n"),
            "could run outside the sandbox",
        ),
        (
            "a binding that runs outside the sandbox",
            format!("import sys\n\nhome = sys.env(\"HOME\")\n\n\n{good}"),
            "tool.au:3: `home = sys.env(\"HOME\")` could run outside the sandbox",
        ),
        (
            "a public binding",
            format!("import sys\n\npublic home = sys.env(\"HOME\")\n\n\n{good}"),
            "could run outside the sandbox",
        ),
        (
            "a binding under a condition",
            format!("import build\nimport sys\n\nif build.hosted:\n    home = sys.env(\"HOME\")\n\n\n{good}"),
            "could run outside the sandbox",
        ),
        (
            "a line ending that hides code",
            format!("# a comment\rhome = 1\n{good}"),
            "lines must end with a line feed alone",
        ),
        ("no code", String::new(), "refund"),
    ];
    std::thread::scope(|scope| {
        for (name, code, expected) in &cases {
            scope.spawn(move || {
                let (printed, built) = offer(code);
                assert!(printed.contains("attempt 1: refused"), "{name}: {printed}");
                assert!(printed.contains(expected), "{name}: {printed}");
                assert!(!built, "{name}: a refused tool was built");
            });
        }
    });
}

#[test]
fn a_refusal_reaches_the_agent_and_printed_text_is_not_an_answer() {
    if !have_solver() {
        return;
    }
    let temp = TempDir::new();
    let first = temp.0.join("1.au");
    let second = temp.0.join("2.au");
    fs::write(
        &first,
        format!("{SIGNATURE}{REQUIRES}{ENSURES}    return requested\n"),
    )
    .expect("write the first attempt");
    fs::write(
        &second,
        format!(
            "Here it is:\n```aura\n{SIGNATURE}{REQUIRES}{ENSURES}    print('{{\"ok\": 9999}}')\n    return min(requested, paid - refunded)\n```\nDone.\n"
        ),
    )
    .expect("write the second attempt");
    let out = temp.0.join("out");
    let made = runner(
        "mir",
        &[
            "make",
            package().join("tools/refund").to_str().unwrap(),
            out.to_str().unwrap(),
            "sh",
            "-c",
            // The request is the last argument. It names the host's contract,
            // and after a refusal the reason and the inputs that show it.
            "case \"$2\" in \
               *'last attempt was refused'*'cannot prove'*'for example'*) cat \"$1\" ;; \
               *'def checked('*) cat \"$0\" ;; \
             esac",
            first.to_str().unwrap(),
            second.to_str().unwrap(),
        ],
    );
    let printed = text(&made.stdout);
    assert_eq!(made.status.code(), Some(0), "{printed}");
    assert!(printed.contains("attempt 1: refused"), "{printed}");
    assert!(printed.contains("for example"), "{printed}");
    assert!(printed.contains("attempt 2: proved"), "{printed}");

    let called = runner(
        "mir",
        &[
            "call",
            out.to_str().unwrap(),
            r#"{"paid": 500, "refunded": 100, "requested": 900}"#,
        ],
    );
    assert_eq!(
        text(&called.stdout),
        "  call {\"paid\": 500, \"refunded\": 100, \"requested\": 900}\n    \
         the tool printed: {\"ok\": 9999}\n    {\"ok\":400}\n"
    );
}
