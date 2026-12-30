use std::path::PathBuf;

use super::*;

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "aura-dev-build-{name}-{}-{}",
            std::process::id(),
            system_time_nanos()
        ));
        fs::create_dir_all(&path).expect("create a temporary directory");
        Self(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn args(texts: &[&str]) -> Vec<String> {
    texts.iter().map(|text| text.to_string()).collect()
}

#[test]
fn the_flag_is_taken_out_of_the_arguments() {
    assert_eq!(
        take_flag(args(&["-o", "app", "--dev", "app.au"])),
        (true, args(&["-o", "app", "app.au"]))
    );
    assert_eq!(take_flag(args(&["app.au"])), (false, args(&["app.au"])));
}

#[test]
fn each_option_that_does_not_go_with_dev_is_refused_by_name() {
    assert_eq!(refusal(false, false, false, false), None);
    for (refused, name) in [
        (refusal(true, false, false, false), "--debug"),
        (refusal(false, true, false, false), "--lib"),
        (refusal(false, false, true, false), "--target"),
        (refusal(false, false, false, true), "--remove-proved-checks"),
    ] {
        assert!(refused.is_some_and(|text| text.contains(name)), "{name}");
    }
}

#[test]
fn a_file_appears_under_its_name_only_when_it_is_whole() {
    let temp = TempDir::new("publish");
    let path = temp.0.join("a.o");
    let failed = publish(&path, |partial| {
        fs::write(partial, "half").expect("write");
        Err("stopped".to_string())
    });
    assert_eq!(failed, Err("stopped".to_string()));
    assert_eq!(fs::read_dir(&temp.0).expect("read").count(), 0);

    publish(&path, |partial| {
        assert_ne!(partial, path);
        fs::write(partial, "whole").map_err(|error| error.to_string())
    })
    .expect("publish");
    assert_eq!(fs::read_to_string(&path).expect("read"), "whole");
    assert_eq!(fs::read_dir(&temp.0).expect("read").count(), 1);
}

#[test]
fn only_the_objects_of_the_last_build_are_kept() {
    let temp = TempDir::new("objects");
    let kept = object_path(&temp.0, "kept");
    for path in [&kept, &object_path(&temp.0, "old")] {
        fs::write(path, "object").expect("write");
    }
    remove_other_objects(&temp.0, std::slice::from_ref(&kept));
    let left = fs::read_dir(&temp.0)
        .expect("read")
        .map(|entry| entry.expect("entry").path())
        .collect::<Vec<_>>();
    assert_eq!(left, [kept]);
}

#[test]
fn a_directory_no_build_used_for_thirty_days_is_removed() {
    let temp = TempDir::new("unused");
    for name in ["runtime-a", "programs"] {
        fs::create_dir(temp.0.join(name)).expect("create");
        mark_used(&temp.0.join(name));
    }
    let now = SystemTime::now();
    remove_unused(&temp.0, "runtime-", now);
    assert!(temp.0.join("runtime-a").exists());
    let later = now + KEEP_UNUSED + Duration::from_secs(60);
    remove_unused(&temp.0, "runtime-", later);
    assert!(!temp.0.join("runtime-a").exists());
    assert!(temp.0.join("programs").exists(), "another prefix is left");
}

#[test]
fn the_shared_runtime_holds_the_whole_archive() {
    let args = |os| {
        shared_runtime_args(os, Path::new("/lib/a.a"), Path::new("/cache/r"))
            .into_iter()
            .map(|arg| arg.into_string().expect("text"))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        args("linux"),
        [
            "-shared",
            "-Wl,-Bsymbolic",
            "-Wl,--whole-archive",
            "/lib/a.a",
            "-Wl,--no-whole-archive"
        ]
    );
    assert_eq!(
        args("macos"),
        [
            "-dynamiclib",
            "-Wl,-force_load,/lib/a.a",
            "-Wl,-install_name,/cache/r"
        ]
    );
}

#[test]
fn a_linker_that_fails_or_is_missing_is_an_error() {
    let missing = run_linker(&mut std::process::Command::new("/no/such/linker"));
    assert!(missing.is_err_and(|error| error.starts_with("failed to run native linker")));
    let aura = std::env::current_exe().expect("this test's program");
    let failed = run_linker(std::process::Command::new(aura).arg("--no-such-option"));
    assert!(failed.is_err_and(|error| error.starts_with("direct backend link failed")));
}
