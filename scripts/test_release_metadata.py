#!/usr/bin/env python3
"""Release-metadata regression tests for the Aura technical preview."""

from __future__ import annotations

import json
import pathlib
import re
import unittest


ROOT = pathlib.Path(__file__).resolve().parents[1]
VERSION = "0.18.0"
EXTENSION_VERSION = "0.18.0"


class ReleaseMetadataTests(unittest.TestCase):
    def test_bundled_solver_notice_matches_the_ci_pin(self) -> None:
        requirement = (ROOT / "scripts/z3-requirements.txt").read_text()
        pin = re.search(r"^z3-solver==([0-9.]+)", requirement, re.MULTILINE).group(1)
        notice = (ROOT / "THIRD-PARTY-NOTICES.txt").read_text()
        self.assertIn(f"z3-solver {pin}", notice)
        self.assertIn("Copyright (c) Microsoft Corporation", notice)
        self.assertIn("Permission is hereby granted, free of charge", notice)
        self.assertIn("OTHER DEALINGS IN THE SOFTWARE.", " ".join(notice.split()))

    def test_product_manifests_and_locks_record_current_versions(self) -> None:
        cargo_manifest = (ROOT / "Cargo.toml").read_text()
        workspace_version = re.search(
            r"\[workspace\.package\].*?^version\s*=\s*\"([^\"]+)\"",
            cargo_manifest,
            re.MULTILINE | re.DOTALL,
        )
        self.assertIsNotNone(workspace_version)
        self.assertEqual(workspace_version.group(1), VERSION)

        cargo_lock = (ROOT / "Cargo.lock").read_text()
        workspace_packages = {}
        for package in cargo_lock.split("[[package]]")[1:]:
            name_match = re.search(r'^name = "([^"]+)"$', package, re.MULTILINE)
            version_match = re.search(r'^version = "([^"]+)"$', package, re.MULTILINE)
            if (
                name_match is not None
                and version_match is not None
                and name_match.group(1) in {"aura", "aura-compiler"}
            ):
                workspace_packages[name_match.group(1)] = version_match.group(1)
        self.assertEqual(
            workspace_packages,
            {"aura": VERSION, "aura-compiler": VERSION},
        )

        fuzz_lock = (ROOT / "fuzz/Cargo.lock").read_text()
        fuzz_compiler = re.search(
            r'\[\[package\]\]\nname = "aura-compiler"\nversion = "([^"]+)"',
            fuzz_lock,
        )
        self.assertIsNotNone(fuzz_compiler)
        self.assertEqual(fuzz_compiler.group(1), VERSION)

        manifests = {
            "root": ROOT / "package.json",
            "lsp": ROOT / "tools/aura-language-server/package.json",
        }
        for label, path in manifests.items():
            with self.subTest(label=label):
                self.assertEqual(json.loads(path.read_text())["version"], VERSION)
        self.assertEqual(
            json.loads((ROOT / "tools/vscode-aura/package.json").read_text())["version"],
            EXTENSION_VERSION,
        )

        root_lock = json.loads((ROOT / "package-lock.json").read_text())
        self.assertEqual(root_lock["version"], VERSION)
        self.assertEqual(root_lock["packages"][""]["version"], VERSION)
        self.assertEqual(
            root_lock["packages"]["tools/aura-language-server"]["version"],
            VERSION,
        )
        self.assertEqual(
            root_lock["packages"]["tools/vscode-aura"]["version"],
            EXTENSION_VERSION,
        )

        # This npm workspace intentionally uses one root lock. The LSP and
        # extension entries above are their lock records; package-local lock
        # files would split dependency resolution and are not maintained.

    def test_documentation_names_the_current_semantic_interface_and_cache_format(self) -> None:
        compiler = (ROOT / "crates/aura-compiler/src/lib.rs").read_text()
        schema = re.search(
            r"pub const SEMANTIC_INTERFACE_SCHEMA_VERSION: u32 = (\d+);", compiler
        )
        self.assertIsNotNone(schema)
        schema = schema.group(1)
        cli = (ROOT / "crates/aura/src/main.rs").read_text()
        cache = re.search(r'const NATIVE_CACHE_FORMAT: &str = "aura-native-cache-(v\d+)";', cli)
        self.assertIsNotNone(cache)
        cache = cache.group(1)

        pages = [
            "README.md",
            "crates/aura/README.md",
            "tools/aura-language-server/README.md",
            "docs/manual/cli-and-tooling.md",
            "docs/manual/diagnostics.md",
            "docs/manual/status-and-compatibility.md",
        ]
        patterns = [
            r"semantic[_ -]interface[_ -](?:schema )?version(?: is)?[`:\" ]*(\d+)",
            r"semantic schema version `(\d+)`",
            r"semantic-interface\s+schema(?: version)?\s+`v?(\d+)`",
        ]
        for page in pages:
            text = (ROOT / page).read_text()
            for pattern in patterns:
                for found in re.findall(pattern, text, re.IGNORECASE):
                    with self.subTest(page=page, pattern=pattern):
                        self.assertEqual(found, schema)
            for found in re.findall(r"native cache format `(v\d+)`", text):
                with self.subTest(page=page, cache=found):
                    self.assertEqual(found, cache)

    def test_maintained_pages_frame_the_current_minor_release(self) -> None:
        current_minor = ".".join(VERSION.split(".")[:2])
        major, minor = (int(part) for part in current_minor.split("."))
        stale_minors = [f"{major}.{minor - 1}"] if minor else []
        pages = [ROOT / "README.md", ROOT / "SECURITY.md", ROOT / "SUPPORTED_PLATFORMS.md"]
        pages += sorted(
            path
            for path in (ROOT / "docs").rglob("*.md")
            if "node_modules" not in path.parts
            and path.name not in {"auro" + "ra_language_proposal.md", "ml_systems_support_plan.md"}
        )
        pages += sorted((ROOT / "tools").glob("*/README.md"))
        pages += sorted((ROOT / "crates").glob("*/README.md"))
        pages += sorted((ROOT / "examples").rglob("*.md"))
        for stale in stale_minors:
            # A bare minor version such as "0.3" frames the current release.
            # Patch versions and series promises such as "0.3.x" are history.
            # Code is skipped, because a literal such as `0.5` is a number.
            pattern = re.compile(rf"(?<![\w.]){re.escape(stale)}(?![\w.])")
            for page in pages:
                in_fence = False
                for number, line in enumerate(page.read_text().splitlines(), 1):
                    if line.lstrip().startswith("```"):
                        in_fence = not in_fence
                        continue
                    if in_fence:
                        continue
                    prose = re.sub(r"`[^`]*`", "", line)
                    with self.subTest(page=str(page.relative_to(ROOT)), line=number):
                        self.assertIsNone(pattern.search(prose), line)

    def test_scheduled_safety_jobs_pin_the_instrumented_toolchain_and_leaks(self) -> None:
        workflow = (ROOT / ".github/workflows/safety.yml").read_text()
        tsan = (ROOT / "scripts/sanitizer-scheduler-tsan.sh").read_text()
        asan = (ROOT / "scripts/sanitizer-native-runtime.sh").read_text()
        native_runtime = (
            ROOT / "crates/aura-runtime/src/native_runtime.rs"
        ).read_text()
        native_runtime_exports = (ROOT / "crates/aura-compiler/src/lib.rs").read_text()
        ffi_tests = (
            ROOT / "crates/aura-compiler/tests/native_runtime_ffi.rs"
        ).read_text()

        native_runtime_tests = (
            ROOT / "crates/aura-runtime/src/native_runtime_tests.rs"
        ).read_text()

        self.assertIn("RUSTUP_TOOLCHAIN: nightly-2026-07-01", workflow)
        self.assertEqual(
            workflow.count("cargo +nightly-2026-07-01 fuzz run"),
            2,
        )
        self.assertEqual(
            workflow.count("--target x86_64-unknown-linux-gnu"),
            2,
        )
        self.assertIn("CARGO_TARGET_", tsan)
        self.assertNotIn("export RUSTFLAGS=", tsan)
        self.assertNotIn("--test cli", tsan)
        self.assertIn("CARGO_TARGET_", asan)
        self.assertNotIn("export RUSTFLAGS=", asan)
        self.assertIn('ASAN_OPTIONS="$asan_options" cargo', asan)
        self.assertNotIn('"$aura_bin" build', asan)
        self.assertIn("DIRECT_VALUE_LIVE_COUNT", native_runtime)
        self.assertIn("DIRECT_VALUE_LIVE_COUNT", native_runtime_exports)
        self.assertNotIn("aura_direct_coverage_live_value_count", native_runtime_exports)
        test_count = ffi_tests.count("#[test]")
        self.assertGreaterEqual(test_count, 6)
        self.assertEqual(
            ffi_tests.count("let _runtime_guard = direct_runtime_ffi_test_guard();"),
            test_count,
        )
        self.assertEqual(
            ffi_tests.count("direct_runtime_ffi_test_guard()"),
            test_count + 1,
        )
        self.assertIn(
            "fn every_direct_task_start_test_holds_claim_flag_test_guard()",
            native_runtime_tests,
        )

    def test_ci_and_repo_hygiene_gates_stay_wired_and_non_interactive(self) -> None:
        gitignore_lines = [
            line.strip()
            for line in (ROOT / ".gitignore").read_text().splitlines()
            if line.strip() and not line.lstrip().startswith("#")
        ]
        self.assertEqual(gitignore_lines.count(".DS_Store"), 1)
        for pattern in ("*.swp", "*.swo", "*~"):
            self.assertIn(pattern, gitignore_lines)

        package_manifest = json.loads((ROOT / "package.json").read_text())
        scripts = package_manifest["scripts"]
        self.assertIn("--all-targets", scripts["check:clippy"])
        self.assertIn("scripts/test_release_metadata.py", scripts["test:release-metadata"])
        self.assertIn("scripts/test_generate_llms.py", scripts["test:release-metadata"])
        self.assertEqual(
            scripts["ci"], "npm run ci:gate && npm run coverage:compiler:check"
        )
        self.assertIn("npm run test:release-metadata", scripts["ci:gate"])
        self.assertIn("npm run docs:llms:check", scripts["ci:gate"])
        self.assertNotIn("coverage:compiler", scripts["ci:gate"])
        ci_workflow = (ROOT / ".github/workflows/ci.yml").read_text()
        self.assertIn("run: npm run ci:gate", ci_workflow)
        self.assertIn("run: bash scripts/coverage-compiler.sh --check", ci_workflow)

        docs_workflow = (ROOT / ".github/workflows/docs.yml").read_text()
        self.assertEqual(docs_workflow.count("scripts/generate_llms.py"), 2)
        self.assertIn("npm run docs:llms:check", docs_workflow)

        vitepress_config = (ROOT / "docs/.vitepress/config.mts").read_text()
        self.assertIn("ebnf: 'txt'", vitepress_config)

        install_llvm = (ROOT / "scripts/install-llvm.sh").read_text()
        self.assertIn(
            "HOMEBREW_NO_AUTO_UPDATE=1 brew install llvm@22 </dev/null",
            install_llvm,
        )

        workspace_lock = (ROOT / "examples/packages/workspace/Aura.lock").read_text()
        self.assertIn('name = "app"', workspace_lock)

    def test_scheduler_stress_filters_resolve_and_fit_the_hosted_budget(self) -> None:
        workflow = (ROOT / ".github/workflows/safety.yml").read_text()
        stress = (ROOT / "scripts/stress-scheduler.sh").read_text()
        cli_tests = (ROOT / "crates/aura/tests/cli.rs").read_text()

        configured = re.findall(r'^  "([a-z0-9_]+)"$', stress, re.MULTILINE)
        self.assertEqual(
            configured,
            [
                "queue_consumers_share_work_fairly_on_one_worker",
                "cancelled_sleeping_children_resume_and_can_observe_cancellation",
                "scheduler_mixed_wakeups_complete_in_mir_and_direct_backends",
            ],
        )
        for test_name in configured:
            with self.subTest(test_name=test_name):
                self.assertIn(f"fn {test_name}()", cli_tests)

        self.assertIn("timeout-minutes: 45", workflow)
        self.assertIn("AURA_STRESS_RUNS=10 scripts/stress-scheduler.sh", workflow)
        self.assertNotIn("AURA_STRESS_RUNS=50 scripts/stress-scheduler.sh", workflow)

    def test_all_lockfiles_are_audited_and_ci_builds_stay_locked(self) -> None:
        package_manifest = json.loads((ROOT / "package.json").read_text())
        check_audit = package_manifest["scripts"]["check:audit"]
        for lockfile in (
            "Cargo.lock",
            "fuzz/Cargo.lock",
            "benchmarks/rust_baselines/Cargo.lock",
            "benchmarks/numbers/Cargo.lock",
            "benchmarks/image_codec/rust/Cargo.lock",
        ):
            self.assertIn(f"-f {lockfile}", check_audit)

        fuzz_lock = (ROOT / "fuzz/Cargo.lock").read_text()
        self.assertNotIn('name = "url"\nversion = "2.5.8"', fuzz_lock)

        docs_workflow = (ROOT / ".github/workflows/docs.yml").read_text()
        self.assertIn("cargo build --locked -p aura", docs_workflow)
        safety_workflow = (ROOT / ".github/workflows/safety.yml").read_text()
        self.assertIn("cargo bench --locked -p aura-compiler", safety_workflow)

    def test_npm_overrides_use_canonical_packages(self) -> None:
        package_manifest = json.loads((ROOT / "package.json").read_text())
        for name, spec in package_manifest.get("overrides", {}).items():
            self.assertFalse(
                str(spec).startswith("npm:"),
                f"override for {name} uses non-canonical alias {spec!r}",
            )
        lockfile = json.loads((ROOT / "package-lock.json").read_text())
        picomatch = lockfile["packages"].get("node_modules/picomatch", {})
        self.assertNotIn("name", picomatch)

    def test_install_docs_enforce_https_tls12(self) -> None:
        for path in sorted((ROOT / "docs/install").glob("*.md")):
            text = path.read_text(encoding="utf-8")
            for line in text.splitlines():
                if "curl " in line and "https://" in line:
                    self.assertIn(
                        "--proto '=https' --tlsv1.2",
                        line,
                        f"{path.relative_to(ROOT)} missing TLS 1.2 flags: {line}",
                    )


if __name__ == "__main__":
    unittest.main()
