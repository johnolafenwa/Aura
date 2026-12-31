#!/usr/bin/env python3
"""Regression tests for release workflow and packaged-CLI safety contracts."""

from __future__ import annotations

import hashlib
import json
import os
from pathlib import Path
import platform
import re
import runpy
import shutil
import signal
import subprocess
import tarfile
import tempfile
import textwrap
import time
import unittest


REPO_ROOT = Path(__file__).resolve().parents[1]
CI_WORKFLOW = REPO_ROOT / ".github" / "workflows" / "ci.yml"
DOCS_WORKFLOW = REPO_ROOT / ".github" / "workflows" / "docs.yml"
RELEASE_WORKFLOW = REPO_ROOT / ".github" / "workflows" / "release.yml"
PACKAGE_SCRIPT = REPO_ROOT / "scripts" / "package-cli.sh"
LINK_ARG_WRITER = REPO_ROOT / "scripts" / "write-native-link-args.py"
SMOKE_SCRIPT = REPO_ROOT / "scripts" / "smoke-cli-archive.sh"
WINDOWS_PACKAGE_SCRIPT = REPO_ROOT / "scripts" / "package-cli-windows.sh"
WINDOWS_SMOKE_SCRIPT = REPO_ROOT / "scripts" / "smoke-cli-archive-windows.sh"
WINDOWS_INSTALL_SCRIPT = REPO_ROOT / "docs" / "public" / "install.ps1"
AURA_COMPILER_BUILD = REPO_ROOT / "crates" / "aura-compiler" / "build.rs"
INSTALL_SCRIPT = REPO_ROOT / "docs" / "public" / "install.sh"
LANDING_INSTALL_COMPONENT = (
    REPO_ROOT / "docs" / ".vitepress" / "theme" / "HomeInstall.vue"
)
SUPPORTED_PLATFORMS = REPO_ROOT / "SUPPORTED_PLATFORMS.md"


RETRY_STDOUT = """\
recover request 1
recover retry 4ms
recover request 2
recover result 200
rate request 1
rate retry 6ms
rate request 2
rate result 429
exhaust request 1
exhaust retry 3ms
exhaust request 2
exhaust retry 5ms
exhaust request 3
exhaust result 503
requests 7
"""


class HostedWorkflowHardeningTests(unittest.TestCase):
    def test_full_ci_skips_documentation_and_passive_repository_metadata(self) -> None:
        workflow = CI_WORKFLOW.read_text(encoding="utf-8")
        trigger = workflow.split("\nenv:\n", 1)[0]

        self.assertIn("  push:\n    branches: [main, codex/integration-0.18]\n", trigger)
        self.assertEqual(trigger.count("    paths-ignore:\n"), 2)
        for path in (
            "'**/*.md'",
            "'docs/**'",
            "'work/**'",
            "'LICENSE'",
            "'.gitignore'",
            "'.gitattributes'",
            "'.editorconfig'",
            "'.github/ISSUE_TEMPLATE/**'",
            "'.github/PULL_REQUEST_TEMPLATE*'",
            "'.github/CODEOWNERS'",
        ):
            with self.subTest(path=path):
                self.assertEqual(trigger.count(f"      - {path}\n"), 2)

    def test_verify_keeps_both_workspace_build_profiles_within_runner_storage(self) -> None:
        workflow = CI_WORKFLOW.read_text(encoding="utf-8")
        verify = workflow[workflow.index("  verify:\n"):workflow.index("  platform-tests:\n")]
        self.assertIn("CARGO_PROFILE_DEV_DEBUG: 0", verify)
        self.assertIn("CARGO_PROFILE_TEST_DEBUG: 0", verify)
        self.assertIn("CARGO_INCREMENTAL: 0", verify)
        self.assertIn("run: npm run ci", verify)

    def test_every_workflow_declares_a_read_only_default_token(self) -> None:
        for workflow_path in sorted((REPO_ROOT / ".github" / "workflows").glob("*.yml")):
            workflow = workflow_path.read_text(encoding="utf-8")
            with self.subTest(workflow=workflow_path.name):
                self.assertRegex(workflow, r"(?m)^permissions:\n  contents: read\n")

    def test_extension_packaging_pins_the_vsce_version(self) -> None:
        manifest = json.loads(
            (REPO_ROOT / "tools" / "vscode-aura" / "package.json").read_text(encoding="utf-8")
        )
        self.assertNotIn("npx", manifest["scripts"]["package:vsix"])
        self.assertIn("packaging/vscode/node_modules/@vscode/vsce/vsce", manifest["scripts"]["package:vsix"])
        tools_manifest = json.loads(
            (REPO_ROOT / "packaging" / "vscode" / "package.json").read_text(encoding="utf-8")
        )
        self.assertEqual(tools_manifest["devDependencies"]["@vscode/vsce"], "4.1.1")
        self.assertEqual(tools_manifest["devDependencies"]["ovsx"], "1.2.0")
        tools_lock = json.loads(
            (REPO_ROOT / "packaging" / "vscode" / "package-lock.json").read_text(encoding="utf-8")
        )
        self.assertEqual(tools_lock["packages"]["node_modules/@vscode/vsce"]["version"], "4.1.1")
        self.assertEqual(tools_lock["packages"]["node_modules/ovsx"]["version"], "1.2.0")

    def test_cargo_color_is_disabled_at_workflow_scope(self) -> None:
        for workflow_path in (CI_WORKFLOW, RELEASE_WORKFLOW):
            with self.subTest(workflow=workflow_path.name):
                workflow = workflow_path.read_text(encoding="utf-8")
                workflow_scope = workflow.split("\njobs:\n", 1)[0]
                self.assertIn("\nenv:\n  CARGO_TERM_COLOR: never\n", workflow_scope)

    def test_hosted_timing_policy_keeps_the_rust_suite_parallel(self) -> None:
        workflow = CI_WORKFLOW.read_text(encoding="utf-8")
        self.assertNotIn("RUST_TEST_THREADS", workflow)
        compiler = (REPO_ROOT / "crates" / "aura-compiler" / "src" / "lib.rs").read_text(
            encoding="utf-8"
        )
        self.assertIn('var_os("GITHUB_ACTIONS")', compiler)

    def test_ci_timeout_covers_the_complete_standard_runner_gate(self) -> None:
        workflow = CI_WORKFLOW.read_text(encoding="utf-8")
        verify_header = workflow.split("jobs:\n  verify:\n", 1)[1].split(
            "\n    steps:\n", 1
        )[0]
        self.assertIn("\n    timeout-minutes: 360\n", verify_header)

    def test_ci_checkout_includes_head_parent_for_commit_hygiene(self) -> None:
        workflow = CI_WORKFLOW.read_text(encoding="utf-8")
        checkout_step = workflow.split("      - name: Checkout\n", 1)[1].split(
            "\n\n      - name:", 1
        )[0]
        self.assertIn("        with:\n          fetch-depth: 2", checkout_step)

    def test_ci_installs_reference_search_tool_on_every_hosted_os(self) -> None:
        workflow = CI_WORKFLOW.read_text(encoding="utf-8")
        self.assertIn(
            "      - name: Install ripgrep\n"
            "        uses: taiki-e/install-action@c7eb1735f09259a5035e8e5d44b1406b1cddc0fb # v2\n"
            "        with:\n"
            "          tool: ripgrep@14.1.1\n",
            workflow,
        )

    def test_every_workflow_that_builds_the_compiler_installs_pinned_llvm(self) -> None:
        workflow = CI_WORKFLOW.read_text(encoding="utf-8")
        self.assertIn(
            "      - name: Install LLVM\n"
            "        run: bash scripts/install-llvm.sh\n",
            workflow,
        )
        self.assertIn("path: ~/.cache/aura/llvm/22.1.2", workflow)
        docs = DOCS_WORKFLOW.read_text(encoding="utf-8")
        examples = docs[docs.index("\n  examples:\n"):docs.index("\n  deploy:\n")]
        self.assertLess(
            examples.index("run: bash scripts/install-llvm.sh"),
            examples.index("run: cargo build --locked -p aura"),
        )
        safety = (REPO_ROOT / ".github" / "workflows" / "safety.yml").read_text(
            encoding="utf-8"
        )
        parts = re.split(r"^  ([a-z-]+):\n", safety.split("\njobs:\n", 1)[1], flags=re.MULTILINE)
        jobs = dict(zip(parts[1::2], parts[2::2]))
        for job in ("fuzz", "native-runtime-asan", "scheduler-stress-and-benchmark"):
            self.assertIn("run: bash scripts/install-llvm.sh", jobs[job], job)
        self.assertNotIn("install-llvm", jobs["scheduler-tsan"], "the runtime alone needs no LLVM")
        installer = (REPO_ROOT / "scripts" / "install-llvm.sh").read_text(
            encoding="utf-8"
        )
        pins = re.findall(r"^    sha256=([0-9a-f]{64})$", installer, re.MULTILINE)
        self.assertEqual(len(pins), 3, "the Linux x86-64, Linux arm64 and Windows archives are pinned")
        self.assertIn("brew install llvm@22", installer)
        self.assertLess(
            installer.index('if [ "$actual" != "$sha256" ]'),
            installer.index("tar -xJf"),
            "the checksum is checked before anything is extracted",
        )

    def test_llvm_is_the_only_code_generator_the_gates_build(self) -> None:
        scripts = json.loads((REPO_ROOT / "package.json").read_text(encoding="utf-8"))[
            "scripts"
        ]
        for name, command in scripts.items():
            self.assertNotIn("--features llvm", command, name)
            self.assertNotIn("AURA_NATIVE_CODEGEN", command, name)
        for workflow in (CI_WORKFLOW, DOCS_WORKFLOW, RELEASE_WORKFLOW):
            text = workflow.read_text(encoding="utf-8")
            self.assertNotIn("AURA_NATIVE_CODEGEN", text, workflow.name)
            self.assertNotIn("--features", text, workflow.name)
        job = CI_WORKFLOW.read_text(encoding="utf-8")
        job = job[job.index("  native-binaries:\n"):]
        self.assertIn("run: bash scripts/install-llvm.sh\n", job)
        self.assertIn("cargo build --release --locked -p aura -p aura-runtime\n", job)
        self.assertEqual(job.count("run: python3 scripts/check-native-binaries.py\n"), 1)

    def test_release_cli_links_llvm_and_checks_the_libraries_it_loads(self) -> None:
        workflow = RELEASE_WORKFLOW.read_text(encoding="utf-8")
        job = workflow[workflow.index("  cli:\n"):workflow.index("  tools:\n")]
        for runner in (
            "os: ubuntu-24.04\n",
            "os: ubuntu-24.04-arm\n",
            "os: macos-15-intel\n",
            "os: macos-15\n",
        ):
            self.assertIn(runner, job)
        self.assertIn("        run: bash scripts/install-llvm.sh\n", job)
        self.assertNotIn("actions/cache", job, "a release links no cached LLVM")
        self.assertLess(
            job.index("run: bash scripts/install-llvm.sh"),
            job.index("run: cargo build -p aura --release --locked"),
        )
        self.assertLess(
            job.index("run: python3 scripts/check-aura-libraries.py target/release/aura"),
            job.index("run: scripts/package-cli.sh"),
            "the libraries are checked before the archive is packaged",
        )
        ci = CI_WORKFLOW.read_text(encoding="utf-8")
        native = ci[ci.index("  native-binaries:\n"):]
        self.assertIn("run: python3 scripts/check-aura-libraries.py target/release/aura\n", native)

    def test_macos_llvm_install_links_static_zstd_and_needs_a_bottle(self) -> None:
        installer = (REPO_ROOT / "scripts" / "install-llvm.sh").read_text(encoding="utf-8")
        self.assertIn("  Darwin-arm64 | Darwin-x86_64)\n", installer)
        darwin = installer[installer.index("  Darwin-arm64 | Darwin-x86_64)"):]
        self.assertLess(darwin.index("check_bottle"), darwin.index("brew install llvm@22"))
        self.assertIn('ln -sf "$zstd_static" "$static_dir/libzstd.a"', darwin)
        self.assertIn(
            'echo "LLVM_SYS_SYSTEM_LIBRARY_DIRS=${static_dir}" >> "$GITHUB_ENV"', darwin
        )

    def test_raylib_installer_pins_source_archive_and_avoids_root_install(self) -> None:
        installer = (REPO_ROOT / "scripts" / "install-raylib.sh").read_text(encoding="utf-8")
        self.assertNotIn("git clone", installer)
        self.assertNotIn("sudo cmake --install", installer)
        self.assertNotIn("sudo ldconfig", installer)
        self.assertRegex(installer, r"(?m)^commit=[0-9a-f]{40}$")
        self.assertRegex(installer, r"(?m)^sha256=[0-9a-f]{64}$")
        self.assertIn("--proto '=https' --tlsv1.2", installer)
        self.assertLess(
            installer.index('if [ "$actual" != "$sha256" ]'),
            installer.index("tar -xzf"),
            "the checksum is checked before anything is extracted",
        )
        self.assertIn('-DCMAKE_INSTALL_PREFIX="$prefix"', installer)
        self.assertIn('echo "LIBRARY_PATH=', installer)
        self.assertIn('echo "LD_LIBRARY_PATH=', installer)
        for formula in ("raylib", "sdl2", "glfw"):
            with self.subTest(formula=formula):
                self.assertIn(
                    f"HOMEBREW_NO_AUTO_UPDATE=1 brew install {formula} </dev/null",
                    installer,
                )

    def test_z3_installer_pins_wheel_hashes_and_requires_binary_wheels(self) -> None:
        installer = (REPO_ROOT / "scripts" / "install-z3.sh").read_text(encoding="utf-8")
        requirements_path = REPO_ROOT / "scripts" / "z3-requirements.txt"
        self.assertTrue(requirements_path.is_file(), "scripts/z3-requirements.txt must exist")
        requirements = requirements_path.read_text(encoding="utf-8")
        self.assertIn("z3-solver==5.3.3.0", requirements)
        hashes = re.findall(r"--hash=sha256:([0-9a-f]{64})", requirements)
        self.assertGreaterEqual(len(hashes), 6, "all supported platform wheels must be hash-pinned")
        self.assertEqual(installer.count("--only-binary=:all: --require-hashes -r"), 2)
        self.assertNotIn('"z3-solver==$version"', installer)

    def test_linux_coverage_tests_export_process_ffi_symbols(self) -> None:
        self.assertTrue(AURA_COMPILER_BUILD.is_file())
        build_script = AURA_COMPILER_BUILD.read_text(encoding="utf-8")
        self.assertIn('target_os == "linux"', build_script)
        self.assertIn(
            'cargo::rustc-link-arg-tests=-Wl,--export-dynamic', build_script
        )

    def test_docs_use_node24_deploy_pages_release(self) -> None:
        workflow = DOCS_WORKFLOW.read_text(encoding="utf-8")
        self.assertIn(
            "actions/deploy-pages@cd2ce8fcbc39b97be8ca5fce6e763baed58fa128 # v5.0.0",
            workflow,
        )

    def test_docs_deploy_waits_for_the_example_check(self) -> None:
        workflow = DOCS_WORKFLOW.read_text(encoding="utf-8")
        deploy = workflow.split("\n  deploy:\n", 1)[1]
        needs = re.search(r"^    needs: (.+)$", deploy, re.MULTILINE)
        self.assertIsNotNone(needs)
        self.assertEqual(needs.group(1), "[build, apt, examples]")


class LandingAndInstallerTests(unittest.TestCase):
    def test_installer_is_posix_and_verifies_release_checksum(self) -> None:
        installer = INSTALL_SCRIPT.read_text(encoding="utf-8")
        self.assertEqual(installer.splitlines()[0], "#!/bin/sh")
        self.assertIn("v0.19.0-preview", installer)
        self.assertIn("SHA256SUMS", installer)
        self.assertIn("sha256sum", installer)
        self.assertIn("shasum -a 256", installer)
        self.assertIn("AURA_INSTALL_PREFIX", installer)
        self.assertIn("AURA_INSTALL_BASE_URL", installer)
        self.assertNotIn("sudo", installer)
        dash = shutil.which("dash")
        if dash is not None:
            result = subprocess.run(
                [dash, "-n", str(INSTALL_SCRIPT)],
                text=True,
                stdout=subprocess.PIPE,
                stderr=subprocess.PIPE,
                timeout=10,
                check=False,
            )
            self.assertEqual(result.returncode, 0, result.stderr)

    def test_installer_does_nothing_when_a_piped_download_is_truncated(self) -> None:
        installer = INSTALL_SCRIPT.read_text(encoding="utf-8")
        lines = installer.rstrip("\n").splitlines()
        # `curl ... | sh` runs whatever arrived. Defining everything in a
        # function and calling it on the last line means a cut-off download
        # defines code but never runs it.
        self.assertEqual(lines[-1], 'main "$@"')
        with tempfile.TemporaryDirectory(prefix="aura-install-truncated-") as temp:
            root = Path(temp)
            prefix = root / "prefix"
            for cut in range(1, len(lines)):
                truncated = "\n".join(lines[:cut]) + "\n"
                result = subprocess.run(
                    ["sh"],
                    input=truncated,
                    cwd=root,
                    env={
                        **os.environ,
                        "AURA_INSTALL_BASE_URL": (root / "missing").as_uri(),
                        "AURA_INSTALL_PREFIX": str(prefix),
                    },
                    text=True,
                    stdout=subprocess.PIPE,
                    stderr=subprocess.PIPE,
                    timeout=10,
                    check=False,
                )
                self.assertEqual(result.stdout, "", f"line {cut} ran: {result.stdout}")
                self.assertFalse(prefix.exists(), f"truncation after line {cut} installed files")

    def test_installer_places_binary_and_native_runtime_under_prefix(self) -> None:
        system = platform.system()
        machine = platform.machine().lower()
        if system == "Darwin" and machine in {"arm64", "aarch64"}:
            target = "aarch64-apple-darwin"
        elif system == "Darwin" and machine == "x86_64":
            target = "x86_64-apple-darwin"
        elif system == "Linux" and machine in {"x86_64", "amd64"}:
            target = "x86_64-unknown-linux-gnu"
        elif system == "Linux" and machine in {"aarch64", "arm64"}:
            target = "aarch64-unknown-linux-gnu"
        else:
            self.skipTest(f"installer has no release archive for {system} {machine}")

        with tempfile.TemporaryDirectory(prefix="aura-install-test-") as temp:
            root = Path(temp)
            release = root / "release"
            release.mkdir()
            archive_name = f"aura-v0.19.0-preview-{target}"
            archive_root = root / archive_name
            (archive_root / "bin").mkdir(parents=True)
            (archive_root / "lib" / "aura").mkdir(parents=True)
            (archive_root / "examples").mkdir(parents=True)
            binary = archive_root / "bin" / "aura"
            binary.write_text("#!/bin/sh\necho aura-installer-test\n", encoding="utf-8")
            binary.chmod(0o755)
            solver = archive_root / "bin" / "solver"
            solver.mkdir()
            shutil.copy(binary, solver / "z3")
            (solver / "THIRD-PARTY-NOTICES.txt").write_text("license")
            (archive_root / "lib" / "aura" / "libaura_runtime.a").write_bytes(
                b"runtime"
            )
            (archive_root / "lib" / "aura" / "native-link-args.json").write_text(
                "[]\n", encoding="utf-8"
            )
            (archive_root / "examples" / "hello.au").write_text(
                'print("hello")\n', encoding="utf-8"
            )
            (archive_root / "README.md").write_text("Aura\n", encoding="utf-8")
            (archive_root / "LICENSE").write_text("MIT\n", encoding="utf-8")

            archive = release / f"{archive_name}.tar.gz"
            with tarfile.open(archive, "w:gz") as handle:
                handle.add(archive_root, arcname=archive_name)
            digest = hashlib.sha256(archive.read_bytes()).hexdigest()
            (release / "SHA256SUMS").write_text(
                f"{digest}  {archive.name}\n", encoding="utf-8"
            )

            prefix = root / "prefix"
            # An upgrade must not leave an earlier release's runtime archive.
            stale_runtime = prefix / "lib" / "aura" / "libaura_compiler.a"
            stale_runtime.parent.mkdir(parents=True)
            stale_runtime.write_bytes(b"stale")
            result = subprocess.run(
                ["sh", str(INSTALL_SCRIPT)],
                cwd=root,
                env={
                    **os.environ,
                    "AURA_INSTALL_BASE_URL": release.as_uri(),
                    "AURA_INSTALL_PREFIX": str(prefix),
                },
                text=True,
                stdout=subprocess.PIPE,
                stderr=subprocess.PIPE,
                timeout=30,
                check=False,
            )
            self.assertEqual(result.returncode, 0, result.stderr)
            installed = prefix / "bin" / "aura"
            self.assertEqual((installed.parent / "solver" / "z3").read_bytes(), binary.read_bytes())
            self.assertTrue(installed.is_file())
            self.assertTrue(os.access(installed, os.X_OK))
            self.assertEqual(
                subprocess.run(
                    [str(installed)],
                    text=True,
                    stdout=subprocess.PIPE,
                    check=True,
                ).stdout,
                "aura-installer-test\n",
            )
            self.assertEqual(
                (prefix / "lib" / "aura" / "libaura_runtime.a").read_bytes(),
                b"runtime",
            )
            self.assertTrue((prefix / "share" / "aura" / "examples" / "hello.au").is_file())
            self.assertFalse(stale_runtime.exists())

    def test_installer_rejects_non_https_remote_base_urls(self) -> None:
        with tempfile.TemporaryDirectory(prefix="aura-install-insecure-") as temp:
            root = Path(temp)
            prefix = root / "prefix"
            for bad_url in [
                "http://127.0.0.1:9/release",
                "-K/tmp/curlrc",
            ]:
                result = subprocess.run(
                    ["sh", str(INSTALL_SCRIPT)],
                    cwd=root,
                    env={
                        **os.environ,
                        "AURA_INSTALL_BASE_URL": bad_url,
                        "AURA_INSTALL_PREFIX": str(prefix),
                    },
                    text=True,
                    stdout=subprocess.PIPE,
                    stderr=subprocess.PIPE,
                    timeout=10,
                    check=False,
                )
                self.assertNotEqual(result.returncode, 0)
                self.assertIn("https://", result.stderr)
                self.assertFalse(prefix.exists())

    def test_installer_rejects_unsafe_tar_members_and_protects_prefix_symlinks(self) -> None:
        system = platform.system()
        machine = platform.machine().lower()
        if system == "Darwin" and machine in {"arm64", "aarch64"}:
            target = "aarch64-apple-darwin"
        elif system == "Darwin" and machine == "x86_64":
            target = "x86_64-apple-darwin"
        elif system == "Linux" and machine in {"x86_64", "amd64"}:
            target = "x86_64-unknown-linux-gnu"
        elif system == "Linux" and machine in {"aarch64", "arm64"}:
            target = "aarch64-unknown-linux-gnu"
        else:
            self.skipTest(f"installer has no release archive for {system} {machine}")

        archive_name = f"aura-v0.19.0-preview-{target}"

        def build_base_tree(root: Path) -> Path:
            tree = root / archive_name
            (tree / "bin").mkdir(parents=True)
            (tree / "lib" / "aura").mkdir(parents=True)
            binary = tree / "bin" / "aura"
            binary.write_text("#!/bin/sh\necho aura-test\n", encoding="utf-8")
            binary.chmod(0o755)
            (tree / "lib" / "aura" / "libaura_runtime.a").write_bytes(b"runtime")
            (tree / "lib" / "aura" / "native-link-args.json").write_text("[]\n", encoding="utf-8")
            (tree / "README.md").write_text("Aura\n", encoding="utf-8")
            return tree

        def run_with_tar(root: Path, tar_path: Path, prefix: Path) -> subprocess.CompletedProcess:
            digest = hashlib.sha256(tar_path.read_bytes()).hexdigest()
            (tar_path.parent / "SHA256SUMS").write_text(
                f"{digest}  {tar_path.name}\n", encoding="utf-8"
            )
            return subprocess.run(
                ["sh", str(INSTALL_SCRIPT)],
                cwd=root,
                env={
                    **os.environ,
                    "AURA_INSTALL_BASE_URL": tar_path.parent.as_uri(),
                    "AURA_INSTALL_PREFIX": str(prefix),
                },
                text=True,
                stdout=subprocess.PIPE,
                stderr=subprocess.PIPE,
                timeout=30,
                check=False,
            )

        # Case 1: top-level SHA256SUMS outside archive_root must be rejected.
        with tempfile.TemporaryDirectory(prefix="aura-install-sha-entry-") as temp:
            root = Path(temp)
            release = root / "release"
            release.mkdir()
            tree = build_base_tree(root)
            extra = root / "SHA256SUMS"
            extra.write_text("override\n", encoding="utf-8")
            archive = release / f"{archive_name}.tar.gz"
            with tarfile.open(archive, "w:gz") as handle:
                handle.add(tree, arcname=archive_name)
                handle.add(extra, arcname="SHA256SUMS")
            prefix = root / "prefix"
            result = run_with_tar(root, archive, prefix)
            self.assertNotEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertFalse(prefix.exists())

        # Case 2: symlink member inside archive_root must be rejected.
        with tempfile.TemporaryDirectory(prefix="aura-install-symlink-entry-") as temp:
            root = Path(temp)
            release = root / "release"
            release.mkdir()
            tree = build_base_tree(root)
            archive = release / f"{archive_name}.tar.gz"
            with tarfile.open(archive, "w:gz") as handle:
                handle.add(tree, arcname=archive_name)
                sym = tarfile.TarInfo(f"{archive_name}/lib/aura/link")
                sym.type = tarfile.SYMTYPE
                sym.linkname = "/etc/passwd"
                handle.addfile(sym)
            prefix = root / "prefix"
            result = run_with_tar(root, archive, prefix)
            self.assertNotEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertFalse(prefix.exists())

        # Case 3: parent-traversal member must be rejected.
        with tempfile.TemporaryDirectory(prefix="aura-install-dotdot-entry-") as temp:
            root = Path(temp)
            release = root / "release"
            release.mkdir()
            tree = build_base_tree(root)
            archive = release / f"{archive_name}.tar.gz"
            with tarfile.open(archive, "w:gz") as handle:
                handle.add(tree, arcname=archive_name)
                bad = tarfile.TarInfo(f"{archive_name}/../outside.txt")
                payload = b"outside"
                bad.size = len(payload)
                import io
                handle.addfile(bad, io.BytesIO(payload))
            prefix = root / "prefix"
            result = run_with_tar(root, archive, prefix)
            self.assertNotEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertFalse(prefix.exists())

        # Case 4: pre-existing destination symlinks under prefix must be unlinked, not followed.
        with tempfile.TemporaryDirectory(prefix="aura-install-dest-sym-") as temp:
            root = Path(temp)
            release = root / "release"
            release.mkdir()
            tree = build_base_tree(root)
            archive = release / f"{archive_name}.tar.gz"
            with tarfile.open(archive, "w:gz") as handle:
                handle.add(tree, arcname=archive_name)
            canary_runtime = root / "canary-runtime"
            canary_readme = root / "canary-readme"
            canary_runtime.write_bytes(b"untouched-runtime")
            canary_readme.write_bytes(b"untouched-readme")
            prefix = root / "prefix"
            (prefix / "lib" / "aura").mkdir(parents=True)
            (prefix / "share" / "aura").mkdir(parents=True)
            (prefix / "lib" / "aura" / "libaura_runtime.a").symlink_to(canary_runtime)
            (prefix / "share" / "aura" / "README.md").symlink_to(canary_readme)
            result = run_with_tar(root, archive, prefix)
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertEqual(canary_runtime.read_bytes(), b"untouched-runtime")
            self.assertEqual(canary_readme.read_bytes(), b"untouched-readme")
            self.assertFalse((prefix / "lib" / "aura" / "libaura_runtime.a").is_symlink())
            self.assertFalse((prefix / "share" / "aura" / "README.md").is_symlink())

        # Case 5: wildcard --target must not expand against working directory
        # files. The installer accepts --target on Linux only.
        if platform.system() != "Linux":
            return
        with tempfile.TemporaryDirectory(prefix="aura-install-glob-") as temp:
            root = Path(temp)
            release = root / "release"
            release.mkdir()
            tree = build_base_tree(root)
            archive = release / f"{archive_name}.tar.gz"
            with tarfile.open(archive, "w:gz") as handle:
                handle.add(tree, arcname=archive_name)
            digest = hashlib.sha256(archive.read_bytes()).hexdigest()
            (release / "SHA256SUMS").write_text(
                f"{digest}  {archive.name}\n", encoding="utf-8"
            )
            (root / "sentinel-file-name").write_text("x", encoding="utf-8")
            result = subprocess.run(
                ["sh", str(INSTALL_SCRIPT), "--target", "*"],
                cwd=root,
                env={
                    **os.environ,
                    "AURA_INSTALL_BASE_URL": release.as_uri(),
                    "AURA_INSTALL_PREFIX": str(root / "prefix"),
                },
                text=True,
                stdout=subprocess.PIPE,
                stderr=subprocess.PIPE,
                timeout=30,
                check=False,
            )
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("'*'", result.stderr)
            self.assertNotIn("sentinel-file-name", result.stderr)



class ReleaseWorkflowTests(unittest.TestCase):
    def setUp(self) -> None:
        self.workflow = RELEASE_WORKFLOW.read_text(encoding="utf-8")

    def test_manual_dispatch_is_build_only_by_default(self) -> None:
        self.assertIn("source_ref:", self.workflow)
        self.assertIn("release_tag:", self.workflow)
        dispatch_inputs = self.workflow.split("  workflow_dispatch:\n", 1)[1].split(
            "\npermissions:\n", 1
        )[0]
        self.assertIn(
            "      source_ref:\n"
            "        description: 'Optional commit, branch, or tag to build; defaults to release_tag'\n"
            "        required: false\n"
            "        default: ''\n"
            "        type: string",
            dispatch_inputs,
        )
        self.assertIn(
            "      publish:\n"
            "        description: 'Publish a GitHub Release after all artifacts pass (manual opt-in)'\n"
            "        required: true\n"
            "        default: false\n"
            "        type: boolean",
            dispatch_inputs,
        )
        self.assertIn(
            "if: ${{ github.event_name == 'push' || inputs.publish }}",
            self.workflow,
        )
        self.assertIn(
            "      publish_extension:\n"
            "        description: 'Publish the VSIX to configured extension marketplaces'\n"
            "        required: true\n"
            "        default: false\n"
            "        type: boolean",
            dispatch_inputs,
        )

    def test_extension_publish_job_supports_tag_dispatch_and_secretless_skips(self) -> None:
        self.assertIn("publish-extension:\n", self.workflow)
        self.assertIn("name: Publish VS Code extension", self.workflow)
        self.assertIn("name: Download VS Code extension", self.workflow)
        self.assertIn("name: Download VSIX from existing GitHub Release", self.workflow)
        self.assertIn("name: Confirm existing GitHub Release", self.workflow)
        publish_job = self.workflow[self.workflow.index("  publish-extension:\n"):]
        job_env = publish_job[publish_job.index("    env:\n"):publish_job.index("    steps:\n")]
        # Publishing tokens reach only the step that uses them, never the
        # whole job, so download, validation, and setup steps cannot read them.
        self.assertNotIn("secrets.OVSX_TOKEN }}", job_env)
        self.assertIn("HAS_OVSX_TOKEN: ${{ secrets.OVSX_TOKEN != '' }}", job_env)
        # The Marketplace trusts this job's OIDC token, so no token is stored.
        self.assertNotIn("VSCE_PAT", self.workflow)
        permissions = publish_job[publish_job.index("    permissions:\n"):publish_job.index("    env:\n")]
        self.assertIn("      id-token: write\n", permissions)
        self.assertEqual(self.workflow.count("id-token: write"), 1)
        self.assertIn("    environment: release-extension\n", publish_job)
        self.assertEqual(publish_job.count("OVSX_PAT: ${{ secrets.OVSX_TOKEN }}"), 1)
        # A manual run from main uses main's publishing tools for any release.
        self.assertIn("ref: ${{ github.sha }}", publish_job)
        # A Marketplace failure does not hold back Open VSX.
        self.assertIn("steps.marketplace.outcome == 'failure'", publish_job)
        self.assertIn("env.HAS_OVSX_TOKEN == 'true'", publish_job)
        self.assertIn("if: env.HAS_OVSX_TOKEN != 'true'", self.workflow)
        # Publishing tools are installed from a checked-in lockfile with scripts
        # disabled before any marketplace token enters the environment.
        self.assertNotIn("npx --yes", self.workflow)
        self.assertIn("run: npm --prefix packaging/vscode ci --ignore-scripts", publish_job)
        self.assertLess(
            publish_job.index("npm --prefix packaging/vscode ci --ignore-scripts"),
            publish_job.index("vsce publish --oidc"),
        )
        self.assertIn(
            './packaging/vscode/node_modules/.bin/vsce publish --oidc --skip-duplicate --packagePath "$VSIX_PATH"',
            self.workflow,
        )
        self.assertIn(
            './packaging/vscode/node_modules/.bin/ovsx publish --skip-duplicate "$VSIX_PATH"',
            self.workflow,
        )
        self.assertNotIn('-p "$OVSX_TOKEN"', self.workflow)
        self.assertIn("::notice::OVSX_TOKEN is not configured", self.workflow)
        self.assertIn("inputs.publish_extension", self.workflow)
        self.assertIn(
            'gh release download "$RELEASE_TAG" --repo "$GITHUB_REPOSITORY"',
            self.workflow,
        )

    def test_every_publish_job_uses_an_environment_and_checks_extension_source_lineage(self) -> None:
        jobs_section = self.workflow.split("\njobs:\n", 1)[1]
        parts = re.split(r"^  ([a-z_-]+):\n", jobs_section, flags=re.MULTILINE)
        jobs = dict(zip(parts[1::2], parts[2::2]))
        for job_name in (
            "publish",
            "publish-extension",
            "publish-homebrew",
            "publish-chocolatey",
            "publish-apt",
        ):
            with self.subTest(job=job_name):
                self.assertRegex(jobs[job_name], r"(?m)^    environment: [a-z0-9-]+$")
        identity_job = jobs["release_identity"]
        self.assertIn("git merge-base --is-ancestor HEAD refs/remotes/origin/main", identity_job)
        self.assertIn("inputs.publish_extension && !inputs.publish", identity_job)

    def test_existing_release_vsix_download_verifies_unique_sha256sums_entry(self) -> None:
        publish_ext = self.workflow.split("\n  publish-extension:\n", 1)[1].split(
            "\n  publish-homebrew:\n", 1
        )[0]
        download_step = publish_ext.split(
            "      - name: Download VSIX from existing GitHub Release\n", 1
        )[1].split("\n      - name: Setup Node\n", 1)[0]
        self.assertIn("--pattern aura-language.vsix --pattern SHA256SUMS", download_step)
        self.assertIn('awk -v name="aura-language.vsix"', download_step)
        self.assertIn("if (count != 1) exit 1", download_step)
        self.assertIn("sha256sum -c -", download_step)

    def test_extension_publish_job_validates_plain_marketplace_identity(self) -> None:
        self.assertIn("name: Validate VSIX Marketplace identity", self.workflow)
        self.assertIn("extension_version: ${{ steps.source.outputs.extension_version }}", self.workflow)
        self.assertIn("EXPECTED_EXTENSION_VERSION", self.workflow)
        self.assertIn('expected_version="$EXPECTED_EXTENSION_VERSION"', self.workflow)
        self.assertIn("JohnOlafenwa.vscode-aura-lang", self.workflow)
        self.assertIn("v0.19.0-preview", self.workflow)
        self.assertNotIn("v0.2.0-preview", self.workflow)

    def test_extension_only_dispatch_builds_from_an_explicit_source_ref(self) -> None:
        tools_header = self.workflow.split("\n  tools:\n", 1)[1].split(
            "\n    steps:\n", 1
        )[0]
        self.assertIn("inputs.source_ref != ''", tools_header)

        publish_extension_job = self.workflow.split(
            "\n  publish-extension:\n", 1
        )[1]
        confirm_existing_release = publish_extension_job.split(
            "      - name: Confirm existing GitHub Release\n", 1
        )[1].split("\n      - name: Download VS Code extension", 1)[0]
        self.assertIn("needs.tools.result == 'skipped'", confirm_existing_release)
        self.assertIn("needs.tools.result == 'success'", publish_extension_job)
        self.assertIn("needs.publish.result == 'skipped'", publish_extension_job)
        self.assertRegex(
            publish_extension_job,
            r"github\.event_name == 'workflow_dispatch'\s*&&\s*"
            r"inputs\.publish_extension\s*&&\s*"
            r"needs\.publish\.result == 'skipped'",
        )


    def test_manual_source_and_release_identity_are_separate(self) -> None:
        checkout_ref = (
            "ref: ${{ github.event_name == 'workflow_dispatch' "
            "&& (inputs.source_ref || inputs.release_tag) || github.ref }}"
        )
        release_identity = (
            "${{ github.event_name == 'workflow_dispatch' "
            "&& inputs.release_tag || github.ref_name }}"
        )
        self.assertEqual(self.workflow.count(checkout_ref), 1)
        self.assertGreaterEqual(self.workflow.count(release_identity), 4)
        self.assertIn(
            "target_commitish: "
            "${{ needs.release_identity.outputs.implementation_commit }}",
            self.workflow,
        )
        self.assertNotIn("inputs.tag", self.workflow)
        self.assertIn(f"path: aura-docs-{release_identity}.tar.gz", self.workflow)

    def test_manual_publish_requires_tag_to_identify_immutable_source_commit(self) -> None:
        immutable_ref = "ref: ${{ needs.release_identity.outputs.implementation_commit }}"
        self.assertIn("release_identity:\n", self.workflow)
        self.assertIn(
            "implementation_commit: "
            "${{ steps.source.outputs.implementation_commit }}",
            self.workflow,
        )
        self.assertIn("id: source", self.workflow)
        self.assertEqual(self.workflow.count(immutable_ref), 4)
        self.assertIn("needs: [release_identity, cli, target_packs, tools]", self.workflow)
        self.assertIn(
            "if: ${{ github.event_name == 'workflow_dispatch' && inputs.publish }}",
            self.workflow,
        )
        self.assertIn(
            'git fetch --force --no-tags origin '
            '"refs/tags/$RELEASE_TAG:refs/tags/$RELEASE_TAG"',
            self.workflow,
        )
        self.assertIn(
            'tag_commit="$(git rev-parse "$RELEASE_TAG^{commit}")"',
            self.workflow,
        )
        self.assertIn('if [[ "$source_commit" != "$tag_commit" ]]; then', self.workflow)
        self.assertIn(
            "target_commitish: "
            "${{ needs.release_identity.outputs.implementation_commit }}",
            self.workflow,
        )

    def test_docs_stamp_the_checked_out_source_commit(self) -> None:
        self.assertIn("id: release-metadata", self.workflow)
        self.assertIn(
            'echo "implementation_commit=$(git rev-parse HEAD)" >> "$GITHUB_OUTPUT"',
            self.workflow,
        )
        self.assertIn(
            "AURA_DOCS_COMMIT: "
            "${{ steps.release-metadata.outputs.implementation_commit }}",
            self.workflow,
        )

    def test_release_identity_is_validated_and_not_interpolated_into_shell(self) -> None:
        release_identity = (
            "${{ github.event_name == 'workflow_dispatch' "
            "&& inputs.release_tag || github.ref_name }}"
        )
        self.assertGreaterEqual(
            self.workflow.count(f"RELEASE_TAG: {release_identity}"),
            2,
        )
        self.assertIn(
            '[[ ! "$RELEASE_TAG" =~ '
            '^v[0-9]+\\.[0-9]+\\.[0-9]+(-[0-9A-Za-z.-]+)?$ ]]',
            self.workflow,
        )
        self.assertIn("ARCHIVE_NAME: ${{ matrix.archive }}", self.workflow)
        self.assertIn('scripts/package-cli.sh "$ARCHIVE_NAME"', self.workflow)
        self.assertNotIn(
            'scripts/package-cli.sh "${{ matrix.archive }}"',
            self.workflow,
        )
        self.assertIn(
            f"DOCS_ARCHIVE_NAME: aura-docs-{release_identity}.tar.gz",
            self.workflow,
        )
        self.assertIn('tar -czf "$DOCS_ARCHIVE_NAME"', self.workflow)

    def test_pushed_version_tags_still_publish(self) -> None:
        self.assertIn("push:\n    tags:\n      - 'v*'", self.workflow)
        self.assertIn(
            "if: ${{ github.event_name == 'push' || inputs.publish }}",
            self.workflow,
        )
        self.assertIn("permissions:\n      contents: write", self.workflow)

    def test_published_preview_is_prerelease_with_checksum_manifest(self) -> None:
        self.assertIn("- name: Generate SHA256SUMS", self.workflow)
        self.assertIn("sha256sum", self.workflow)
        self.assertIn("sha256sum -c SHA256SUMS", self.workflow)
        self.assertIn("prerelease: true", self.workflow)
        self.assertIn("files: release-assets/*", self.workflow)

class ArchiveLayoutTests(unittest.TestCase):
    def test_every_cli_archive_bundles_the_release_solver(self) -> None:
        workflow = RELEASE_WORKFLOW.read_text()
        cli = workflow[workflow.index("  cli:\n"):workflow.index("  target_packs:\n")]
        check = cli.index('python3 scripts/check-aura-libraries.py "release/$ARCHIVE_NAME/bin/solver/z3"')
        self.assertLess(cli.index("run: scripts/package-cli.sh"), check)
        self.assertLess(check, cli.index("run: scripts/smoke-cli-archive.sh"))
        for script in (PACKAGE_SCRIPT, WINDOWS_PACKAGE_SCRIPT):
            self.assertIn(f"scripts/{script.name}", cli)
            self.assertIn('bash scripts/package-z3.sh "$archive_root/bin/solver"', script.read_text())
        for script in (SMOKE_SCRIPT, WINDOWS_SMOKE_SCRIPT):
            self.assertIn("smoke-z3.sh", script.read_text())

    @unittest.skipIf(os.name == "nt", "Unix wheel installs use symlinks")
    def test_package_solver_copies_only_release_files(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            scripts = root / "scripts"
            scripts.mkdir()
            shutil.copy(REPO_ROOT / "THIRD-PARTY-NOTICES.txt", root)
            (scripts / "install-z3.sh").write_text(
                'echo "$1" >> installs\n'
                'mkdir "$1/solver"\n'
                'ln -s "$PWD/real" "$1/solver/z3"\n'
            )
            executable = root / "real"
            executable.write_text("#!/bin/sh\necho 'Z3 version 5.3.3 - 64 bit'\n")
            executable.chmod(0o755)
            target = root / "bundle"
            result = subprocess.run(
                ["bash", str(REPO_ROOT / "scripts/package-z3.sh"), str(target)],
                cwd=root, capture_output=True, text=True,
                env=dict(os.environ, AURA_RELEASE_Z3=str(root / "unverified")),
            )
            self.assertEqual(result.returncode, 0, result.stderr)
            [install] = (root / "installs").read_text().splitlines()
            self.assertFalse(Path(install).exists())
            self.assertEqual(sorted(p.name for p in target.iterdir()),
                             ["THIRD-PARTY-NOTICES.txt", "z3"])
            self.assertFalse((target / "z3").is_symlink())
            self.assertTrue(os.access(target / "z3", os.X_OK))
            self.assertEqual((target / "z3").read_bytes(), executable.read_bytes())

    def test_package_layout_is_stable_and_self_contained(self) -> None:
        script = PACKAGE_SCRIPT.read_text(encoding="utf-8")
        required_contracts = (
            'mkdir -p "$archive_root/bin" "$archive_root/lib/aura" '
            '"$archive_root/examples/agents"',
            'cp target/release/aura "$archive_root/bin/aura"',
            'cp target/release/libaura_runtime.a '
            '"$archive_root/lib/aura/libaura_runtime.a"',
            'cp examples/basic_addition.au "$archive_root/examples/basic_addition.au"',
            'cp examples/agents/retrying_network_worker.au '
            '"$archive_root/examples/agents/retrying_network_worker.au"',
            'CARGO_TERM_COLOR=never cargo rustc',
            'python3 scripts/write-native-link-args.py',
            'cp README.md LICENSE "$archive_root/"',
            'cp crates/aura/README.md "$archive_root/AURA_CLI_README.md"',
            'tar -czf "$archive_name.tar.gz" -C release "$archive_name"',
        )
        for contract in required_contracts:
            with self.subTest(contract=contract):
                self.assertIn(contract, script)

    def test_package_script_rejects_path_like_archive_names_before_build(self) -> None:
        result = subprocess.run(
            ["bash", str(PACKAGE_SCRIPT), "../escape"],
            cwd=REPO_ROOT,
            text=True,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            timeout=10,
            check=False,
        )
        self.assertEqual(result.returncode, 2)
        self.assertIn("invalid release archive name", result.stderr)

    def test_packaged_native_link_args_strip_ansi_and_contain_no_controls(self) -> None:
        with tempfile.TemporaryDirectory(prefix="aura-link-args-") as temp:
            archive_root = Path(temp)
            result = subprocess.run(
                ["python3", str(LINK_ARG_WRITER)],
                cwd=REPO_ROOT,
                env={
                    **os.environ,
                    "ARCHIVE_ROOT": str(archive_root),
                    "NATIVE_STATIC_LIBS": (
                        "note: colored cargo output\n"
                        "native-static-libs: -lc\x1b[0m -lm\x1b[1;32m\x1b[0m\n"
                    ),
                },
                text=True,
                stdout=subprocess.PIPE,
                stderr=subprocess.PIPE,
                timeout=10,
                check=False,
            )
            self.assertEqual(result.returncode, 0, result.stderr)
            manifest = archive_root / "lib" / "aura" / "native-link-args.json"
            contents = manifest.read_text(encoding="utf-8")
            self.assertEqual(contents, '["-lc", "-lm"]\n')
            self.assertFalse(
                any(
                    ord(character) < 32 or ord(character) == 127
                    for character in contents.rstrip("\n")
                )
            )

    def test_packaged_native_link_args_reject_control_characters_before_write(self) -> None:
        with tempfile.TemporaryDirectory(prefix="aura-link-args-invalid-") as temp:
            archive_root = Path(temp)
            result = subprocess.run(
                ["python3", str(LINK_ARG_WRITER)],
                cwd=REPO_ROOT,
                env={
                    **os.environ,
                    "ARCHIVE_ROOT": str(archive_root),
                    "NATIVE_STATIC_LIBS": "native-static-libs: -lc\x7f-tainted\n",
                },
                text=True,
                stdout=subprocess.PIPE,
                stderr=subprocess.PIPE,
                timeout=10,
                check=False,
            )
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("'-lc\\x7f-tainted'", result.stderr)
            self.assertIn("control character", result.stderr)
            self.assertFalse(
                (archive_root / "lib" / "aura" / "native-link-args.json").exists()
            )

    def test_packaged_link_arg_parser_rejects_malformed_ansi_sequences(self) -> None:
        native_link_args = runpy.run_path(str(LINK_ARG_WRITER))["native_link_args"]
        for cargo_output, rendered_prefix, rendered_control in (
            ("native-static-libs: -lc\x1b[\x00m", "'-lc", "\\x00"),
            (
                "native-static-libs: -lm\x1b]title\x01\x07",
                "'-lm",
                "\\x01",
            ),
        ):
            with self.subTest(cargo_output=repr(cargo_output)):
                with self.assertRaises(SystemExit) as raised:
                    native_link_args(cargo_output)
                self.assertIn(rendered_prefix, str(raised.exception))
                self.assertIn(rendered_control, str(raised.exception))
                self.assertIn("control character", str(raised.exception))

    def test_packaged_link_arg_parser_strips_complete_ansi_string_controls(self) -> None:
        native_link_args = runpy.run_path(str(LINK_ARG_WRITER))["native_link_args"]
        for introducer in ("P", "X", "^", "_"):
            with self.subTest(introducer=introducer):
                cargo_output = (
                    f"native-static-libs: -lc\x1b{introducer}payload\x1b\\ -lm"
                )
                self.assertEqual(native_link_args(cargo_output), ["-lc", "-lm"])
        for terminator in ("\x07", "\x1b\\"):
            with self.subTest(osc_terminator=repr(terminator)):
                cargo_output = f"native-static-libs: -lc\x1b]title{terminator} -lm"
                self.assertEqual(native_link_args(cargo_output), ["-lc", "-lm"])


class WindowsArchiveTests(unittest.TestCase):
    def test_windows_package_carries_the_runtime_and_its_import_libraries(self) -> None:
        script = WINDOWS_PACKAGE_SCRIPT.read_text(encoding="utf-8")
        for contract in (
            'cp target/release/aura.exe "$archive_root/bin/aura.exe"',
            'cp target/release/aura_runtime.lib "$archive_root/lib/aura/aura_runtime.lib"',
            'CARGO_TERM_COLOR=never cargo rustc',
            'scripts/write-native-link-args.py',
            'registry/src/*/windows_x86_64_msvc-*/lib/"$library"',
            'cp "$found" "$archive_root/lib/aura/$library"',
            '-m zipfile -c "../$archive_name.zip" "$archive_name"',
        ):
            with self.subTest(contract=contract):
                self.assertIn(contract, script)

    def test_windows_scripts_reject_other_archive_names(self) -> None:
        for arguments in (
            [str(WINDOWS_PACKAGE_SCRIPT), "../escape"],
            [str(WINDOWS_PACKAGE_SCRIPT), "aura-v0.19.0-x86_64-unknown-linux-gnu"],
        ):
            result = subprocess.run(
                ["bash", *arguments],
                cwd=REPO_ROOT,
                text=True,
                stdout=subprocess.PIPE,
                stderr=subprocess.PIPE,
                timeout=10,
                check=False,
            )
            self.assertEqual(result.returncode, 2)
            self.assertIn("invalid release archive name", result.stderr)

    def test_windows_smoke_runs_the_archive_without_cargo(self) -> None:
        script = WINDOWS_SMOKE_SCRIPT.read_text(encoding="utf-8")
        self.assertIn('CARGO="$missing_cargo"', script)
        self.assertIn("smoke work directory must be outside the source checkout", script)
        self.assertIn('run --backend direct "$source_root/examples/basic_addition.au"', script)
        self.assertIn('build -o "$work_root/basic_addition.exe"', script)

    def test_release_and_ci_build_the_windows_archive(self) -> None:
        release = RELEASE_WORKFLOW.read_text(encoding="utf-8")
        job = release[release.index("  cli:\n"):release.index("  tools:\n")]
        self.assertIn("os: windows-2025\n", job)
        self.assertIn("-x86_64-pc-windows-msvc\n", job)
        self.assertIn('run: scripts/package-cli-windows.sh "$ARCHIVE_NAME"\n', job)
        self.assertIn('run: scripts/smoke-cli-archive-windows.sh "$ARCHIVE_NAME.zip"\n', job)
        ci = CI_WORKFLOW.read_text(encoding="utf-8")
        windows = ci[ci.index("  windows:\n"):ci.index("  native-binaries:\n")]
        self.assertIn('scripts/package-cli-windows.sh "$archive"', windows)
        self.assertIn('scripts/smoke-cli-archive-windows.sh "$archive.zip"', windows)
        self.assertIn("pwsh -NoProfile -File docs/public/install.ps1", windows)

    def test_powershell_installer_verifies_the_checksum_and_runs_last(self) -> None:
        installer = WINDOWS_INSTALL_SCRIPT.read_text(encoding="utf-8")
        self.assertIn("v0.19.0-preview", installer)
        self.assertIn("SHA256SUMS", installer)
        self.assertIn("Get-FileHash -Algorithm SHA256", installer)
        self.assertIn("AURA_INSTALL_PREFIX", installer)
        self.assertIn("AURA_INSTALL_BASE_URL", installer)
        self.assertIn("x86_64-pc-windows-msvc", installer)
        # `irm ... | iex` runs whatever arrived, so one call on the last
        # line starts everything.
        self.assertEqual(installer.rstrip("\n").splitlines()[-1], "Install-Aura")
        self.assertEqual(installer.count("\nInstall-Aura\n"), 1)

    def test_powershell_installer_enforces_tls_redirects_tag_checksums_and_safe_zip(self) -> None:
        installer = WINDOWS_INSTALL_SCRIPT.read_text(encoding="utf-8")
        # TLS 1.2+ pinning and HTTPS-only manual redirect handling via HttpClient.
        self.assertIn("[Net.SecurityProtocolType]::Tls12", installer)
        self.assertIn("[Net.ServicePointManager]::SecurityProtocol", installer)
        self.assertIn("System.Net.Http.HttpClientHandler", installer)
        self.assertIn("$handler.AllowAutoRedirect = $false", installer)
        self.assertIn("$nextUri.Scheme -ne 'https'", installer)
        self.assertNotIn("Invoke-WebRequest", installer)
        # Strict release tag validation.
        self.assertIn(r"^v[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?$", installer)
        self.assertIn(".Contains('..')", installer)
        # Strict 64-hex unique SHA256SUMS entry matching.
        self.assertIn("^[0-9A-Fa-f]{64}$", installer)
        self.assertIn("duplicate SHA256SUMS entries", installer)
        # Safe ZIP extraction via ZipFile::OpenRead without Expand-Archive.
        self.assertIn("[System.IO.Compression.ZipFile]::OpenRead", installer)
        self.assertNotIn("Expand-Archive", installer)
        self.assertIn("[System.IO.Path]::GetFullPath", installer)
        self.assertIn("0xA000", installer)
        # Literal runtime file enumeration without wildcard Copy-Item -Path.
        self.assertIn("Get-ChildItem -LiteralPath $runtime -File", installer)
        self.assertNotIn("Copy-Item -Path (Join-Path $runtime '*')", installer)


class TargetPackTests(unittest.TestCase):
    """What `aura build --target` links from an installation (ADR-0101)."""

    TARGET_PACK_SCRIPT = REPO_ROOT / "scripts" / "package-target.sh"
    TARGET_SMOKE_SCRIPT = REPO_ROOT / "scripts" / "smoke-target-packs.sh"
    TAG = "v0.19.0-preview"

    def run_script(self, *command: str, **options) -> subprocess.CompletedProcess:
        return subprocess.run(
            list(command),
            cwd=options.pop("cwd", REPO_ROOT),
            text=True,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            timeout=30,
            check=False,
            **options,
        )

    def test_pack_script_rejects_other_names_before_it_builds(self) -> None:
        for name in (
            "../escape",
            "aura-v0.19.0-preview-x86_64-unknown-linux-musl",
            "aura-v0.19.0-preview-target-x86_64-apple-darwin",
            "aura-v0.19.0-preview-target-riscv64gc-unknown-linux-gnu",
        ):
            with self.subTest(name=name):
                result = self.run_script("bash", str(self.TARGET_PACK_SCRIPT), name)
                self.assertEqual(result.returncode, 2)
                self.assertIn("invalid target pack name", result.stderr)

    def test_pack_holds_the_runtime_its_link_files_and_the_build_identity(self) -> None:
        script = self.TARGET_PACK_SCRIPT.read_text(encoding="utf-8")
        for contract in (
            'target_root="$pack_root/lib/aura/targets/$target"',
            '--target "$target" -- --print native-static-libs',
            'cp "target/$target/release/libaura_runtime.a" "$target_root/libaura_runtime.a"',
            "for file in crt1.o crti.o crtbegin.o crtend.o crtn.o libc.a libunwind.a; do",
            'cp packaging/targets/MUSL-NOTICES.md "$target_root/NOTICES.md"',
            'LINK_ARGS_DIR="$target_root"',
            'target/release/aura --version > "$target_root/aura-version"',
            # Everything is under the target's directory, so a pack unpacks
            # over any prefix.
            'cp LICENSE "$target_root/LICENSE"',
            'tar -czf "$pack_name.tar.gz" -C release "$pack_name"',
        ):
            with self.subTest(contract=contract):
                self.assertIn(contract, script)
        notices = (REPO_ROOT / "packaging" / "targets" / "MUSL-NOTICES.md").read_text(
            encoding="utf-8"
        )
        self.assertIn("Permission is hereby granted, free of charge", notices)
        self.assertIn("Apache License 2.0 with LLVM Exceptions", notices)

    def test_link_args_are_written_into_a_named_directory(self) -> None:
        with tempfile.TemporaryDirectory(prefix="aura-pack-link-args-") as temp:
            directory = Path(temp) / "lib" / "aura" / "targets" / "x"
            result = self.run_script(
                "python3",
                str(LINK_ARG_WRITER),
                env={
                    **os.environ,
                    "ARCHIVE_ROOT": temp,
                    "LINK_ARGS_DIR": str(directory),
                    "NATIVE_STATIC_LIBS": "note: native-static-libs: -lunwind -lc\n",
                },
            )
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertEqual(
                json.loads((directory / "native-link-args.json").read_text(encoding="utf-8")),
                ["-lunwind", "-lc"],
            )
            self.assertFalse((Path(temp) / "lib" / "aura" / "native-link-args.json").exists())

    def write_release(self, root: Path, host: str, packs: dict[str, bytes]) -> Path:
        """A release directory with the host archive and the named packs."""
        release = root / "release"
        release.mkdir()
        staging = root / "staging"
        archive_name = f"aura-{self.TAG}-{host}"
        archive_root = staging / archive_name
        (archive_root / "bin").mkdir(parents=True)
        (archive_root / "lib" / "aura").mkdir(parents=True)
        binary = archive_root / "bin" / "aura"
        binary.write_text("#!/bin/sh\necho aura-installer-test\n", encoding="utf-8")
        binary.chmod(0o755)
        (archive_root / "lib" / "aura" / "libaura_runtime.a").write_bytes(b"host runtime")
        (archive_root / "lib" / "aura" / "native-link-args.json").write_text("[]\n", encoding="utf-8")
        names = [archive_name]
        for target, runtime in packs.items():
            pack_name = f"aura-{self.TAG}-target-{target}"
            target_root = staging / pack_name / "lib" / "aura" / "targets" / target
            target_root.mkdir(parents=True)
            (target_root / "libaura_runtime.a").write_bytes(runtime)
            (target_root / "native-link-args.json").write_text("[]\n", encoding="utf-8")
            (target_root / "LICENSE").write_text("MIT\n", encoding="utf-8")
            names.append(pack_name)
        sums = []
        for name in names:
            archive = release / f"{name}.tar.gz"
            with tarfile.open(archive, "w:gz") as handle:
                handle.add(staging / name, arcname=name)
            sums.append(f"{hashlib.sha256(archive.read_bytes()).hexdigest()}  {archive.name}\n")
        (release / "SHA256SUMS").write_text("".join(sums), encoding="utf-8")
        return release

    def install(self, root: Path, release: Path, *arguments: str) -> subprocess.CompletedProcess:
        return self.run_script(
            "sh",
            str(INSTALL_SCRIPT),
            *arguments,
            cwd=root,
            env={
                **os.environ,
                "AURA_INSTALL_BASE_URL": release.as_uri(),
                "AURA_INSTALL_PREFIX": str(root / "prefix"),
            },
        )

    def linux_targets(self) -> tuple[str, str, str]:
        machine = platform.machine().lower()
        if platform.system() != "Linux" or machine not in {"x86_64", "amd64", "aarch64", "arm64"}:
            self.skipTest("target packs install on Linux")
        arch = "x86_64" if machine in {"x86_64", "amd64"} else "aarch64"
        other = "aarch64" if arch == "x86_64" else "x86_64"
        return (
            f"{arch}-unknown-linux-gnu",
            f"{arch}-unknown-linux-musl",
            f"{other}-unknown-linux-gnu",
        )

    def test_installer_adds_named_packs_and_replaces_the_ones_already_there(self) -> None:
        host, musl, other = self.linux_targets()
        with tempfile.TemporaryDirectory(prefix="aura-install-packs-") as temp:
            root = Path(temp)
            release = self.write_release(root, host, {musl: b"musl runtime", other: b"other runtime"})
            targets = root / "prefix" / "lib" / "aura" / "targets"
            # A pack an earlier release installed, with a file this one lacks.
            (targets / other).mkdir(parents=True)
            (targets / other / "libaura_runtime.a").write_bytes(b"stale")
            (targets / other / "left-over").write_bytes(b"stale")

            result = self.install(root, release, "--target", musl, "--target", host)
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertEqual((targets / musl / "libaura_runtime.a").read_bytes(), b"musl runtime")
            self.assertEqual((targets / other / "libaura_runtime.a").read_bytes(), b"other runtime")
            self.assertFalse((targets / other / "left-over").exists())
            # The build machine's own target is the installation itself.
            self.assertFalse((targets / host).exists())
            self.assertFalse((root / "prefix" / "LICENSE").exists())
            self.assertIn(f"Downloading the target pack for {musl}", result.stdout)

    def test_installer_refuses_unknown_targets_and_tampered_packs(self) -> None:
        host, musl, _ = self.linux_targets()
        with tempfile.TemporaryDirectory(prefix="aura-install-packs-") as temp:
            root = Path(temp)
            release = self.write_release(root, host, {musl: b"musl runtime"})
            for arguments, message in (
                (("--target", "riscv64gc-unknown-linux-gnu"), "no target pack is available"),
                (("--target",), "--target needs a target name"),
                (("--prefix", "/tmp"), "unknown option"),
            ):
                with self.subTest(arguments=arguments):
                    result = self.install(root, release, *arguments)
                    self.assertEqual(result.returncode, 1)
                    self.assertIn(message, result.stderr)

            pack = release / f"aura-{self.TAG}-target-{musl}.tar.gz"
            pack.write_bytes(pack.read_bytes() + b"tampered")
            result = self.install(root, release, "--target", musl)
            self.assertEqual(result.returncode, 1)
            self.assertIn("checksum verification failed", result.stderr)
            self.assertFalse((root / "prefix" / "lib" / "aura" / "targets" / musl).exists())

    def test_smoke_script_refuses_files_that_are_not_target_packs(self) -> None:
        with tempfile.TemporaryDirectory(prefix="aura-pack-smoke-") as temp:
            root = Path(temp)
            host, _, _ = self.linux_targets()
            release = self.write_release(root, host, {})
            archive = release / f"aura-{self.TAG}-{host}.tar.gz"
            result = self.run_script("bash", str(self.TARGET_SMOKE_SCRIPT), str(archive))
            self.assertEqual(result.returncode, 2)
            self.assertIn("usage:", result.stderr)
            result = self.run_script(
                "bash", str(self.TARGET_SMOKE_SCRIPT), str(archive), str(archive)
            )
            self.assertEqual(result.returncode, 2)
            self.assertIn("not a target pack", result.stderr)
            own = release / f"aura-{self.TAG}-target-{host}.tar.gz"
            shutil.copy(archive, own)
            result = self.run_script("bash", str(self.TARGET_SMOKE_SCRIPT), str(archive), str(own))
            self.assertEqual(result.returncode, 2)
            self.assertIn("this machine's own target", result.stderr)

    def test_release_and_ci_build_and_run_every_pack(self) -> None:
        release = RELEASE_WORKFLOW.read_text(encoding="utf-8")
        ci = CI_WORKFLOW.read_text(encoding="utf-8")
        cli = release[release.index("  cli:\n"):release.index("  target_packs:\n")]
        for contract in (
            'scripts/package-target.sh "aura-$RELEASE_TAG-target-$(uname -m)-unknown-linux-gnu"\n',
            'scripts/package-target.sh "aura-$RELEASE_TAG-target-$(uname -m)-unknown-linux-musl"\n',
            'scripts/smoke-target-packs.sh "$ARCHIVE_NAME.tar.gz" '
            '"aura-$RELEASE_TAG-target-$(uname -m)-unknown-linux-musl.tar.gz"\n',
            "name: ${{ matrix.archive }}-targets\n",
        ):
            with self.subTest(contract=contract):
                self.assertIn(contract, cli)
        across = release[release.index("  target_packs:\n"):release.index("  tools:\n")]
        for target in (
            "x86_64-unknown-linux-musl",
            "aarch64-unknown-linux-gnu",
            "aarch64-unknown-linux-musl",
        ):
            with self.subTest(target=target):
                self.assertIn(f'"release-assets/aura-$RELEASE_TAG-target-{target}.tar.gz"', across)
                self.assertIn(f"packs/aura-v*-target-{target}.tar.gz", ci)
        # Nothing is published before the packs of both architectures ran.
        self.assertIn("needs: [release_identity, cli, target_packs, tools]", release)
        self.assertIn("  target-packs:\n    needs: native-binaries\n", ci)
        self.assertIn('scripts/smoke-target-packs.sh "$AURA_CI_ARCHIVE" "$prefix-musl.tar.gz"', ci)


class InstalledArchiveSmokeTests(unittest.TestCase):
    def test_solver_smoke_isolates_version_and_proof(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            solver = root / "solver"
            solver.mkdir()
            (solver / "THIRD-PARTY-NOTICES.txt").write_text("license")
            for program in (solver / "z3", root / "aura"):
                program.write_text(
                    "#!/bin/sh\n"
                    'echo "$*">>calls\n'
                    'test -z "$PATH$AURA_SMT_SOLVER$AURA_RELEASE_Z3" || exit 1\n'
                    'test -z "$LD_LIBRARY_PATH$DYLD_LIBRARY_PATH$DYLD_FALLBACK_LIBRARY_PATH" || exit 2\n'
                    "echo 'Z3 version 5.3.3 - 64 bit'\n"
                )
                program.chmod(0o755)
            result = subprocess.run(
                ["bash", str(REPO_ROOT / "scripts/smoke-z3.sh"), str(root / "aura")],
                cwd=root, capture_output=True, text=True,
                env=dict(os.environ, AURA_SMT_SOLVER="external", AURA_RELEASE_Z3=tmp,
                         LD_LIBRARY_PATH=tmp, DYLD_LIBRARY_PATH=tmp, DYLD_FALLBACK_LIBRARY_PATH=tmp),
            )
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertEqual((root / "calls").read_text().splitlines(), [
                "--version", "verify --strict --no-cache --engine off solver-proof.au",
            ])

    def test_archive_smoke_uses_copied_sources_without_cargo(self) -> None:
        with tempfile.TemporaryDirectory(prefix="aura-release-test-") as temp:
            root = Path(temp)
            commit = subprocess.run(
                ["git", "rev-parse", "--verify", "--short=12", "HEAD^{commit}"],
                cwd=REPO_ROOT,
                text=True,
                stdout=subprocess.PIPE,
                check=True,
            ).stdout.strip()
            archive_root = root / "aura-v0.19.0-preview-aarch64-apple-darwin"
            binary = archive_root / "bin" / "aura"
            binary.parent.mkdir(parents=True)
            solver = binary.parent / "solver"
            solver.mkdir()
            (solver / "THIRD-PARTY-NOTICES.txt").write_text("license")
            (solver / "z3").write_text(
                "#!/bin/sh\ntest \"$1\" = --version || exit 1\necho 'Z3 version 5.3.3 - 64 bit - build hashcode 430d19e697e2ec9bad79ff210d41b4a7a5fcfa3e'\n"
            )
            (solver / "z3").chmod(0o755)
            packaged_basic = archive_root / "examples" / "basic_addition.au"
            packaged_retry = (
                archive_root / "examples" / "agents" / "retrying_network_worker.au"
            )
            packaged_retry.parent.mkdir(parents=True)
            packaged_basic.write_text("def main():\n    print(16)\n", encoding="utf-8")
            packaged_retry.write_text("def main():\n    print(\"requests 7\")\n", encoding="utf-8")
            log = root / "fake-aura.log"
            ambient_cache = root / "ambient-cache"
            ambient_cache.mkdir()
            stubborn_pid_file = root / "stubborn-child.pid"
            binary.write_text(
                textwrap.dedent(
                    f"""\
                    #!/bin/sh
                    set -eu
                    printf 'cwd=%s\\n' "$PWD" >> "$AURA_SMOKE_TEST_LOG"
                    printf 'cargo=%s\\n' "${{CARGO:-}}" >> "$AURA_SMOKE_TEST_LOG"
                    printf 'args=%s\\n' "$*" >> "$AURA_SMOKE_TEST_LOG"
                    printf 'cache-args=%s|%s\\n' \
                      "${{AURA_CACHE_DIR:-}}" "$*" >> "$AURA_SMOKE_TEST_LOG"
                    if [ -f "${{CARGO:-}}" ]; then
                      echo "CARGO unexpectedly exists" >&2
                      exit 90
                    fi
                    case "${{1:-}}" in
                      verify)
                        test -f solver-proof.au
                        test -z "${{AURA_SMT_SOLVER:-}}"
                        ;;
                      --version)
                        echo "aura 0.19.0-preview ({commit})"
                        ;;
                      *)
                        last_argument=
                        for argument in "$@"; do
                          last_argument=$argument
                        done
                        case "$*" in
                          *basic_addition.au*)
                            test -f "$last_argument"
                            mkdir -p "$AURA_CACHE_DIR"
                            echo "16"
                            ;;
                          *retrying_network_worker.au*)
                            test -f "$last_argument"
                            test -d "$AURA_CACHE_DIR"
                            if [ -n "${{AURA_SMOKE_STUBBORN_PID:-}}" ]; then
                              (trap '' TERM; exec sleep 300) >/dev/null 2>&1 &
                              printf '%s\\n' "$!" > "$AURA_SMOKE_STUBBORN_PID"
                            fi
                            printf '%b' {RETRY_STDOUT!r}
                            ;;
                          *)
                            echo "unexpected arguments: $*" >&2
                            exit 91
                            ;;
                        esac
                        ;;
                    esac
                    """
                ),
                encoding="utf-8",
            )
            binary.chmod(0o755)
            wrapper_source = binary.read_text(encoding="utf-8")
            self.assertEqual(wrapper_source.splitlines()[0], "#!/bin/sh")
            self.assertNotIn("pipefail", wrapper_source)
            dash = shutil.which("dash")
            if dash is not None:
                dash_syntax = subprocess.run(
                    [dash, "-n", str(binary)],
                    cwd=REPO_ROOT,
                    text=True,
                    stdout=subprocess.PIPE,
                    stderr=subprocess.PIPE,
                    timeout=10,
                    check=False,
                )
                self.assertEqual(dash_syntax.returncode, 0, dash_syntax.stderr)
            archive = root / "aura-v0.19.0-preview-aarch64-apple-darwin.tar.gz"
            with tarfile.open(archive, "w:gz") as handle:
                handle.add(archive_root, arcname=archive_root.name)

            result = subprocess.run(
                ["bash", str(SMOKE_SCRIPT), str(archive)],
                cwd=REPO_ROOT,
                env={
                    **os.environ,
                    "AURA_SMOKE_TEST_LOG": str(log),
                    "AURA_SMOKE_STUBBORN_PID": str(stubborn_pid_file),
                    "AURA_CACHE_DIR": str(ambient_cache),
                },
                text=True,
                stdout=subprocess.PIPE,
                stderr=subprocess.PIPE,
                timeout=30,
                check=False,
            )

            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertIn(f"aura 0.19.0-preview ({commit})\n", result.stdout)
            self.assertIn("16\n", result.stdout)
            self.assertTrue(result.stdout.endswith(RETRY_STDOUT), result.stdout)
            self.assertNotIn(
                'cp "$repo_root/examples/basic_addition.au"',
                SMOKE_SCRIPT.read_text(encoding="utf-8"),
            )
            self.assertNotIn(
                'cp "$repo_root/examples/agents/retrying_network_worker.au"',
                SMOKE_SCRIPT.read_text(encoding="utf-8"),
            )
            self.assertIn(
                'grep -Fxq "$expected_version"',
                SMOKE_SCRIPT.read_text(encoding="utf-8"),
            )

            records = log.read_text(encoding="utf-8").splitlines()
            self.assertEqual(len([line for line in records if line.startswith("cwd=")]), 4)
            self.assertIn("args=verify --strict --no-cache --engine off solver-proof.au", records)
            for line in records:
                if line.startswith("cwd="):
                    cwd = Path(line.removeprefix("cwd=")).resolve()
                    self.assertNotEqual(cwd, REPO_ROOT)
                    self.assertNotIn(REPO_ROOT, cwd.parents)
                elif line.startswith("cargo="):
                    cargo = Path(line.removeprefix("cargo="))
                    self.assertFalse(cargo.exists())
            self.assertTrue(
                any("run --backend direct" in line and "basic_addition.au" in line for line in records)
            )
            self.assertTrue(
                any(
                    "run --backend direct" in line
                    and "retrying_network_worker.au" in line
                    for line in records
                )
            )
            direct_cache_records = [
                line.removeprefix("cache-args=")
                for line in records
                if line.startswith("cache-args=")
                and "run --backend direct" in line
            ]
            self.assertEqual(len(direct_cache_records), 2)
            direct_caches = [Path(line.split("|", 1)[0]) for line in direct_cache_records]
            self.assertEqual(direct_caches[0], direct_caches[1])
            self.assertNotEqual(direct_caches[0], ambient_cache)
            self.assertEqual(direct_caches[0].name, "cache")
            self.assertFalse(direct_caches[0].exists())
            self.assertNotIn(REPO_ROOT, direct_caches[0].resolve().parents)

            stubborn_pid = int(stubborn_pid_file.read_text(encoding="utf-8"))
            for _ in range(100):
                try:
                    os.kill(stubborn_pid, 0)
                except ProcessLookupError:
                    break
                time.sleep(0.02)
            else:
                os.kill(stubborn_pid, signal.SIGKILL)
                self.fail(f"archive smoke left descendant process {stubborn_pid} running")

    def test_cross_target_env_uses_private_directory_and_quotes_exports(self) -> None:
        if platform.system() != "Linux" or os.uname().machine not in {"x86_64", "aarch64"}:
            self.skipTest("cross-target-env.sh sets up Linux cross targets only")
        script = REPO_ROOT / "scripts/cross-target-env.sh"
        with tempfile.TemporaryDirectory() as tmp:
            tmp_path = Path(tmp)
            env = dict(os.environ)
            env["HOME"] = str(tmp_path / "home")
            env["XDG_CACHE_HOME"] = str(tmp_path / "cache")
            env["TMPDIR"] = str(tmp_path / "tmp")
            env.pop("AURA_KERNEL_HEADERS_DIR", None)

            result = subprocess.run(
                ["bash", str(script)],
                env=env,
                capture_output=True,
                text=True,
                check=True,
            )
            self.assertNotIn(str(tmp_path / "tmp" / "aura-kernel-headers"), result.stdout)
            headers_dir = tmp_path / "cache" / "aura" / f"kernel-headers-{os.uname().machine}"
            self.assertTrue(headers_dir.is_dir())
            self.assertEqual(headers_dir.stat().st_mode & 0o777, 0o700)

            # A path with a single quote must never break out of shell quoting under eval.
            quoted_dir = tmp_path / "dir'with'quote"
            env_quoted = dict(env)
            env_quoted["AURA_KERNEL_HEADERS_DIR"] = str(quoted_dir)
            quoted_run = subprocess.run(
                ["bash", str(script)],
                env=env_quoted,
                capture_output=True,
                text=True,
                check=True,
            )
            eval_check = subprocess.run(
                [
                    "bash",
                    "-c",
                    f'eval "$1"; printf "%s" "$CFLAGS_{os.uname().machine}_unknown_linux_musl"',
                    "_",
                    quoted_run.stdout,
                ],
                capture_output=True,
                text=True,
                check=True,
            )
            self.assertEqual(eval_check.stdout, f"-idirafter {quoted_dir}")

            # A pre-existing symlink at AURA_KERNEL_HEADERS_DIR must be rejected.
            symlink_target = tmp_path / "target"
            symlink_target.mkdir()
            symlink_path = tmp_path / "symlink-headers"
            symlink_path.symlink_to(symlink_target)
            env_symlink = dict(env)
            env_symlink["AURA_KERNEL_HEADERS_DIR"] = str(symlink_path)
            symlink_run = subprocess.run(
                ["bash", str(script)],
                env=env_symlink,
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertNotEqual(symlink_run.returncode, 0)

    def test_install_llvm_enforces_https_tls12(self) -> None:
        script = (REPO_ROOT / "scripts/install-llvm.sh").read_text(encoding="utf-8")
        self.assertIn("--proto '=https' --tlsv1.2", script)


if __name__ == "__main__":
    unittest.main()
