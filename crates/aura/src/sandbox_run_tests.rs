use super::*;

fn args(text: &str) -> Vec<String> {
    text.split_whitespace().map(str::to_string).collect()
}

fn package(text: &str) -> Result<Settings, String> {
    Settings::from_manifest(Path::new("/p/Aura.toml"), text).map_err(|error| error.message)
}

#[test]
fn only_a_sandboxed_run_takes_the_limits() {
    let (settings, kept) = Settings::take(args("--memory 1GB a.au"));
    assert_eq!(settings, None);
    assert_eq!(kept, args("--memory 1GB a.au"));

    let (settings, kept) = Settings::take(args(
        "--sandbox --memory 64MB --cpu 1s --wall 2s --read a --read b --write c --net h:1 \
         --env HOME --allow-partial a.au",
    ));
    assert_eq!(kept, args("a.au"));
    assert_eq!(
        settings.unwrap(),
        Settings {
            memory: Some("64MB".into()),
            cpu: Some("1s".into()),
            wall: Some("2s".into()),
            read: Some(args("a b")),
            write: Some(args("c")),
            net: Some(args("h:1")),
            env: Some(args("HOME")),
            allow_partial: Some(true),
        }
    );
}

#[test]
fn a_package_sets_limits() {
    let settings = package(
        "[package]\nname = \"p\"\n[sandbox]\nmemory = \"1GB\"\ncpu = \"1s\"\nwall = \"2s\"\n\
         read = [\"data\"]\nwrite = [\"/out\"]\nnet = [\"*\"]\nenv = [\"HOME\"]\n\
         allow_partial = true\n",
    )
    .unwrap();
    let under = |path: &str| Path::new("/p").join(path).to_string_lossy().into_owned();
    assert_eq!(settings.read, Some(vec![under("data")]));
    assert_eq!(settings.write, Some(vec![under("/out")]));
    assert_eq!(settings.net, Some(args("*")));
    assert_eq!(settings.env, Some(args("HOME")));
    assert_eq!(settings.allow_partial, Some(true));
    assert_eq!(package("[package]\n").unwrap(), Settings::default());
}

#[test]
fn a_wrong_section_is_an_error() {
    for (text, reason) in [
        ("[sandbox]\nmemroy = \"1GB\"", "`memroy` is not a key"),
        ("[sandbox]\nmemory = 5", "`memory` takes text"),
        ("[sandbox]\nread = \"a\"", "`read` takes a list of text"),
        ("[sandbox]\nallow_partial = 1", "takes `true` or `false`"),
        ("sandbox = 3", "`sandbox` is not a section"),
        ("[sandbox", "invalid `[sandbox]` section"),
    ] {
        let message = package(text).unwrap_err();
        assert!(message.contains(reason), "{text}: {message}");
    }
}

#[test]
fn the_command_wins_over_the_package() {
    let directory = std::env::temp_dir().join(format!("aura-sandbox-run-{}", process::id()));
    std::fs::create_dir_all(directory.join("src")).unwrap();
    std::fs::write(
        directory.join("Aura.toml"),
        "[sandbox]\nmemory = \"1GB\"\nwall = \"1m\"\nread = [\"src\"]\n",
    )
    .unwrap();
    let entry = directory.join("src/main.au");
    let limits = |text: &str| Settings::take(args(text)).0.unwrap().limits(&entry);

    let package = limits("--sandbox").unwrap();
    assert_eq!(package.memory, Some(1_000_000_000));
    assert_eq!(package.wall, Some(60_000_000_000));
    assert_eq!(package.read.len(), 1);
    assert_eq!(package.cpu, None);

    let command = limits("--sandbox --memory 2MB --cpu 5ms").unwrap();
    assert_eq!(command.memory, Some(2_000_000));
    assert_eq!(command.cpu, Some(5_000_000));
    assert_eq!(command.wall, Some(60_000_000_000));

    for wrong in [
        "--sandbox --cpu fast",
        "--sandbox --memory lots",
        "--sandbox --net somewhere",
        "--sandbox --read /no/such/path",
    ] {
        assert_eq!(limits(wrong).unwrap_err().code, "AU2152", "{wrong}");
    }
    std::fs::remove_dir_all(&directory).unwrap();
}

#[test]
fn each_stop_says_why() {
    for (failure, text) in [
        (Failure::OutOfMemory, "more memory"),
        (Failure::OutOfCpu, "more CPU time"),
        (Failure::TimedOut, "ran longer"),
        (Failure::Crashed(11), "signal 11"),
        (
            Failure::unsupported("memory", "why"),
            "cannot enforce `memory`: why",
        ),
        (
            Failure::unsupported("read", "why"),
            "cannot enforce `read`: why",
        ),
        (Failure::Failed("broken".into()), "broken"),
        (Failure::Cancelled, "bad message"),
    ] {
        let error = explain(failure);
        assert_eq!(error.code, "AU4011");
        assert!(error.message.contains(text), "{}", error.message);
    }
}
