use std::path::Path;

use super::*;
use crate::verify::{FunctionReport, FunctionStatus};

fn function(status: FunctionStatus) -> FunctionReport {
    FunctionReport {
        name: "f".to_string(),
        span: Span::new(3, 1),
        status,
        marker: None,
        checks: 1,
        proved: 0,
    }
}

#[test]
fn the_default_level_is_contracts() {
    let manifest = Path::new("Aura.toml");
    let setting = Setting::from_manifest(
        manifest,
        "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2026\"\n",
    )
    .unwrap();
    assert_eq!(setting.level, Level::Contracts);
    assert_eq!(setting.manifest.as_deref(), Some(manifest));
}

#[test]
fn the_verify_section_sets_the_level() {
    for (text, level) in [
        ("off", Level::Off),
        ("contracts", Level::Contracts),
        ("strict", Level::Strict),
    ] {
        let source =
            format!("\u{feff}[package]\nname = \"demo\"\n\n[verify]\nlevel = \"{text}\"\n");
        let setting = Setting::from_manifest(Path::new("Aura.toml"), &source).unwrap();
        assert_eq!(setting.level, level);
        assert_eq!(setting.level.name(), text);
    }
}

#[test]
fn a_bad_verify_section_is_au2151() {
    for source in [
        "[verify]\nlevel = \"loose\"\n",
        "[verify]\nlevel = 3\n",
        "[verify]\nlevel = \"strict\"\ntimeout = 5\n",
        "[verify\n",
    ] {
        let error = Setting::from_manifest(Path::new("pkg/Aura.toml"), source).unwrap_err();
        assert_eq!(error.code, "AU2151", "{source}");
        assert!(error.message.contains("pkg/Aura.toml"), "{}", error.message);
    }
}

#[test]
fn a_file_outside_a_package_gets_the_default() {
    let dir = std::env::temp_dir().join(format!("aura-level-{}", std::process::id()));
    let nested = dir.join("pkg").join("src");
    std::fs::create_dir_all(&nested).unwrap();
    std::fs::write(
        dir.join("pkg").join("Aura.toml"),
        "[package]\nname = \"demo\"\n[verify]\nlevel = \"strict\"\n",
    )
    .unwrap();
    let inside = Setting::for_path(&nested.join("main.au")).unwrap();
    assert_eq!(inside.level, Level::Strict);
    assert_eq!(
        inside.manifest.as_deref(),
        Some(dir.join("pkg").join("Aura.toml").as_path())
    );
    std::fs::write(dir.join("pkg").join("Aura.toml"), "[verify\n").unwrap();
    assert_eq!(
        Setting::for_path(&nested.join("main.au")).unwrap_err().code,
        "AU2151"
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn each_level_stops_on_its_statuses() {
    use FunctionStatus::*;
    let stops = |level: Level| {
        [Proved, RuntimeChecked, Trusted, Failed].map(|status| level.stops(&function(status)))
    };
    assert_eq!(stops(Level::Off), [false, false, false, false]);
    assert_eq!(stops(Level::Contracts), [false, false, false, true]);
    assert_eq!(stops(Level::Strict), [false, true, false, true]);
    assert!(Level::Contracts.written_only());
    assert!(!Level::Strict.written_only());
    assert!(!Level::Off.written_only());
}

#[test]
fn the_stopping_diagnostic_names_each_function() {
    let failed = function(FunctionStatus::Failed);
    let mut other = function(FunctionStatus::RuntimeChecked);
    other.name = "g".to_string();
    let one = stopped(Level::Contracts, &[&failed], 0);
    assert_eq!(one.code, "AU5151");
    assert!(
        one.message.contains("1 function has a written contract"),
        "{}",
        one.message
    );
    let two = stopped(Level::Strict, &[&failed, &other], 0);
    assert!(
        two.message.contains("2 functions have a check"),
        "{}",
        two.message
    );
    let notes = two.notes.join("\n");
    assert!(
        notes.contains("`f` (failed), `g` (runtime-checked)"),
        "{notes}"
    );
    assert!(notes.contains("--no-verify"), "{notes}");
    let lints = stopped(Level::Strict, &[], 2);
    assert_eq!(lints.code, "AU5151");
    assert!(
        lints.message.contains("2 spec lints at level `strict`"),
        "{}",
        lints.message
    );
    assert_eq!(Level::Contracts.spec_lints(), SpecLints::Off);
    assert_eq!(Level::Strict.spec_lints(), SpecLints::Error);
    assert_eq!(Level::Off.spec_lints(), SpecLints::Off);
}

#[test]
fn the_bundled_solver_folder_comes_before_path() {
    let dir = std::env::temp_dir().join(format!("aura-bundled-{}", std::process::id()));
    let bin = dir.join("bin");
    let solver = bin.join(crate::verify::smt::BUNDLED_SOLVER_DIR);
    std::fs::create_dir_all(&solver).unwrap();
    let exe = bin.join("aura");
    let path = std::ffi::OsString::from("/usr/bin");
    let joined = crate::verify::smt::with_bundled([Some(&exe), Some(&exe)], &path);
    let dirs: Vec<_> = std::env::split_paths(&joined).collect();
    assert_eq!(dirs, [solver.clone(), std::path::PathBuf::from("/usr/bin")]);
    // An executable with no solver folder beside it leaves PATH alone.
    let lone = dir.join("aura");
    let joined = crate::verify::smt::with_bundled([Some(&lone), None], &path);
    assert_eq!(joined, path);
    std::fs::remove_dir_all(&dir).unwrap();
}

/// A program with a written `ensures` the engine proves, an overflow check
/// nobody wrote, and a written `assert` that is false.
const MIXED: &str = "def keep(x: int64) -> int64:\n    requires 0 <= x and x < 10\n    ensures result == x\n    return x\n\ndef grow(x: int64) -> int64:\n    return x * 2\n\ndef wrong(x: int64) -> int64:\n    requires x > 0\n    assert x > 5\n    return x\n\ndef main():\n    print(keep(1) + grow(2) + wrong(6))\n";

fn verify(options: &crate::verify::Options) -> Report {
    let program = crate::check_source(MIXED).expect("the program checks");
    let module = crate::mir::lower_for_verification(&program);
    crate::verify::verify_module(&program, &module, options).expect("the verifier runs")
}

#[test]
fn without_a_solver_the_engine_answers_alone() {
    let missing = std::env::temp_dir().join("aura-no-such-dir").join("z3");
    let options = crate::verify::Options {
        solver: Some(missing.to_string_lossy().into_owned()),
        engine: crate::verify::EngineMode::On,
        ..crate::verify::Options::default()
    };
    let error = crate::verify::verify_module(
        &crate::check_source(MIXED).unwrap(),
        &crate::mir::lower_for_verification(&crate::check_source(MIXED).unwrap()),
        &options,
    )
    .unwrap_err();
    assert_eq!(error.code, "AU5103");
    let report = verify(&crate::verify::Options {
        engine_without_solver: true,
        written_only: true,
        ..options
    });
    assert!(report.solver_missing);
    assert!(report.solver.contains("no solver"), "{}", report.solver);
    // Nothing is refuted without a solver: a check the engine cannot prove
    // is undecided, and the level does not stop on it.
    assert_eq!(report.failed(), 0);
    assert!(report.proved() >= 1, "{:?}", report.obligations);
    assert!(report.undecided() >= 1, "{:?}", report.obligations);
}

#[test]
fn written_only_solves_written_checks() {
    let options = crate::verify::Options {
        written_only: true,
        ..crate::verify::Options::default()
    };
    if crate::verify::smt::SolverCommand::find(None).is_err() {
        assert!(
            std::env::var_os("CI").is_none(),
            "CI must install an SMT solver"
        );
        return;
    }
    let report = verify(&options);
    assert!(
        report.obligations.iter().all(|ob| ob.kind.is_written()),
        "{:?}",
        report.obligations
    );
    let stopping: Vec<&str> = Level::Contracts
        .stopping(&report)
        .iter()
        .map(|function| function.name.as_str())
        .collect();
    assert_eq!(stopping, ["wrong"]);
    // At strict the overflows in `grow` and `main` count too.
    let full = verify(&crate::verify::Options::default());
    let stopping: Vec<&str> = Level::Strict
        .stopping(&full)
        .iter()
        .map(|function| function.name.as_str())
        .collect();
    assert_eq!(stopping, ["grow", "wrong", "main"]);
}
