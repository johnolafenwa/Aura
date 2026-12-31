//! The proved payments ledger on the homepage: it verifies at `strict`, both
//! backends print the same result, and a bug in `pay` breaks the proof.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const PRINTS: &str = "true\ntrue\nfalse\n[37500, -5000, 37500]\n70000\n";

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn ledger() -> String {
    fs::read_to_string(repo_root().join("examples/proofs/payments_ledger.au"))
        .expect("read the ledger")
        .replace("\r\n", "\n")
}

/// A fresh directory holding `source` as `payments_ledger.au`.
fn project(name: &str, source: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("aura-ledger-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create temp dir");
    fs::write(dir.join("payments_ledger.au"), source).expect("write the ledger");
    dir
}

/// Runs `aura` on the ledger. A verification gets its own proof cache. A run
/// keeps the shared cache, which holds the compiled runtime.
fn aura(dir: &Path, args: &[&str]) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_aura"));
    if args[0] == "verify" {
        command.env("AURA_CACHE_DIR", dir.join(".aura-cache"));
    }
    command
        .current_dir(dir)
        .args(args)
        .arg("payments_ledger.au")
        .output()
        .expect("run aura")
}

fn have_solver() -> bool {
    let found = std::env::var_os("AURA_SMT_SOLVER").is_some()
        || std::env::var_os("PATH").is_some_and(|path| {
            std::env::split_paths(&path).any(|dir| {
                ["z3", "z3.exe", "cvc5", "cvc5.exe"]
                    .iter()
                    .any(|name| dir.join(name).is_file())
            })
        });
    assert!(
        found || std::env::var_os("CI").is_none(),
        "CI must install an SMT solver"
    );
    found
}

#[test]
fn the_ledger_is_proved_at_strict_as_the_homepage_says() {
    let source = ledger();
    let homepage = fs::read_to_string(repo_root().join("docs/index.md"))
        .expect("read the homepage")
        .replace("\r\n", "\n");
    let class = &source[source.find("class Ledger:").expect("class Ledger")
        ..source.find("\n\n\ndef main").expect("main")];
    assert!(
        homepage.contains(class),
        "docs/index.md must show the `Ledger` class of examples/proofs/payments_ledger.au"
    );
    if !have_solver() {
        return;
    }
    let dir = project("strict", &source);
    let output = aura(&dir, &["verify", "--strict"]);
    let report = String::from_utf8_lossy(&output.stdout).into_owned()
        + &String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{report}");
    for line in [
        "verified payments_ledger.au: 78 of 78 checks proved in 3 functions",
        "functions: 3 proved, 0 runtime-checked, 0 trusted, 0 failed",
    ] {
        assert!(report.contains(line), "{report}");
        assert!(homepage.contains(line), "the homepage must say: {line}");
    }
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn both_backends_check_the_contracts_and_print_the_same_balances() {
    let dir = project("run", &ledger());
    for backend in ["mir", "direct"] {
        let output = aura(&dir, &["run", "--no-verify", "--backend", backend]);
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            PRINTS,
            "{backend}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(output.status.success(), "{backend}");
    }
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn a_bug_in_the_ledger_breaks_the_proof() {
    if !have_solver() {
        return;
    }
    let source = ledger();
    let debit = "        self.balances[p.payer] -= p.cents\n";
    let credit = "        self.balances[p.payee] += p.cents\n";
    for (name, from, to, unproved) in [
        ("lost", credit, "", "moved("),
        (
            "created",
            credit,
            "        self.balances[p.payee] += p.cents + 1\n",
            "moved(",
        ),
        (
            "wrong-account",
            debit,
            "        self.balances[0] -= p.cents\n",
            "moved(",
        ),
        (
            "no-limit",
            "if not (self.can_pay(p) and self.has_room(p)):",
            "if not self.has_room(p):",
            "result == (",
        ),
        (
            "limit-off-by-one",
            ">= self.limits[p.payer]\n",
            ">= self.limits[p.payer] - 1\n",
            "self.balances[i] >= self.limits[i]",
        ),
        (
            "unknown-account",
            "Payment(payer=0, payee=2,",
            "Payment(payer=0, payee=3,",
            "p.payee < len(self.balances)",
        ),
    ] {
        assert_eq!(source.matches(from).count(), 1, "{name}");
        let dir = project(name, &source.replace(from, to));
        let output = aura(&dir, &["verify"]);
        let report = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(1), "{name}: {report}");
        assert!(
            report
                .lines()
                .any(|line| line.starts_with("error[AU5101]: cannot prove")
                    && line.contains(unproved)),
            "{name}: {report}"
        );
        let _ = fs::remove_dir_all(dir);
    }
}
