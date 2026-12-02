use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_TEMP_ID: AtomicU64 = AtomicU64::new(0);

fn aura_bin() -> &'static str {
    env!("CARGO_BIN_EXE_aura")
}

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("aura crate should live under workspace/crates/aura")
        .to_path_buf()
}

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(prefix: &str) -> Self {
        let id = NEXT_TEMP_ID.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("{prefix}-{}-{id}", std::process::id()));
        fs::create_dir_all(&path).expect("failed to create temporary test directory");
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn normalize_newlines(text: &str) -> String {
    text.replace("\r\n", "\n")
}

fn binary_path(dir: &Path, stem: &str) -> PathBuf {
    dir.join(format!("{stem}{}", std::env::consts::EXE_SUFFIX))
}

#[test]
fn mir_and_direct_backends_run_time_zones_example() {
    let example = repo_root()
        .join("examples")
        .join("time")
        .join("time_zones.au");
    let expected = concat!(
        "2026-07-01T12:00:00+01:00[Europe/London]\n",
        "2026-07-01T07:00:00-04:00[America/New_York]\n",
        "2026-07-01T20:00:00+09:00[Asia/Tokyo]\n",
        "2026-07-01 12:00 BST (+01:00)\n",
        "skipped: 2026-03-29T01:30:00 does not exist in Europe/London\n",
        "2026-03-29T00:30:00+00:00[Europe/London] (GMT, dst=false)\n",
        "2026-03-29T02:30:00+01:00[Europe/London] (BST, dst=true)\n",
        "2026-03-29T02:30:00+01:00[Europe/London] (BST, dst=true)\n",
        "ambiguous: 2026-11-01T01:30:00 occurs twice in America/New_York\n",
        "2026-11-01T01:30:00-04:00[America/New_York] (EDT, dst=true)\n",
        "2026-11-01T01:30:00-05:00[America/New_York] (EST, dst=false)\n",
        "2026-11-01T01:30:00-04:00[America/New_York] (EDT, dst=true)\n",
        "2026-03-08T03:30:00-04:00[America/New_York] (EDT, dst=true)\n",
        "2026-07-01T12:00:00+01:00[Europe/London] (BST, dst=true)\n",
        "unknown zone: Mars/Olympus\n",
        "true\n",
        "true\n",
    );

    let mir = Command::new(aura_bin())
        .arg("run")
        .arg(&example)
        .output()
        .expect("failed to run aura run on time_zones example");
    assert!(
        mir.status.success(),
        "MIR run should succeed for time_zones.au, stderr:\n{}",
        String::from_utf8_lossy(&mir.stderr)
    );
    assert_eq!(
        normalize_newlines(&String::from_utf8_lossy(&mir.stdout)),
        expected
    );

    let temp = TempDir::new("aura-time-zones-direct");
    let exe = binary_path(temp.path(), "time_zones");
    let build = Command::new(aura_bin())
        .arg("build")
        .arg("--backend")
        .arg("direct")
        .arg("-o")
        .arg(&exe)
        .arg(&example)
        .output()
        .expect("failed to build time_zones example with direct backend");
    assert!(
        build.status.success(),
        "direct build should succeed for time_zones.au, stderr:\n{}",
        String::from_utf8_lossy(&build.stderr)
    );

    let run = Command::new(&exe)
        .output()
        .expect("failed to run direct-backend time_zones binary");
    assert!(
        run.status.success(),
        "direct-backend time_zones binary should succeed, stderr:\n{}",
        String::from_utf8_lossy(&run.stderr)
    );
    assert_eq!(
        normalize_newlines(&String::from_utf8_lossy(&run.stdout)),
        expected
    );
}

#[test]
fn tz_local_honors_tz_env_on_mir_and_direct_backends() {
    let temp = TempDir::new("aura-time-zones-local");
    let source = temp.path().join("local_zone.au");
    fs::write(
        &source,
        concat!(
            "import tz\n",
            "def main():\n",
            "    match tz.local():\n",
            "        case Result.Ok(zone):\n",
            "            print(zone.name())\n",
            "        case Result.Err(tz.Error.UnknownZone(name)):\n",
            "            print(f\"err:{name}\")\n",
            "        case Result.Err(_):\n",
            "            print(\"other\")\n",
        ),
    )
    .expect("failed to write local_zone.au");

    let mir = Command::new(aura_bin())
        .env("TZ", "America/New_York")
        .arg("run")
        .arg(&source)
        .output()
        .expect("failed to run local_zone.au on MIR");
    assert!(
        mir.status.success(),
        "MIR run failed:\n{}",
        String::from_utf8_lossy(&mir.stderr)
    );
    assert_eq!(
        normalize_newlines(&String::from_utf8_lossy(&mir.stdout)),
        "America/New_York\n"
    );

    let exe = binary_path(temp.path(), "local_zone");
    let build = Command::new(aura_bin())
        .arg("build")
        .arg("--backend")
        .arg("direct")
        .arg("-o")
        .arg(&exe)
        .arg(&source)
        .output()
        .expect("failed to build local_zone.au");
    assert!(
        build.status.success(),
        "direct build failed:\n{}",
        String::from_utf8_lossy(&build.stderr)
    );

    let run = Command::new(&exe)
        .env("TZ", "Asia/Tokyo")
        .output()
        .expect("failed to execute local_zone binary");
    assert!(
        run.status.success(),
        "direct run failed:\n{}",
        String::from_utf8_lossy(&run.stderr)
    );
    assert_eq!(
        normalize_newlines(&String::from_utf8_lossy(&run.stdout)),
        "Asia/Tokyo\n"
    );
}
