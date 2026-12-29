"""Exercise CI selection boundaries, including mixed and deleted/renamed paths."""
import importlib.util
from pathlib import Path
import unittest
from unittest.mock import patch
import subprocess

ROOT = Path(__file__).resolve().parents[2]
SPEC = importlib.util.spec_from_file_location("ci_changes", ROOT / "tools/ci_changes.py")
ci = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(ci)


class ChangesTests(unittest.TestCase):
    def test_probe_routing(self):
        for path in ci.DINE_PROBE:
            self.assertEqual(ci.classify([path]), set())
        for path in ["images/other.img", ".gitignore", "programs/dine/other.s",
                     "crates/pil-pc/src/pci.rs", "crates/pil-cpu/src/guest.rs"]:
            expected = ci.classify([path])
            self.assertTrue(expected)
            self.assertEqual(ci.classify([*ci.DINE_PROBE, path]), expected)

    def test_probe_image_ignore_exception(self):
        paths = ["images/probe.img", ".gitignore", "programs/dine/build.sh",
                 "programs/dine/DINE.COM", "docs/development/DINE_GUEST_SERVICES.md"]
        before = "/target/\n/images/\n/dist/"
        after = "/target/\n/images/*\n!/images/probe.img\n/dist/"
        env = {"PR_BASE": "base", "PR_HEAD": "head"}
        with patch.object(ci, "changed_paths", return_value=paths):
            for rules, expected in [(after, set()), (after + "\n*.rs", set(ci.MODULES))]:
                with patch.object(ci.subprocess, "check_output", side_effect=["ancestor", before, rules]):
                    self.assertEqual(ci.select("pull_request", env), (expected, False))

    def test_docs(self):
        self.assertEqual(ci.classify(["README.md", "docs/SHA256SUMS"]), set())

    def test_frontend(self):
        self.assertEqual(ci.classify(["tools/termux_web.html"]), {"web"})
        self.assertEqual(ci.classify(["tools/dos_terminal.py"]), {"frontend"})

    def test_engine_and_descriptions(self):
        for path in ["crates/pil-cpu/src/guest.rs", "crates/pil-cpu/src/memory.rs", "isa/i386/add.pil", "Cargo.lock", "tests/unit/cpu.rs", "programs/selftest.hex"]:
            self.assertTrue({"core", "dos", "frontend", "integration", "library", "backends"}.issubset(ci.classify([path])))

    def test_form_generation_inputs(self):
        for path in ["src/form_generator.rs", "src/dos.rs", "Cargo.toml", "Cargo.lock",
                     "crates/pil-ir/src/lib.rs", "crates/pil-cpu/src/guest.rs",
                     "crates/pil-cpu/src/rust_codegen.rs", "isa/i686/cmovcc.pil",
                     "crates/pil-cpu/src/precompiled/mod.rs",
                     "crates/pil-cpu/src/precompiled/forms.rs",
                     "crates/pil-cpu/src/precompiled/common_forms.rs"]:
            with self.subTest(path=path):
                self.assertIn("forms", ci.classify(["tests/integration/verify_dosbox_cpu.py", path]))

    def test_backend_execution_does_not_imply_form_generation(self):
        paths = ["src/lib.rs", "src/dine_window.rs", "src/host/config.rs",
                 "src/host/console.rs", "crates/pil-pc/src/ne2000.rs",
                 "crates/pil-pc/src/ports.rs", "src/dos/services.rs",
                 "tests/integration/verify_dosbox_cpu.py", "tools/bench.sh", "tests/unit/cpu.rs",
                 "programs/selftest.hex", "tests/unit/host_console.rs"]
        selected = ci.classify(paths)
        self.assertIn("backends", selected)
        self.assertNotIn("forms", selected)

    def test_forms_checks_only_run_on_linux(self):
        workflow = (ROOT / ".github/workflows/full.yml").read_text(encoding="utf-8")
        steps = [step for step in workflow.split("    - id: ")[1:]
                 if "run: cargo run --release --locked -- --emit-precompiled-forms " in step]
        self.assertEqual(len(steps), 2)
        for step in steps:
            self.assertIn("if: runner.os == 'Linux' && (github.event_name == 'schedule' || inputs.forms)", step)
        proof = next(step for step in workflow.split("    - id: ")[1:]
                     if "run: cargo test --locked -p pil --lib backend_proof_" in step)
        self.assertIn("if: (github.event_name == 'schedule' || inputs.backends)", proof)
        self.assertNotIn("runner.os", proof)
        check = (ROOT / ".github/workflows/check.yml").read_text(encoding="utf-8")
        self.assertIn("forms: ${{ steps.diff.outputs.forms }}", check)
        self.assertIn("forms: ${{ needs.changes.outputs.forms == 'true' }}", check)

    def test_dos_changes_do_not_select_instruction_suites(self):
        for path in ["src/dos.rs", "src/dos/services.rs", "crates/pil-pc/src/ports.rs", "crates/pil-bios/src/console.rs", "tests/unit/dos.rs", "programs/dos/fixture.asm"]:
            selected = ci.classify([path])
            self.assertEqual(selected - {"forms"}, {"dos", "frontend", "integration", "library"})
            self.assertNotIn("core", selected)
            self.assertNotIn("backends", selected)
        self.assertIn("core", ci.classify(["src/dos/services.rs", "crates/pil-cpu/src/guest.rs"]))

    def test_standalone_tools_do_not_schedule_cpu_suites(self):
        for path in ["src/bin/pil-files.rs", "tests/integration/verify_containers.py", "programs/unhex.py"]:
            self.assertEqual(ci.classify([path]), {"files"})
        for path in ["benches/execution.rs", "tools/bench.sh", "tools/compare.ps1"]:
            self.assertEqual(ci.classify([path]), {"performance"})

    def test_version_bump_enables_full_verification(self):
        env = {"PR_BASE": "base", "PR_HEAD": "head"}
        with patch.object(ci, "changed_paths", return_value=["Cargo.toml"]):
            for new in ("1.0", "1.1"):
                manifests = ["ancestor", '[package]\nversion="1.0"', f'[package]\nversion="{new}"']
                with patch.object(ci.subprocess, "check_output", side_effect=manifests) as git:
                    selected, exhaustive = ci.select("pull_request", env)
                    self.assertIn("ancestor:Cargo.toml", git.call_args_list[1].args[0])
                    self.assertEqual(exhaustive, new == "1.1")
                    self.assertEqual("performance" in selected, exhaustive)

    def test_no_manifest_change_skips_version_lookup(self):
        with patch.object(ci, "changed_paths", return_value=["tools/bench.sh"]):
            self.assertEqual(ci.select("push", {}), ({"performance"}, False))

    def test_push_version_change_uses_both_push_endpoints(self):
        env = {"BEFORE": "old", "AFTER": "new"}
        with patch.object(ci, "changed_paths", return_value=["Cargo.toml"]):
            manifests = ['[package]\nversion="1.0"', '[package]\nversion="1.1"']
            with patch.object(ci.subprocess, "check_output", side_effect=manifests) as git:
                self.assertEqual(ci.select("push", env), (set(ci.MODULES), True))
                self.assertEqual([c.args[0][-1] for c in git.call_args_list], ["old:Cargo.toml", "new:Cargo.toml"])

    def test_delivery(self):
        for path in ["tools/package.py", "tools/export_runtime.py", "tools/verify_runtime.py", "tools/runtime_filter/src/main.rs", "tests/gui/test_export_runtime.py", "tests/gui/test_build_dine.py"]:
            self.assertEqual(ci.classify([path, "tools/termux_web.html"]), {"frontend", "web", "delivery"})

    def test_runtime_launchers_do_not_select_cpu_oracles_or_benchmarks(self):
        for path in ci.RUNTIME_LAUNCHERS:
            with self.subTest(path=path):
                self.assertEqual(ci.classify([path]), {"frontend", "library", "delivery"})
        self.assertEqual(ci.classify(["tests/ci/test_runtime_startup.py"]), set())

    def test_rendering_and_containers_keep_dos_coverage_without_cpu_suites(self):
        for path in ci.DOS_SUPPORT:
            with self.subTest(path=path):
                self.assertEqual(ci.classify([path]), {"dos", "frontend", "integration", "library"})
        workflow = (ROOT / ".github/workflows/full.yml").read_text(encoding="utf-8")
        self.assertIn("cargo test --locked containers:: -- --show-output", workflow)

    def test_startup_pr_selects_only_its_affected_modules(self):
        paths = ["src/containers.rs", "src/host/session.rs", "src/host/setup.rs",
                 "src/dine_window.rs", "src/dos/live_diagnostics.rs",
                 "tests/unit/containers.rs", "tools/runtime_startup.py",
                 "tests/ci/test_runtime_startup.py", "docs/DOS_CONFIG.md"]
        self.assertEqual(ci.classify(paths), {"dos", "frontend", "integration", "library", "delivery"})
        # Adding a real decoder/compiler change must restore CPU verification.
        for path in ["crates/pil-cpu/src/guest.rs", "src/emit.rs", "crates/pil-cpu/src/precompiled/forms.rs", "isa/i386/add.pil"]:
            with self.subTest(path=path):
                selected = ci.classify([*paths, path])
                self.assertTrue({"core", "backends"}.issubset(selected))

    def test_unknown_and_ci_fail_closed(self):
        for path in ["new/input.dat", ".github/workflows/check.yml", "tools/ci_changes.py"]:
            self.assertEqual(ci.classify([path]), set(ci.MODULES))

    def test_mixed_changes_accumulate(self):
        self.assertEqual(ci.classify(["src/main.rs", "src/bin/pil-files.rs", "tools/package.py", "tools/bench.sh", "tools/termux_web.html"]), set(ci.MODULES) - {"forms"})

    def test_diff_preserves_both_sides_of_rename(self):
        env = {"PR_BASE": "base", "PR_HEAD": "head"}
        with patch.object(ci.subprocess, "run", return_value=subprocess.CompletedProcess([], 0, b"src/old.rs\0docs/new.md\0")) as run:
            self.assertEqual(ci.changed_paths("pull_request", env), ["src/old.rs", "docs/new.md"])
            self.assertIn("--no-renames", run.call_args.args[0])
            self.assertEqual(run.call_args.args[0][-1], "base...head")

    def test_refresh_compares_entire_branch(self):
        with patch.object(ci.subprocess, "run", return_value=subprocess.CompletedProcess([], 0, b"")) as run:
            ci.changed_paths("workflow_dispatch", {"BASE_REF": "dev"})
            self.assertEqual(run.call_args.args[0][-1], "origin/dev...HEAD")

    def test_manual_without_range_requires_full(self):
        with self.assertRaises(ValueError):
            ci.changed_paths("workflow_dispatch", {})


if __name__ == "__main__":
    unittest.main()
