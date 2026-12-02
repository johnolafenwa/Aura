use super::{aura_bin, TempDir};
use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

#[test]
fn html_docs_ship_an_offline_index_type_links_and_source_locations() {
    let temp = TempDir::new("aura-doc-html");
    let root = temp.path();
    fs::create_dir(root.join("src")).unwrap();
    fs::write(
        root.join("Aura.toml"),
        "[package]\nname = \"geometry\"\nversion = \"0.1.0\"\nedition = \"2026\"\n",
    )
    .unwrap();
    fs::write(
        root.join("src").join("shapes.au"),
        "\"\"\"A **collection**. <script>alert(1)</script>\n\n![image](https://example.invalid/image.png)\n\n```aura\nprint(1 < 2)\n```\n\"\"\"\n\npublic class Square:\n    public side: int64\n",
    )
    .unwrap();
    fs::write(
        root.join("src").join("measure.au"),
        "from shapes import Square as Shape\n\npublic def area(shape: Shape) -> int64:\n    return shape.side * shape.side\n",
    )
    .unwrap();
    let output = Command::new(aura_bin())
        .current_dir(root)
        .args(["doc", "--html", "site"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let site = root.join("site");
    let index = fs::read_to_string(site.join("index.html")).unwrap();
    assert!(index.contains("type=\"search\""));
    assert!(index.contains("modules/measure.html#area"));
    assert!(index.contains("modules/shapes.html#Square"));
    assert!(site.join("search.js").is_file() && site.join("style.css").is_file());
    let shapes = fs::read_to_string(site.join("modules").join("shapes.html")).unwrap();
    assert!(shapes.contains("<strong>collection</strong>"));
    assert!(shapes.contains("<pre><code class=\"language-aura\">print(1 &lt; 2)"));
    assert!(shapes.contains("&lt;script&gt;"));
    assert!(!shapes.contains("<script>alert"));
    assert!(!shapes.contains("<img"));
    let measure = fs::read_to_string(site.join("modules").join("measure.html")).unwrap();
    assert!(measure.contains("href=\"shapes.html#Square\">Shape</a>"));
    assert!(measure.contains("../source/measure.html#L3"));
    let source = fs::read_to_string(site.join("source").join("measure.html")).unwrap();
    assert!(source.contains("id=\"L3\""));
    assert!(source.contains("public def area"));
}

#[test]
fn format_cli_and_lsp_share_the_nearest_package_settings() {
    let temp = TempDir::new("aura-fmt-manifest");
    let manifest = temp.path().join("Aura.toml");
    fs::write(
        &manifest,
        "[package]\r\nname = \"style\"\r\nversion = \"0.1.0\"\r\nedition = \"2026\"\r\n\r\n[fmt]\r\nindent_width = 2\r\nquote_style = \"single\"\r\n",
    )
    .unwrap();
    let path = temp.path().join("main.au");
    let source = "def main():\r\n    print(\"hello\")\r\n";
    let expected = "def main():\n  print('hello')\n";
    fs::write(&path, source).unwrap();
    let check = Command::new(aura_bin())
        .args(["fmt", "--check"])
        .arg(&path)
        .output()
        .unwrap();
    assert_eq!(check.status.code(), Some(1));
    assert_eq!(fs::read_to_string(&path).unwrap(), source);

    let mut service = Command::new(aura_bin())
        .arg("lsp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let request = serde_json::json!({
        "id": 1,
        "semantic_interface_version": aura_compiler::SEMANTIC_INTERFACE_SCHEMA_VERSION,
        "method": "format",
        "path": path,
        "source": source,
    });
    writeln!(service.stdin.take().unwrap(), "{request}").unwrap();
    let response: serde_json::Value =
        serde_json::from_slice(&service.wait_with_output().unwrap().stdout).unwrap();
    assert_eq!(response["result"]["formatted"], expected);

    let formatted = Command::new(aura_bin())
        .arg("fmt")
        .arg(&path)
        .output()
        .unwrap();
    assert!(
        formatted.status.success(),
        "{}",
        String::from_utf8_lossy(&formatted.stderr)
    );
    assert_eq!(fs::read_to_string(&path).unwrap(), expected);

    fs::write(&manifest, "[package]\nname = \"style\"\nversion = \"0.1.0\"\nedition = \"2026\"\n[fmt]\nindent_width = 0\n").unwrap();
    let invalid = Command::new(aura_bin())
        .arg("fmt")
        .arg(&path)
        .output()
        .unwrap();
    assert_eq!(invalid.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&invalid.stderr).contains("AU2116"));
    assert_eq!(fs::read_to_string(&path).unwrap(), expected);
}

#[test]
fn package_tooling_example_runs_formats_and_generates_docs() {
    let temp = TempDir::new("aura-doc-fmt-example");
    let package = super::repo_root()
        .join("examples")
        .join("tooling")
        .join("package_docs");
    let root = temp.path();
    fs::create_dir(root.join("src")).unwrap();
    let main = PathBuf::from("src").join("main.au");
    for path in [
        PathBuf::from("Aura.toml"),
        main.clone(),
        PathBuf::from("src").join("shapes.au"),
    ] {
        fs::copy(package.join(&path), root.join(&path)).unwrap();
    }
    for args in [&["fmt", "--check", "src"][..], &["doc", "--html", "api"]] {
        let output = Command::new(aura_bin())
            .current_dir(root)
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    let run = Command::new(aura_bin())
        .current_dir(root)
        .args(["run", "--backend", "mir"])
        .arg(main)
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&run.stdout).trim(), "16");
    assert!(root.join("api").join("index.html").is_file());
}
