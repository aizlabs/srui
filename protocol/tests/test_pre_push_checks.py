"""Regression tests for actual pushed ranges and focused pre-push execution.

Uses temporary Git repositories and stub toolchains; no product builds or network.
The existing protocol pytest CI job also discovers this unittest suite.
"""
import contextlib
from contextlib import redirect_stderr, redirect_stdout
import importlib.util
import io
import json
import os
from pathlib import Path, PurePosixPath
import shutil
import signal
import subprocess
import sys
import tempfile
import threading
import time
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[2]
SPEC = importlib.util.spec_from_file_location("pre_push_checks", ROOT / "scripts/pre_push_checks.py")
checks = importlib.util.module_from_spec(SPEC)
sys.modules[SPEC.name] = checks
SPEC.loader.exec_module(checks)
ZERO = "0" * 40


class SelectionTests(unittest.TestCase):
    def profiles(self, paths):
        return set(checks.classify(paths))

    def test_app_and_native_changes_do_not_select_core_or_benchmarks(self):
        paths = [
            "apps/srtop/src/source.rs", "apps/srtop/Cargo.toml", "apps/srtop/Cargo.lock",
            checks.NATIVE_TEST, "apps/srtop/README.md",
            checks.PLAN + "/feature-ledger.px002.json",
        ]
        profiles = checks.classify(paths)
        self.assertEqual(set(profiles), {"srtop", "docs", "plan"})
        commands = checks.commands(profiles, paths, [], [], "Darwin")
        argv = [item.argv for item in commands]
        self.assertIn(["bash", "apps/srtop/test.sh"], argv)
        self.assertFalse(any("pre-push-full" in " ".join(command) for command in argv))
        self.assertFalse(any("Benchmarks" in " ".join(command) for command in argv))
        self.assertFalse(any(command[:2] == ["cargo", "test"] for command in argv),
                         "the native entrypoint already runs the app's Rust tests")

    def test_documentation_and_skills_do_not_build_packages(self):
        paths = ["CLAUDE.md", ".agents/skills/process-explorer-orchestrator/SKILL.md"]
        self.assertEqual(self.profiles(paths), {"docs"})
        commands = checks.commands(checks.classify(paths), paths, [], [], "Darwin")
        self.assertEqual([item.name for item in commands], ["skill frontmatter"])

    def test_plan_python_changes_run_validators_and_regressions_without_app_builds(self):
        for name in ("validate_plan.py", "validate_feature_ledger.py",
                     "test_validate_feature_ledger.py"):
            for system in ("Darwin", "Linux"):
                with self.subTest(name=name, system=system):
                    paths = [checks.PLAN + "/" + name]
                    commands = checks.commands(checks.classify(paths), paths, [], [], system)
                    self.assertEqual([item.argv for item in commands], [
                        ["python3", checks.PLAN + "/validate_plan.py"],
                        ["python3", checks.SCRIPT, "--check-ledgers"],
                        ["python3", "-m", "unittest", "discover", "-s", checks.PLAN,
                         "-p", "test_*.py"],
                    ])

    def test_plan_data_changes_only_run_validators(self):
        paths = [checks.PLAN + "/feature-ledger.px002.json"]
        commands = checks.commands(checks.classify(paths), paths, [], [], "Darwin")
        self.assertEqual([item.name for item in commands], [
            "Process Explorer plan", "Process Explorer ledgers",
        ])

    def test_shared_dependencies_and_unknown_code_fall_back_to_full(self):
        for path in ["server-rust/sdk/src/lib.rs", "protocol/srui.proto",
                     "client-macos/RendererAppKit/AppKitRenderer.swift",
                     "client-macos/Package.resolved", "uv.lock",
                     ".github/workflows/ci.yml", "CMakeLists.txt", "new-app/main.py"]:
            with self.subTest(path=path):
                self.assertEqual(self.profiles([path]), {"full"})

    def test_hook_changes_run_the_selector_suite(self):
        commands = checks.commands(checks.classify(sorted(checks.HOOK_FILES)), [], [], [], "Darwin")
        self.assertIn(["python3", "-m", "unittest", "discover", "-s", "protocol/tests",
                       "-p", "test_pre_push_checks.py"], [item.argv for item in commands])
        self.assertFalse(any(item.name == "full repository checks" for item in commands))

    def test_combined_full_profile_does_not_repeat_app_checks(self):
        paths = ["server-rust/sdk/src/lib.rs", "apps/srtop/src/main.rs"]
        commands = checks.commands(checks.classify(paths), paths, [], [], "Darwin")
        self.assertIn(["sh", ".githooks/pre-push-full"], [item.argv for item in commands])
        self.assertNotIn(["bash", "apps/srtop/test.sh"], [item.argv for item in commands])

    def test_linux_uses_rust_and_does_not_claim_appkit(self):
        paths = ["apps/srtop/src/main.rs"]
        commands = checks.commands(checks.classify(paths), paths, [], [], "Linux")
        self.assertIn(["cargo", "test", "--locked", "--manifest-path", "apps/srtop/Cargo.toml"],
                      [item.argv for item in commands])
        self.assertNotIn(["bash", "apps/srtop/test.sh"], [item.argv for item in commands])

    def test_demo_package_is_checked_with_the_app_on_both_systems(self):
        # PX-025: apps/srtop/demo is its own Cargo package, so the app profile names it.
        fmt = ["cargo", "fmt", "--manifest-path", checks.DEMO_MANIFEST, "-p", "srtop-demo", "--check"]
        clippy = ["cargo", "clippy", "--locked", "--manifest-path", checks.DEMO_MANIFEST,
                  "--all-targets", "--", "-D", "warnings"]
        test = ["cargo", "test", "--locked", "--manifest-path", checks.DEMO_MANIFEST,
                "--no-fail-fast"]
        srtop_test = ["cargo", "test", "--locked", "--manifest-path", "apps/srtop/Cargo.toml"]
        for path in ("apps/srtop/demo/src/relay.rs", "apps/srtop/src/main.rs"):
            self.assertEqual(self.profiles([path]), {"srtop"})
            for system in ("Darwin", "Linux"):
                with self.subTest(path=path, system=system):
                    argv = [item.argv for item in
                            checks.commands(checks.classify([path]), [path], [], [], system)]
                    self.assertIn(fmt, argv)
                    self.assertIn(clippy, argv)
                    if system == "Darwin":
                        # apps/srtop/test.sh runs the demo tests after building srtop.
                        self.assertIn(["bash", "apps/srtop/test.sh"], argv)
                        self.assertNotIn(test, argv)
                    else:
                        # After srtop's tests, which build the binary the scenarios drive.
                        self.assertGreater(argv.index(test), argv.index(srtop_test))

    def test_linux_native_changes_select_syntax_check_only_when_needed(self):
        paths = [checks.NATIVE_TEST]
        commands = checks.commands(checks.classify(paths), paths, [], [], "Linux")
        parsers = [item for item in commands if item.argv[-1] == checks.NATIVE_TEST]
        self.assertEqual(len(parsers), 1)
        self.assertIn("swiftc -frontend -parse", parsers[0].argv[2])
        for system, paths in (("Darwin", [checks.NATIVE_TEST]),
                              ("Linux", ["apps/srtop/src/main.rs"])):
            commands = checks.commands(checks.classify(paths), paths, [], [], system)
            self.assertFalse(any("swiftc" in " ".join(item.argv) for item in commands))

    def test_malformed_hook_input_is_rejected(self):
        for text in ["\n", "one two", f"ref $(touch) ref {ZERO}", f"ref {'a'*39} ref {ZERO}"]:
            with self.subTest(text=text):
                self.assertRaises(checks.CheckError, checks.pushed_updates, text)
        self.assertEqual(checks.pushed_updates(""), [])


class GitFixture(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix="srui-pre-push-test-")
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.repo = self.root / "repo"
        self.repo.mkdir()
        self.git("init", "-q", "--initial-branch=main")
        self.git("config", "user.name", "Pre-push test")
        self.git("config", "user.email", "pre-push@example.invalid")
        self.git("config", "commit.gpgsign", "false")
        self.git("config", "core.hooksPath", ".githooks")
        self.write("README.md", "# Fixture\n")
        self.base = self.save()
        self.git("update-ref", "refs/remotes/origin/main", self.base)

    def git(self, *args):
        return checks.git(self.repo, *args)

    def write(self, name, text):
        path = self.repo / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text)
        return path

    def save(self):
        self.git("add", "--all")
        self.git("commit", "-qm", "fixture")
        return self.git("rev-parse", "HEAD")

    def plan(self, head=None, old=ZERO, system="Darwin"):
        return checks.make_plan(self.repo, [("refs/heads/work", head or self.git("rev-parse", "HEAD"),
                                            "refs/heads/work", old)], "origin", system)

    def test_new_branch_uses_committed_diff_even_when_worktree_is_clean(self):
        self.write("apps/srtop/src/main.rs", "// app\n")
        head = self.save()
        self.assertEqual(self.git("status", "--porcelain"), "")
        plan = self.plan(head)
        self.assertEqual(plan.ranges, [(self.base, head)])
        self.assertEqual(plan.paths, ["apps/srtop/src/main.rs"])
        self.assertEqual(set(plan.profiles), {"srtop"})

    def test_existing_branch_uses_advertised_remote_tip(self):
        self.write("server-rust/sdk/src/lib.rs", "// already pushed\n")
        old = self.save()
        self.write("apps/srtop/src/main.rs", "// newly pushed\n")
        head = self.save()
        plan = self.plan(head, old)
        self.assertEqual(plan.ranges, [(old, head)])
        self.assertEqual(set(plan.profiles), {"srtop"})

    def test_code_renamed_to_markdown_still_requires_full(self):
        self.write("server-rust/sdk/src/lib.rs", "// code\n")
        old = self.save()
        self.git("mv", "server-rust/sdk/src/lib.rs", "README-renamed.md")
        plan = self.plan(self.save(), old)
        self.assertIn("server-rust/sdk/src/lib.rs", plan.paths)
        self.assertEqual(set(plan.profiles), {"full", "docs"})

    def test_force_push_includes_removed_shared_code(self):
        self.write("server-rust/sdk/src/lib.rs", "// remote-only code\n")
        old = self.save()
        plan = self.plan(self.base, old)
        self.assertIn("server-rust/sdk/src/lib.rs", plan.paths)
        self.assertIn("full", plan.profiles)

    def test_unknown_remote_base_falls_back_to_full(self):
        self.git("update-ref", "-d", "refs/remotes/origin/main")
        plan = self.plan()
        self.assertIn("full", plan.profiles)
        self.assertIn("Unresolved comparison base", plan.profiles["full"][0])
        self.assertIn(["sh", ".githooks/pre-push-full"], [item.argv for item in plan.checks])

    def test_deleted_refs_need_no_tests(self):
        plan = checks.make_plan(self.repo, [("(delete)", ZERO, "refs/heads/old", self.base)], "origin", "Darwin")
        self.assertEqual(plan.targets, [])
        self.assertEqual(plan.checks, [])

    def test_multiple_refs_union_their_changes(self):
        self.write("apps/srtop/src/main.rs", "// app\n")
        middle = self.save()
        self.write("README.md", "# Updated fixture\n")
        head = self.save()
        plan = checks.make_plan(self.repo, [
            ("refs/heads/a", head, "refs/heads/a", self.base),
            ("refs/heads/b", head, "refs/heads/b", middle),
        ], "origin", "Darwin")
        self.assertEqual(set(plan.profiles), {"docs", "srtop"})
        self.assertEqual(sum(item.argv == ["bash", "apps/srtop/test.sh"] for item in plan.checks), 1)

    def test_wrong_or_dirty_checkout_is_rejected(self):
        self.write("README.md", "# Updated\n")
        head = self.save()
        self.assertRaises(checks.CheckError, checks.require_candidate, self.repo, [self.base])
        self.assertRaises(checks.CheckError, checks.require_candidate, self.repo, [self.base, head])
        self.write("README.md", "# Uncommitted\n")
        self.assertRaises(checks.CheckError, checks.require_candidate, self.repo, [head])

    def test_untracked_source_is_rejected(self):
        self.write("apps/srtop/tests/untracked.rs", "// could affect tests\n")
        self.assertRaises(checks.CheckError, checks.require_candidate, self.repo, [self.base])

    def test_nul_separated_paths_preserve_spaces_and_newlines(self):
        self.write("docs/space name\nsecond.md", "# Example\n")
        plan = self.plan(self.save())
        self.assertEqual(plan.paths, ["docs/space name\nsecond.md"])
        self.assertEqual(set(plan.profiles), {"docs"})

    def test_runner_stops_after_failure(self):
        marker = self.root / "must-not-run"
        plan = checks.Plan([self.base], [], [], {}, [
            checks.Check("failure", [sys.executable, "-c", "raise SystemExit(7)"]),
            checks.Check("later", [sys.executable, "-c",
                                  f"from pathlib import Path; Path({str(marker)!r}).touch()"]),
        ], [])
        with redirect_stdout(io.StringIO()), redirect_stderr(io.StringIO()):
            self.assertEqual(checks.run_plan(self.repo, plan), 1)
        self.assertFalse(marker.exists())

    def test_runner_rejects_source_mutated_by_a_check(self):
        plan = checks.Plan([self.base], [], [], {}, [
            checks.Check("mutation", [sys.executable, "-c",
                "from pathlib import Path; Path('README.md').write_text('changed')"]),
        ], [])
        with redirect_stdout(io.StringIO()):
            self.assertRaises(checks.CheckError, checks.run_plan, self.repo, plan)

    def test_preview_reads_the_named_revision_without_requiring_checkout(self):
        self.write("apps/srtop/src/main.rs", "// app\n")
        self.save()
        result = subprocess.run(
            [sys.executable, str(ROOT / checks.SCRIPT), "--base", self.base, "--json"],
            cwd=self.repo, check=True, capture_output=True, text=True,
        )
        self.assertEqual(set(json.loads(result.stdout)["profiles"]), {"srtop"})

    def test_plain_document_push_only_checks_whitespace(self):
        self.write("README.md", 'Use ' + chr(96) + '[x](missing.md)' + chr(96)
                   + ' as syntax.\n\n[guide](absent.md "Guide title")\n')
        plan = self.plan(self.save())
        self.assertEqual([item.name for item in plan.checks], ["whitespace"])
        with redirect_stdout(io.StringIO()):
            self.assertEqual(checks.run_plan(self.repo, plan), 0)

    def test_linux_native_syntax_failure_blocks_push_and_deleted_file_is_skipped(self):
        self.write(checks.NATIVE_TEST, "func broken( {\n")
        head = self.save()
        plan = self.plan(head, system="Linux")
        parser = next(item for item in plan.checks if item.argv[-1] == checks.NATIVE_TEST)
        bin_dir = self.root / "bin"
        bin_dir.mkdir()
        swiftc = bin_dir / "swiftc"
        swiftc.write_text('#!/bin/sh\n[ "$1" = "-frontend" ] && [ "$2" = "-parse" ] || exit 99\nexit 7\n')
        swiftc.chmod(0o755)
        parser_plan = checks.Plan([head], [], [], {}, [parser], [])
        with patch.dict(os.environ, PATH=str(bin_dir) + os.pathsep + os.environ["PATH"]):
            with redirect_stdout(io.StringIO()), redirect_stderr(io.StringIO()):
                self.assertEqual(checks.run_plan(self.repo, parser_plan), 1)
                self.git("rm", checks.NATIVE_TEST)
                deleted = self.save()
                parser_plan.targets = [deleted]
                self.assertEqual(checks.run_plan(self.repo, parser_plan), 0)

    def test_inherited_git_context_cannot_redirect_fixture_operations(self):
        foreign = self.root / "foreign"
        foreign.mkdir()
        checks.git(foreign, "init", "-q")
        before = (foreign / ".git/config").read_bytes()
        inherited = {
            "GIT_DIR": str(foreign / ".git"),
            "GIT_COMMON_DIR": str(foreign / ".git"),
            "GIT_WORK_TREE": str(foreign),
            "GIT_INDEX_FILE": str(foreign / ".git/index"),
            "GIT_IMPLICIT_WORK_TREE": "0",
        }
        with patch.dict(os.environ, inherited):
            self.assertEqual(self.git("rev-parse", "HEAD"), self.base)
            self.git("config", "test.isolation", "yes")
            plan = checks.Plan([self.base], [], [], {}, [
                checks.Check("environment", [sys.executable, "-c",
                    "import os; assert not any(k in os.environ for k in "
                    "('GIT_DIR', 'GIT_COMMON_DIR', 'GIT_WORK_TREE', 'GIT_INDEX_FILE', 'GIT_IMPLICIT_WORK_TREE'))"]),
            ], [])
            with redirect_stdout(io.StringIO()):
                self.assertEqual(checks.run_plan(self.repo, plan), 0)
        self.assertEqual((foreign / ".git/config").read_bytes(), before)
        self.assertFalse((foreign / ".git/index").exists())

    def test_real_git_push_invokes_focused_hook(self):
        # Install the production wrapper/selector and exact app test entrypoint
        # into a disposable repo, with fake toolchains that only record argv.
        for name in (".githooks/pre-push", checks.SCRIPT, "apps/srtop/test.sh"):
            destination = self.repo / name
            destination.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(ROOT / name, destination)
        (self.repo / ".githooks/pre-push").chmod(0o755)
        self.write("scripts/check-test-process-stdio.sh", "#!/bin/sh\nexit 0\n")
        # PX-026: test.sh runs the isolated endpoint check and the client listener gate; the
        # stubs record that the srtop profile reaches them.
        # PX-026-G01: test.sh also sweeps leaked fixture servers first and runs the R1 package
        # self-tests; stub both so the fixture carries every script test.sh invokes.
        # PX-073-G05: test.sh also runs the R-Dashboard checklist session's client-check
        # self-test; stub it too.
        for script in ("scripts/run-px026-isolated-endpoint-check.sh",
                       "scripts/check-client-no-listener-api.sh",
                       "scripts/reap-test-servers.sh",
                       "apps/srtop/r1/selftest.sh",
                       "apps/srtop/rdash/selftest.sh"):
            self.write(script, "#!/bin/sh\nprintf '%s\\n' \"$0\" >> \"$SRUI_HOOK_TEST_LOG\"\n")
        self.write(".githooks/pre-push-full", "#!/bin/sh\nexit 99\n")
        self.write("apps/srtop/src/main.rs", "// base\n")
        self.save()
        bare = self.root / "remote.git"
        subprocess.run(["git", "clone", "--bare", "-q", str(self.repo), str(bare)], check=True)
        self.git("remote", "add", "origin", str(bare))
        self.git("fetch", "-q", "origin")
        self.git("switch", "-qc", "codex/app-change")
        self.write("apps/srtop/src/main.rs", "// changed app\n")
        self.save()
        bin_dir = self.root / "bin"
        bin_dir.mkdir()
        log = self.root / "toolchain.log"
        stub = "#!/bin/sh\nprintf '%s %s\\n' \"$0\" \"$*\" >> \"$SRUI_HOOK_TEST_LOG\"\n"
        for name in ("cargo", "swift"):
            path = bin_dir / name
            path.write_text(stub)
            path.chmod(0o755)
        env = dict(os.environ, PATH=str(bin_dir) + os.pathsep + os.environ["PATH"],
                   SRUI_HOOK_TEST_LOG=str(log))
        result = subprocess.run(["git", "push", "-u", "origin", "codex/app-change"],
                                cwd=self.repo, env=env, capture_output=True, text=True)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn("Profile srtop:", result.stdout)
        self.assertNotIn("Profile full:", result.stdout)
        executed = log.read_text()
        self.assertIn("fmt --manifest-path apps/srtop/Cargo.toml", executed)
        self.assertIn("clippy --locked --manifest-path apps/srtop/Cargo.toml", executed)
        self.assertIn("test --locked --manifest-path apps/srtop/Cargo.toml", executed)
        self.assertIn("fmt --manifest-path apps/srtop/demo/Cargo.toml -p srtop-demo --check", executed)
        self.assertIn("clippy --locked --manifest-path apps/srtop/demo/Cargo.toml", executed)
        self.assertIn("test --locked --manifest-path apps/srtop/demo/Cargo.toml --no-fail-fast",
                      executed)
        self.assertNotIn("Benchmarks", executed)
        if sys.platform == "darwin":
            # Only the macOS srtop profile runs apps/srtop/test.sh (and so these scripts).
            self.assertIn("scripts/run-px026-isolated-endpoint-check.sh", executed)
            self.assertIn("scripts/check-client-no-listener-api.sh", executed)
            self.assertIn("apps/srtop/rdash/selftest.sh", executed)
        self.assertEqual(subprocess.check_output(
            ["git", "--git-dir", str(bare), "rev-parse", "refs/heads/codex/app-change"],
            text=True).strip(), self.git("rev-parse", "HEAD"))


# Runs checks.guarded_run with a stub runner, so the single-flight behaviour is proved
# without the real multi-minute cargo/SwiftPM checks. Every lock transition is appended
# to one shared log; time.monotonic is system-wide, so the stamps order across processes.
# A hook run whose single check is a long-running script, driven through the real
# `run_plan` so the child is spawned exactly as a cargo or SwiftPM check would be.
def nested_group_wrapper(marker: Path) -> str:
    """A check whose own child sits in a *separate* process group, like the real one.

    `scripts/run-swift-tests.sh` gets that shape from `set -m`, but a fixture cannot
    lean on shell job control: `/bin/sh` is dash on Ubuntu, and with no controlling tty
    it prints `set: can't access tty; job control turned off` and leaves the background
    job in the wrapper's *own* group. Measured in `ubuntu:24.04` - dash reports the job
    and the wrapper in one group, bash gives the job its own - so the shell fixture
    staged nothing on Linux while passing on macOS, where `/bin/sh` is bash. `setpgid`
    asks the kernel directly and depends on no shell at all.

    The nested child is handed DEVNULL so it cannot hold the hook's stdout/stderr pipes
    open: a leak that inherits them turns the test's wait into an EOF wedge instead of
    the assertion it is trying to make.

    It reports its *own* group as well as the child's pid, because that is what a test
    has to compare against to know the fixture staged anything. Comparing the child to
    the **hook's** group proved nothing: `run_check` already starts the check in a
    session of its own, so the child differs from the hook's group whether or not it
    was ever moved into a group of its own.
    """
    return (
        "import os, subprocess\n"
        "child = subprocess.Popen(['sleep', '60'], stdin=subprocess.DEVNULL,\n"
        "                         stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,\n"
        "                         preexec_fn=lambda: os.setpgid(0, 0))\n"
        f"open({str(marker)!r}, 'w').write('%d %d' % (child.pid, os.getpgid(0)))\n"
        "child.wait()\n"
    )


SIGNAL_HELPER = '''
import importlib.util, sys
from pathlib import Path

spec = importlib.util.spec_from_file_location("pre_push_checks", sys.argv[1])
checks = importlib.util.module_from_spec(spec)
sys.modules[spec.name] = checks
spec.loader.exec_module(checks)

# argv[3:] so a check can be an interpreter plus a script, not only an executable.
repo, argv = Path(sys.argv[2]), sys.argv[3:]
plan = checks.Plan([], [], [], {}, [checks.Check("slow", argv, builds=True)], [])
raise SystemExit(checks.guarded_run(repo, plan, timeout=30, poll=0.02))
'''

LOCK_HELPER = '''
import importlib.util, os, sys, time
from pathlib import Path

spec = importlib.util.spec_from_file_location("pre_push_checks", sys.argv[1])
checks = importlib.util.module_from_spec(spec)
sys.modules[spec.name] = checks
spec.loader.exec_module(checks)

repo, log = Path(sys.argv[2]), Path(sys.argv[3])
hold, timeout = float(sys.argv[4]), float(sys.argv[5])

def record(event):
    with log.open("a") as handle:
        handle.write("%s %d %d\\n" % (event, os.getpid(), time.monotonic_ns()))

def runner(_repo, _plan):
    record("enter")
    time.sleep(hold)
    record("exit")
    return 0

# A plan with a check that *builds*, because only such a plan takes the lock: one that
# builds nothing bypasses it deliberately (see `guarded_run`), and staging a docs-only
# or empty plan here would make every serialization assertion below pass without a lock
# existing at all. `argv` is never executed, since `runner` is stubbed.
empty = len(sys.argv) > 6 and sys.argv[6] == '--no-checks'
stub = [] if empty else [checks.Check('stub', ['true'], builds=True)]
plan = checks.Plan([], [], [], {}, stub, [])
raise SystemExit(checks.guarded_run(repo, plan, runner=runner, timeout=timeout, poll=0.02))
'''


class SingleFlightTests(unittest.TestCase):
    """One hook run at a time: concurrent pushes used to deadlock in the build directory."""

    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix="srui-pre-push-lock-")
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.repo = self.root / "repo"
        self.repo.mkdir()
        for args in (("init", "-q", "--initial-branch=main"),
                     ("config", "user.name", "Pre-push test"),
                     ("config", "user.email", "pre-push@example.invalid"),
                     ("config", "commit.gpgsign", "false")):
            checks.git(self.repo, *args)
        (self.repo / "README.md").write_text("# Fixture\n")
        checks.git(self.repo, "add", "--all")
        checks.git(self.repo, "commit", "-qm", "fixture")
        self.helper = self.root / "lock_helper.py"
        self.helper.write_text(LOCK_HELPER)
        self.log = self.root / "lock.log"
        self.log.touch()

    def spawn(self, hold, timeout, repo=None, checks_planned=True):
        repo = self.repo if repo is None else repo
        process = subprocess.Popen(
            [sys.executable, str(self.helper), str(ROOT / checks.SCRIPT), str(repo),
             str(self.log), str(hold), str(timeout)]
            + ([] if checks_planned else ["--no-checks"]),
            cwd=str(repo), stdin=subprocess.DEVNULL,
            stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True,
        )
        self.addCleanup(self.reap, process)
        return process

    def reap(self, process):
        if process.poll() is None:
            process.kill()
        try:
            process.communicate(timeout=30)
        except (subprocess.TimeoutExpired, ValueError):
            pass

    def events(self):
        entries = []
        for line in self.log.read_text().splitlines():
            event, pid, stamp = line.split()
            entries.append((event, int(pid), int(stamp)))
        return entries

    def nested_report(self, marker):
        """The nested pid and its wrapper's process group, once the fixture reports both."""
        fields = marker.read_text().split()
        if len(fields) != 2:
            return None
        return int(fields[0]), int(fields[1])

    def state_of(self, pid):
        """The process's state letter, empty when it is gone from the table."""
        row = subprocess.run(["ps", "-o", "state=", "-p", str(pid)],
                             stdout=subprocess.PIPE, text=True, check=False)
        return row.stdout.strip()

    def assertNotRunning(self, pid, message):
        """Assert `pid` is no longer a running process.

        Not `os.kill(pid, 0)`: that succeeds for a **zombie** on both platforms, so
        where pid 1 does not reap an orphan immediately -- a container whose pid 1 is
        a plain shell, which is where CI runs -- a correctly killed child still
        answers. The state column is the same evidence `live_group_members` uses, and
        an uncollected exit status is not a process using the build directory.
        """
        state = self.state_of(pid)
        self.assertTrue(state == "" or state.startswith("Z"),
                        f"{message} (pid {pid} is in state {state!r})")

    def await_holder(self, process):
        deadline = time.monotonic() + 30
        while time.monotonic() < deadline:
            if any(event == "enter" for event, _pid, _stamp in self.events()):
                return
            self.assertIsNone(process.poll(), "the holder exited before taking the lock")
            time.sleep(0.02)
        self.fail("the holder never reported entering the checks")

    def test_concurrent_invocations_serialize_instead_of_overlapping(self):
        holder = self.spawn(hold=1.0, timeout=30)
        self.await_holder(holder)
        waiter = self.spawn(hold=0.0, timeout=60)
        for process in (holder, waiter):
            stdout, stderr = process.communicate(timeout=120)
            self.assertEqual(process.returncode, 0, stdout + stderr)
        events = self.events()
        self.assertEqual([event for event, _pid, _stamp in events],
                         ["enter", "exit", "enter", "exit"], events)
        self.assertEqual({pid for _event, pid, _stamp in events}, {holder.pid, waiter.pid})
        first_exit = next(stamp for event, pid, stamp in events
                          if event == "exit" and pid == holder.pid)
        second_enter = next(stamp for event, pid, stamp in events
                            if event == "enter" and pid == waiter.pid)
        self.assertGreaterEqual(
            second_enter, first_exit,
            "the second push ran its checks while the first still held the lock")

    def test_a_signalled_hook_stops_its_check_before_releasing_the_lock(self):
        """The lock must outlive the build it was taken for.

        `git` signals the hook, not its process group. A check left running after the
        hook exits keeps writing to the shared build directory while the lock is
        already gone, and the next push then acquires the lock and starts a second
        build into it - the overlap this mechanism exists to prevent.
        """
        marker = self.root / "check.pid"
        script = self.root / "slow_check.sh"
        script.write_text(
            "#!/bin/sh\n"
            f"printf '%s' \"$$\" > {marker}\n"
            "sleep 60\n"
        )
        script.chmod(0o755)
        helper = self.root / "signal_helper.py"
        helper.write_text(SIGNAL_HELPER)
        hook = subprocess.Popen(
            [sys.executable, str(helper), str(ROOT / checks.SCRIPT), str(self.repo),
             str(script)],
            cwd=str(self.repo), stdin=subprocess.DEVNULL,
            stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True,
        )
        self.addCleanup(self.reap, hook)

        deadline = time.monotonic() + 30
        while not marker.exists():
            self.assertIsNone(hook.poll(), "the hook exited before running its check")
            self.assertLess(time.monotonic(), deadline, "the check never started")
            time.sleep(0.02)
        child = int(marker.read_text())
        os.kill(child, 0)  # Running, and ours to observe.

        os.kill(hook.pid, signal.SIGTERM)  # The hook alone, exactly as git does.
        stdout, stderr = hook.communicate(timeout=60)
        self.assertNotEqual(hook.returncode, 0, stdout + stderr)

        # By the time the hook is gone - and so by the time the lock is free - the
        # check must be gone too. No sleep here on purpose: a grace period would let
        # the assertion pass for a build that is merely slow to notice.
        self.assertNotRunning(child, "the check outlived the hook that held the lock")

    def test_a_nested_process_group_is_stopped_with_the_check(self):
        """A wrapper's own process group must not outlive the lock either.

        `scripts/run-swift-tests.sh` puts `swift test` in a *new* process group with
        `set -m`, so signalling the check's group does not reach it. That is the real
        shape of the macOS full hook, and the shape this reproduces: killing the
        directly spawned shell is not enough, because the build is one group boundary
        further in.
        """
        marker = self.root / "nested.pid"
        script = self.root / "wrapper.py"
        script.write_text(nested_group_wrapper(marker))
        helper = self.root / "signal_helper.py"
        helper.write_text(SIGNAL_HELPER)
        hook = subprocess.Popen(
            [sys.executable, str(helper), str(ROOT / checks.SCRIPT), str(self.repo),
             sys.executable, str(script)],
            cwd=str(self.repo), stdin=subprocess.DEVNULL,
            stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True,
        )
        self.addCleanup(self.reap, hook)

        deadline = time.monotonic() + 30
        while not marker.exists() or self.nested_report(marker) is None:
            self.assertIsNone(hook.poll(), "the hook exited before the wrapper started")
            self.assertLess(time.monotonic(), deadline, "the nested job never started")
            time.sleep(0.02)
        nested, wrapper_group = self.nested_report(marker)
        os.kill(nested, 0)
        # Against the *wrapper's* group, not the hook's: the check already leads a
        # session of its own, so the hook's group differs either way and comparing
        # against it passed whether or not the nested job was ever moved anywhere.
        self.assertNotEqual(os.getpgid(nested), wrapper_group,
                            "the fixture must put the nested job in its own group")

        os.kill(hook.pid, signal.SIGTERM)
        # Wait on the hook's *state*, not on `communicate`. Anything the check leaves
        # behind that inherited this Popen's stdout/stderr pipes holds them open, and
        # `communicate` blocks on EOF until it dies -- the swift-test wedge in
        # miniature. Waiting there first made a leak surface as a 60-second
        # `TimeoutExpired` instead of as the assertion below, which is both slower and
        # a worse diagnostic than the defect deserves: the invariant is that nothing the
        # check started outlives the lock. (The fixture hands its nested job DEVNULL, so
        # that one cannot be what holds them.)
        deadline = time.monotonic() + 30
        while self.state_of(hook.pid) not in ("", "Z"):
            self.assertLess(time.monotonic(), deadline, "the hook never exited")
            time.sleep(0.02)
        self.assertNotRunning(nested, "a nested process group outlived the lock")

        # Only now, and tolerantly: the pipes are free once the leak is gone, and by this
        # point the assertion that matters has already been made.
        try:
            stdout, stderr = hook.communicate(timeout=30)
        except subprocess.TimeoutExpired:
            hook.kill()
            stdout, stderr = "", ""
        self.assertNotEqual(hook.returncode, 0, stdout + stderr)

    def test_a_drained_check_costs_no_second_grace_window_and_no_stale_signal(self):
        """A check that dies on SIGTERM must end the stop, not start a SIGKILL pass.

        Two consequences of getting this wrong, both asserted here: every interrupted
        push burns both grace windows, and the later pass aims SIGKILL at a pid that
        `Popen` has already reaped -- a number the kernel is free to have reissued to
        an unrelated process of this user.
        """
        script = self.root / "quick_check.sh"
        script.write_text("#!/bin/sh\nsleep 60\n")
        script.chmod(0o755)
        signals = []
        real_kill, real_killpg = os.kill, os.killpg

        def record_kill(pid, sig):
            signals.append(("kill", pid, sig))
            return real_kill(pid, sig)

        def record_killpg(pgid, sig):
            signals.append(("killpg", pgid, sig))
            return real_killpg(pgid, sig)

        started = time.monotonic()
        with patch.object(checks.os, "kill", record_kill), \
             patch.object(checks.os, "killpg", record_killpg):
            thread = threading.Thread(target=checks.run_check, args=([str(script)], self.repo))
            thread.start()
            deadline = time.monotonic() + 30
            while checks._active_check is None:
                self.assertLess(time.monotonic(), deadline, "the check never registered")
                time.sleep(0.01)
            root = checks._active_check.pid
            checks.stop_active_check(grace=5.0)
            elapsed = time.monotonic() - started
            thread.join(timeout=30)

        self.assertLess(elapsed, 5.0,
                        f"the stop burned a grace window for a check that died: {elapsed:.2f}s")
        self.assertNotIn(signal.SIGKILL, [sig for _kind, _target, sig in signals],
                         f"SIGKILL was sent to a check that had already gone: {signals}")
        self.assertNotIn(("kill", root, signal.SIGTERM), signals,
                         "the root pid was signalled by number; after reaping it may be reused")
        self.assertNotIn(("kill", root, signal.SIGKILL), signals,
                         "the root pid was signalled by number; after reaping it may be reused")
        self.assertNotRunning(root, "the check survived the stop")

    def test_a_zombie_in_the_group_does_not_count_as_a_live_member(self):
        """An uncollected exit status is not a process still using the build directory.

        A zombie holds no resources and cannot be signalled, so counting one keeps the
        drain from ever succeeding: the stop burns its grace window and escalates to
        SIGKILL against something that has already gone.
        """
        # A Python parent, not a shell: `sh` reaps its background jobs on SIGCHLD, so
        # it leaves no zombie to observe. This one forks and deliberately never waits.
        marker = self.root / "zombie.pid"
        script = self.root / "leaves_a_zombie.py"
        script.write_text(
            "import os, sys, time\n"
            "pid = os.fork()\n"
            "if pid == 0:\n"
            "    os._exit(0)\n"
            f"open({str(marker)!r}, 'w').write(str(pid))\n"
            "time.sleep(60)\n"
        )
        child = subprocess.Popen([sys.executable, str(script)], stdin=subprocess.DEVNULL,
                                 stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                                 start_new_session=True)
        self.addCleanup(self.reap, child)

        deadline = time.monotonic() + 30
        while not marker.exists() or not marker.read_text().strip():
            self.assertLess(time.monotonic(), deadline, "the fixture never reported its child")
            time.sleep(0.02)
        zombie = int(marker.read_text())

        # Wait for it to actually be a zombie: still in the table, state Z.
        def state_of(pid):
            row = subprocess.run(["ps", "-o", "state=", "-p", str(pid)],
                                 stdout=subprocess.PIPE, text=True, check=False)
            return row.stdout.strip()

        while not state_of(zombie).startswith("Z"):
            self.assertLess(time.monotonic(), deadline, f"never became a zombie: {state_of(zombie)!r}")
            time.sleep(0.02)

        members = checks.live_group_members({child.pid})
        self.assertIn(child.pid, members, "the live shell must count as a member")
        self.assertNotIn(zombie, members, "a zombie was counted as a live group member")

    def test_an_unreadable_process_table_is_not_an_empty_one(self):
        """Enumeration failure must not read as "the build has finished".

        A failed `ps` returns empty stdout. Parsed as an empty process table it ends
        the drain, and the lock is released over a check that may still be writing to
        the shared build directory.
        """
        for failure in (lambda *a, **k: subprocess.CompletedProcess(a, 1, "", ""),
                        lambda *a, **k: (_ for _ in ()).throw(
                            subprocess.TimeoutExpired("ps", 10)),
                        lambda *a, **k: (_ for _ in ()).throw(FileNotFoundError("ps"))):
            with patch.object(checks.subprocess, "run", failure):
                self.assertIsNone(checks.process_listing("pid=,pgid="))
                self.assertIsNone(checks.check_process_tree(os.getpid()))
                self.assertIsNone(checks.live_group_members({os.getpgrp()}))

    def test_a_check_is_stopped_even_when_the_process_table_cannot_be_read(self):
        """The group the check leads is known without any snapshot, so it is still
        signalled; and an unreadable table never ends the wait early."""
        script = self.root / "blind_check.sh"
        script.write_text("#!/bin/sh\nsleep 60\n")
        script.chmod(0o755)
        real_run = subprocess.run

        def ps_fails(argv, *args, **kwargs):
            if argv and argv[0] == "ps":
                return subprocess.CompletedProcess(argv, 1, "", "")
            return real_run(argv, *args, **kwargs)

        thread = threading.Thread(target=checks.run_check, args=([str(script)], self.repo))
        thread.start()
        deadline = time.monotonic() + 30
        while checks._active_check is None:
            self.assertLess(time.monotonic(), deadline, "the check never registered")
            time.sleep(0.01)
        root = checks._active_check.pid
        with patch.object(checks.subprocess, "run", ps_fails):
            unverified = checks.stop_active_check(grace=1.0)
        thread.join(timeout=30)
        self.assertNotRunning(root, "the check survived a stop that could not enumerate")
        # It killed what it knew and then said it could not vouch for the result, which
        # is what makes the next push refuse rather than build into the same directory.
        self.assertIn(root, unverified,
                      "an unenumerable stop must report the group it could not verify")

    def test_only_groups_with_a_live_member_are_reported(self):
        """Per group, not in aggregate.

        When a check owns several groups and one drains while another runs, signalling
        every accumulated group again would aim the escalation at a group whose leader
        pid may since have been reissued - the pid-reuse hazard one level up. The stop
        loop signals exactly the keys this returns.
        """
        live = subprocess.Popen(["sleep", "60"], stdin=subprocess.DEVNULL,
                                stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                                start_new_session=True)
        self.addCleanup(self.reap, live)
        drained = subprocess.Popen(["true"], stdin=subprocess.DEVNULL,
                                   stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                                   start_new_session=True)
        drained.wait()

        by_group = checks.live_groups({live.pid, drained.pid})
        self.assertIsNotNone(by_group)
        self.assertIn(live.pid, by_group, "a group with a live member must be reported")
        self.assertNotIn(drained.pid, by_group,
                         "a drained group must not be signalled again; its pid may be reused")

    def test_a_drained_group_is_never_signalled_again(self):
        """The stop loop signals only groups with a live member *now*.

        A group that has drained may have had its leader pid reissued by the kernel, so
        signalling it again on the escalation pass can kill an unrelated group of this
        user. Staged by discovering a group whose only member has already exited.
        """
        stale = subprocess.Popen(["true"], stdin=subprocess.DEVNULL,
                                 stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                                 start_new_session=True)
        stale.wait()
        script = self.root / "two_group_check.sh"
        script.write_text("#!/bin/sh\nsleep 60\n")
        script.chmod(0o755)
        signalled = []
        real_killpg = os.killpg

        def record_killpg(pgid, sig):
            signalled.append(pgid)
            return real_killpg(pgid, sig)

        thread = threading.Thread(target=checks.run_check, args=([str(script)], self.repo))
        thread.start()
        deadline = time.monotonic() + 30
        while checks._active_check is None:
            self.assertLess(time.monotonic(), deadline, "the check never registered")
            time.sleep(0.01)
        root = checks._active_check.pid
        with patch.object(checks, "check_process_tree",
                          lambda pid: ({pid}, {pid, stale.pid})), \
             patch.object(checks.os, "killpg", record_killpg):
            checks.stop_active_check(grace=1.0)
        thread.join(timeout=30)

        self.assertIn(root, signalled, "the live group must still be signalled")
        self.assertNotIn(stale.pid, signalled,
                         "a drained group was signalled again; its pid may have been reused")
        self.assertNotRunning(root, "the check survived the stop")

    def test_a_push_is_refused_while_an_unverified_stop_is_recorded(self):
        """Mutual exclusion has to survive the death of the process holding the lock.

        flock is released when the process dies - that is what makes it crash-safe - so
        a stop that could not prove its build had finished records the fact instead, and
        the next push refuses rather than building into the same directory on trust.
        """
        live = subprocess.Popen(["sleep", "60"], stdin=subprocess.DEVNULL,
                                stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                                start_new_session=True)
        self.addCleanup(self.reap, live)
        stderr = io.StringIO()
        with redirect_stderr(stderr):
            checks.record_unverified_stop(self.repo, {live.pid})
        self.assertTrue(checks.unverified_path(self.repo).exists())

        ran = []
        plan = checks.Plan([], [], [], {}, [checks.Check("stub", ["true"], builds=True)], [])
        with redirect_stderr(stderr):
            status = checks.guarded_run(self.repo, plan, runner=lambda *_: ran.append(1) or 0,
                                        timeout=5, poll=0.02)
        self.assertEqual(status, checks.UNVERIFIED_STATUS)
        self.assertEqual(ran, [], "the refused push must run no check")
        self.assertIn(str(live.pid), stderr.getvalue())

        # Self-clearing once the leftover is gone: the record names the groups, so the
        # next push can tell for itself rather than needing a human to delete a file.
        live.kill()
        live.wait()
        with redirect_stderr(stderr):
            status = checks.guarded_run(self.repo, plan, runner=lambda *_: ran.append(2) or 0,
                                        timeout=5, poll=0.02)
        self.assertEqual(status, 0)
        self.assertEqual(ran, [2])
        self.assertFalse(checks.unverified_path(self.repo).exists(),
                         "the record must clear itself once its groups are gone")

    def test_an_unreadable_record_refuses_rather_than_assuming(self):
        checks.unverified_path(self.repo).write_text("not json\n")
        reason = checks.unverified_reason(self.repo)
        self.assertIsNotNone(reason)
        self.assertIn("could not be read", reason)
        self.assertTrue(checks.unverified_path(self.repo).exists(),
                        "an unreadable record must be left for a human")

    def test_the_handled_signals_are_blocked_while_a_check_is_registered(self):
        """No window between spawning a check and recording it.

        A signal delivered in that window would find no active check, stop nothing,
        and release the lock over a build that had just started.
        """
        observed = {}

        class FakePopen:
            def __init__(self, *_args, **_kwargs):
                observed["mask"] = signal.pthread_sigmask(signal.SIG_BLOCK, [])
                observed["active_at_spawn"] = checks._active_check
                self.pid = os.getpid()

            def wait(self):
                observed["active_while_waiting"] = checks._active_check is self
                return 0

            def poll(self):
                return 0

        before = signal.pthread_sigmask(signal.SIG_BLOCK, [])
        with patch.object(checks.subprocess, "Popen", FakePopen):
            self.assertEqual(checks.run_check(["true"], self.repo), 0)
        self.assertTrue(set(checks.STOP_SIGNALS).issubset(observed["mask"]),
                        f"the handled signals were deliverable during the spawn: {observed['mask']}")
        self.assertTrue(observed["active_while_waiting"], "the check was never registered")
        self.assertEqual(signal.pthread_sigmask(signal.SIG_BLOCK, []), before,
                         "the mask was not restored after registration")
        self.assertIsNone(checks._active_check, "the check outlived its own run")

    def test_a_plan_with_no_checks_never_waits_for_the_lock(self):
        """A deletion-only push plans no checks, so it must not queue behind a build.

        `make_plan` skips ref deletions, so `git push --delete` has an empty plan. It
        cannot deadlock in the build directory, because it builds nothing - and before
        this, it waited out the holder's full timeout in order to run nothing at all.
        """
        holder = self.spawn(hold=30.0, timeout=30)
        self.await_holder(holder)
        # A zero timeout: were this run to take the lock at all, it would fail at once
        # with LOCK_BUSY_STATUS rather than run.
        deletion = self.spawn(hold=0.0, timeout=0, checks_planned=False)
        stdout, stderr = deletion.communicate(timeout=60)
        self.assertEqual(deletion.returncode, 0, stdout + stderr)
        self.assertNotIn("waiting up to", stderr)
        self.assertIn(deletion.pid, [pid for _event, pid, _stamp in self.events()],
                      "the deletion-only push must still run its (empty) plan")

    def test_bounded_wait_reports_the_holder_then_exits_with_the_documented_status(self):
        holder = self.spawn(hold=30.0, timeout=30)
        self.await_holder(holder)
        waiter = self.spawn(hold=0.0, timeout=0)
        stdout, stderr = waiter.communicate(timeout=60)
        self.assertEqual(waiter.returncode, checks.LOCK_BUSY_STATUS, stdout + stderr)
        self.assertIn("waiting up to", stderr)
        self.assertIn(str(holder.pid), stderr)
        self.assertIn(checks.LOCK_FILE, stderr)
        self.assertIn("--no-verify", stderr)
        self.assertNotIn(waiter.pid, [pid for _event, pid, _stamp in self.events()],
                         "the blocked push must not run any check")
        self.reap(holder)

    def test_the_lock_is_shared_across_worktrees_of_one_repository(self):
        worktree = self.root / "linked"
        checks.git(self.repo, "worktree", "add", "-q", "-b", "codex/linked", str(worktree))
        self.assertFalse((worktree / ".git").is_dir(), "a linked worktree's .git is a file")
        self.assertEqual(checks.lock_path(worktree), checks.lock_path(self.repo))
        holder = self.spawn(hold=30.0, timeout=30)
        self.await_holder(holder)
        waiter = self.spawn(hold=0.0, timeout=0, repo=worktree)
        stdout, stderr = waiter.communicate(timeout=60)
        self.assertEqual(waiter.returncode, checks.LOCK_BUSY_STATUS, stdout + stderr)
        self.assertIn(str(holder.pid), stderr)
        self.reap(holder)

    def test_a_dead_holder_does_not_block_the_next_push(self):
        holder = self.spawn(hold=600.0, timeout=30)
        self.await_holder(holder)
        self.reap(holder)
        waiter = self.spawn(hold=0.0, timeout=5)
        stdout, stderr = waiter.communicate(timeout=60)
        self.assertEqual(waiter.returncode, 0, stdout + stderr)
        self.assertIn(("enter", waiter.pid),
                      [(event, pid) for event, pid, _stamp in self.events()])

    def test_live_groups_answers_from_one_process_table(self):
        """Two samples joined by pid are not one fact.

        A pid that exits between the samples and is reissued comes back wearing an
        unrelated pgid, which the stop then signals as one of the check's own; and a
        member forked after the first sample is absent from the second, which reads as
        drained. Staged with a table that changes between calls: the answer has to come
        from one of them, never from a join across both.
        """
        leader, member, stranger = 90100, 90101, 90900
        for pid in (leader, member, stranger):
            self.assertNotIn(pid, {os.getpid(), os.getppid()},
                             "the synthetic pids must not collide with this test's own")
        first = f"{leader} {leader} S\n{member} {leader} S\n"
        # Between the samples, `member` exited and the kernel reissued its pid to a
        # process in an unrelated group.
        second = f"{leader} {leader} S\n{member} {stranger} S\n"
        listings = [first, second]
        calls = []

        def changing(columns):
            calls.append(columns)
            return listings[min(len(calls) - 1, len(listings) - 1)]

        with patch.object(checks, "process_listing", changing):
            by_group = checks.live_groups({leader})

        self.assertEqual(len(calls), 1,
                         f"live_groups sampled the process table {len(calls)} times")
        self.assertEqual(by_group, {leader: {leader, member}})
        self.assertNotIn(stranger, by_group,
                         "an unrelated group was reported as one of the check's own")

    def test_a_group_whose_members_left_the_session_is_not_the_checks_group(self):
        """pgid and state are exactly what matched before, so they cannot tell reuse.

        A discovered group can drain and have its number reissued while another of the
        check's groups is still consuming the grace window. One snapshot then shows live
        members under that key again - someone else's - and signalling it kills unrelated
        processes of this user. The session is the discriminator: nothing the check
        started leaves it.
        """
        leader, stale, stranger = 90100, 90200, 90201
        for pid in (leader, stale, stranger):
            self.assertNotIn(pid, {os.getpid(), os.getppid()},
                             "the synthetic pids must not collide with this test's own")
        listing = f"{leader} {leader} S\n{stranger} {stale} S\n"
        sessions = {leader: leader, stranger: 77777}

        with patch.object(checks, "process_listing", lambda _columns: listing), \
             patch.object(checks.os, "getsid", lambda pid: sessions[pid]):
            scoped = checks.live_groups({leader, stale}, leader)
            unscoped = checks.live_groups({leader, stale})

        self.assertEqual(scoped, {leader: {leader}})
        self.assertNotIn(stale, scoped,
                         "a reissued pgid was reported as one of the check's own groups")
        # Without the session there is no evidence to tell them apart, which is why the
        # caller must pass it rather than this defaulting to something safe-looking.
        self.assertIn(stale, unscoped)

    def test_a_live_group_wearing_a_reissued_number_is_never_signalled(self):
        """The unrelated-victim outcome, staged with a real process.

        A group this check once owned has drained and the kernel has handed its number
        to a `sleep` of this user's in a session of its own. The escalation must not
        touch it, however alive that number looks.
        """
        victim = subprocess.Popen(["sleep", "60"], stdin=subprocess.DEVNULL,
                                  stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                                  start_new_session=True)
        self.addCleanup(self.reap, victim)
        script = self.root / "reissued_group_check.sh"
        script.write_text("#!/bin/sh\nsleep 60\n")
        script.chmod(0o755)
        signalled = []
        real_killpg = os.killpg

        def record_killpg(pgid, sig):
            signalled.append(pgid)
            return real_killpg(pgid, sig)

        thread = threading.Thread(target=checks.run_check, args=([str(script)], self.repo))
        thread.start()
        deadline = time.monotonic() + 30
        while checks._active_check is None:
            self.assertLess(time.monotonic(), deadline, "the check never registered")
            time.sleep(0.01)
        root = checks._active_check.pid

        # Discovery reports a group the check used to own; the victim wears that number
        # now, and leads its own session because it was started with `start_new_session`.
        with patch.object(checks, "check_process_tree",
                          lambda pid: ({pid}, {pid, victim.pid})), \
             patch.object(checks.os, "killpg", record_killpg):
            checks.stop_active_check(grace=1.0)
        thread.join(timeout=30)

        self.assertIn(root, signalled, "the check's own group must still be signalled")
        self.assertNotIn(victim.pid, signalled,
                         "a group outside the check's session was signalled")
        self.assertIsNone(victim.poll(), "an unrelated process group was killed")
        self.assertNotRunning(root, "the check survived the stop")

    def test_a_descendant_in_a_session_of_its_own_is_still_stopped(self):
        """A group is judged by the session it was discovered in, not the check's.

        `benchmarks/process_control.py` starts its workers with `start_new_session`,
        and every portable-pty child calls `setsid()`: real descendants of a check that
        lead a session of their own. Comparing them against the check's session dropped
        them - never signalled, never awaited - while the stop still reported itself
        verified and the lock was released over a running process.
        """
        marker = self.root / "setsid.pid"
        script = self.root / "wrapper_with_setsid_child.py"
        script.write_text(
            "import subprocess\n"
            "child = subprocess.Popen(['sleep', '60'], stdin=subprocess.DEVNULL,\n"
            "    stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,\n"
            "    start_new_session=True)\n"
            f"open({str(marker)!r}, 'w').write(str(child.pid))\n"
            "child.wait()\n"
        )
        thread = threading.Thread(target=checks.run_check,
                                  args=([sys.executable, str(script)], self.repo))
        thread.start()
        deadline = time.monotonic() + 30
        while (checks._active_check is None or not marker.exists()
               or not marker.read_text().strip()):
            self.assertLess(time.monotonic(), deadline, "the setsid child never started")
            time.sleep(0.02)
        root = checks._active_check.pid
        child = int(marker.read_text())
        self.assertNotEqual(os.getsid(child), root,
                            "the fixture must put the child in a session of its own")
        child_session = os.getsid(child)

        def kill_child():
            # Only while it still leads that session: the pid is free once it has gone.
            with contextlib.suppress(OSError):
                if os.getsid(child) == child_session:
                    os.kill(child, signal.SIGKILL)

        self.addCleanup(kill_child)

        unaccounted = checks.stop_active_check(grace=1.0)
        thread.join(timeout=30)

        self.assertNotRunning(root, "the check survived the stop")
        self.assertNotRunning(child, "a descendant in its own session outlived the stop")
        self.assertEqual(unaccounted, {}, "a verified stop must report nothing unaccounted")

    def test_a_recorded_group_is_judged_by_the_session_it_was_observed_in(self):
        """The record carries each group's observed session to the next push.

        Judging a recorded group against the check's session instead would clear the
        record over a live descendant that had left that session.
        """
        live = subprocess.Popen(["sleep", "60"], stdin=subprocess.DEVNULL,
                                stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                                start_new_session=True)
        self.addCleanup(self.reap, live)
        # A session nothing is in, so only the observed session can make the group count.
        check_session = 999_999
        stderr = io.StringIO()
        with redirect_stderr(stderr):
            checks.record_unverified_stop(self.repo, {live.pid: live.pid}, check_session)
        reason = checks.unverified_reason(self.repo)
        self.assertIsNotNone(reason, "a live group in its observed session must refuse")
        self.assertIn(str(live.pid), reason)

    def test_a_stop_whose_groups_are_empty_keeps_the_record_while_its_session_runs(self):
        """Accounted-for groups are not an empty session.

        A transient discovery failure is enough to miss the wrapper's nested group, and
        killing the wrapper then empties the only group the stop knows - so the stop
        reports nothing unaccounted for. Clearing the record on that evidence is what
        lets the next push build into a directory the undiscovered `swift test` is
        still writing to. Only an answered, empty session may clear it.
        """
        marker = self.root / "session_leftover.pid"
        script = self.root / "wrapper_with_nested.py"
        script.write_text(nested_group_wrapper(marker))
        thread = threading.Thread(target=checks.run_check,
                                  args=([sys.executable, str(script)], self.repo))
        thread.start()
        deadline = time.monotonic() + 30
        while (checks._active_check is None or not marker.exists()
               or self.nested_report(marker) is None):
            self.assertLess(time.monotonic(), deadline, "the nested job never started")
            time.sleep(0.02)
        root = checks._active_check.pid
        nested, wrapper_group = self.nested_report(marker)
        self.assertNotEqual(os.getpgid(nested), wrapper_group,
                            "the fixture must put the nested job in its own group")

        def kill_nested():
            # Only while it is still in that session: the pid is free once it has gone.
            if nested in (checks.live_session_members(root) or set()):
                try:
                    os.kill(nested, signal.SIGKILL)
                except OSError:
                    pass

        self.addCleanup(kill_nested)

        stderr = io.StringIO()
        # Discovery that never finds the nested group - what an unreadable process table
        # at the wrong moment leaves behind, recovered by the time the drain polls.
        with patch.object(checks, "check_process_tree", lambda pid: ({pid}, {pid})), \
             redirect_stderr(stderr):
            self.assertTrue(checks.stop_and_record(self.repo, grace=1.0))
        thread.join(timeout=30)

        self.assertNotRunning(root, "the wrapper survived the stop")
        self.assertIn(nested, checks.live_session_members(root),
                      "this stages nothing unless the nested job outlived its wrapper")
        self.assertTrue(checks.unverified_path(self.repo).exists(),
                        "the record must not clear while the session still holds a build")
        self.assertIsNotNone(checks.unverified_reason(self.repo))

    def test_a_cancellation_that_cannot_be_recorded_is_not_performed(self):
        """Stopping a build nobody can be warned about is the outcome worth refusing.

        The record cannot be made to persist on a full or read-only git directory, and
        the lock dies with this process either way. So the hook declines the
        cancellation instead: the checks keep running, the lock stays held until they
        finish, and the push is never left looking checked when it was not.
        """
        script = self.root / "unrecordable_check.sh"
        script.write_text("#!/bin/sh\nsleep 60\n")
        script.chmod(0o755)
        thread = threading.Thread(target=checks.run_check, args=([str(script)], self.repo))
        thread.start()
        deadline = time.monotonic() + 30
        while checks._active_check is None:
            self.assertLess(time.monotonic(), deadline, "the check never registered")
            time.sleep(0.01)
        root = checks._active_check.pid

        def unwritable(*_args, **_kwargs):
            raise OSError(28, "No space left on device")

        stderr = io.StringIO()
        with patch.object(checks.Path, "write_text", unwritable), redirect_stderr(stderr):
            proceeded = checks.stop_and_record(self.repo, grace=1.0)

        self.assertFalse(proceeded, "the handler must not exit and release the lock")
        state = self.state_of(root)
        self.assertTrue(state and not state.startswith("Z"),
                        "the check was cancelled although the cancellation could not be "
                        f"recorded (pid {root} is in state {state!r})")
        self.assertIn("NOT stopped", stderr.getvalue())

        # Now stop it for real, with the record writable again.
        with redirect_stderr(stderr):
            self.assertTrue(checks.stop_and_record(self.repo, grace=5.0))
        thread.join(timeout=30)
        self.assertNotRunning(root, "the check survived a recordable stop")

    def test_an_unenumerable_stop_never_signals_a_pgid_it_has_already_reaped(self):
        """Once `Popen` has reaped the check, its pid is the kernel's to reissue.

        With the process table unreadable there is no per-group answer, so the stop
        falls back to the one group it knows. That is sound only while the child has
        not been reaped: afterwards the number is free, and the escalation pass aimed
        at it lands on whatever group now wears it - an unrelated group of this user.
        Staged with a live process standing in for the reuse, and a check that is
        alive when the stop begins and reaped by the time it signals.
        """
        victim = subprocess.Popen(["sleep", "60"], stdin=subprocess.DEVNULL,
                                  stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                                  start_new_session=True)
        self.addCleanup(self.reap, victim)

        class ReapedMidStop:
            """Running when the stop starts, collected before it signals anything.

            Wearing `victim`'s pid, which is what pid reuse looks like from here.
            """

            def __init__(self, pid):
                self.pid = pid
                self.polls = 0

            def poll(self):
                self.polls += 1
                return None if self.polls == 1 else 0

            def wait(self, timeout=None):
                return 0

        signalled = []
        real_killpg = os.killpg

        def record_killpg(pgid, sig):
            signalled.append((pgid, sig))
            return real_killpg(pgid, sig)

        real_run = subprocess.run

        def ps_fails(argv, *args, **kwargs):
            if argv and argv[0] == "ps":
                return subprocess.CompletedProcess(argv, 1, "", "")
            return real_run(argv, *args, **kwargs)

        checks._active_check = ReapedMidStop(victim.pid)
        self.addCleanup(setattr, checks, "_active_check", None)
        with patch.object(checks.subprocess, "run", ps_fails), \
             patch.object(checks.os, "killpg", record_killpg):
            unaccounted = checks.stop_active_check(grace=0.05)

        self.assertEqual(signalled, [],
                         f"a reaped pgid was signalled without enumeration: {signalled}")
        self.assertIsNone(victim.poll(), "an unrelated process group was signalled")
        self.assertIn(victim.pid, unaccounted,
                      "a stop that signalled nothing must still report itself unverified")

    def test_a_nested_group_the_stop_never_discovered_still_refuses_the_next_push(self):
        """The record must not clear itself in the very case it is written for.

        When `ps` cannot be read, the only group a stop knows is the one the check
        leads: killing the wrapper empties that group while the separately grouped
        `swift test` it started keeps writing to the build directory. Checking the
        recorded groups alone therefore reports "all gone", clears the record, and the
        next push builds into the same directory. The session covers the group nobody
        discovered - `start_new_session` makes the check a session leader, and `set -m`
        creates groups *inside* that session.
        """
        marker = self.root / "nested.pid"
        script = self.root / "leader_with_a_nested_group.py"
        script.write_text(
            "import os, subprocess\n"
            "child = subprocess.Popen(['sleep', '60'], stdin=subprocess.DEVNULL,\n"
            "    stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,\n"
            "    preexec_fn=lambda: os.setpgid(0, 0))\n"
            f"open({str(marker)!r}, 'w').write(str(child.pid))\n"
        )
        # The leader exits at once, exactly as a killed wrapper does, leaving its
        # nested group orphaned but still inside its session.
        leader = subprocess.Popen([sys.executable, str(script)], stdin=subprocess.DEVNULL,
                                  stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                                  start_new_session=True)
        session = leader.pid
        leader.wait()
        deadline = time.monotonic() + 30
        while not marker.exists() or not marker.read_text().strip():
            self.assertLess(time.monotonic(), deadline, "the fixture never reported its child")
            time.sleep(0.02)
        nested = int(marker.read_text())

        def kill_nested():
            # Only while it is still in that session: the pid is free to be reused
            # once it has gone, and this must not signal whatever took it.
            if nested in (checks.live_session_members(session) or set()):
                try:
                    os.kill(nested, signal.SIGKILL)
                except OSError:
                    pass

        self.addCleanup(kill_nested)

        # The staging the finding describes: the recorded group is already empty, so a
        # groups-only record would clear, while the session still holds the build.
        self.assertEqual(checks.live_group_members({session}), set(),
                         "the leader's group must be empty for this to stage the finding")
        self.assertIn(nested, checks.live_session_members(session),
                      "the nested group is still in the check's session")

        stderr = io.StringIO()
        with redirect_stderr(stderr):
            checks.record_unverified_stop(self.repo, {session}, session)
        reason = checks.unverified_reason(self.repo)
        self.assertIsNotNone(reason, "an undiscovered nested build must still refuse the push")
        self.assertIn(str(nested), reason)
        self.assertTrue(checks.unverified_path(self.repo).exists(),
                        "the record must not clear while the nested build runs")

        kill_nested()
        while checks.live_session_members(session):
            self.assertLess(time.monotonic(), deadline, "the nested build never exited")
            time.sleep(0.02)
        self.assertIsNone(checks.unverified_reason(self.repo))
        self.assertFalse(checks.unverified_path(self.repo).exists(),
                         "the record must clear once its session is empty")

    def test_the_record_is_written_before_the_check_is_signalled(self):
        """A record written after the drain is missing when it matters.

        The SIGTERM being handled is routinely followed by a SIGKILL no handler sees,
        so a record written only once the drain finishes is never written at all - and
        the lock dies with the process. Armed first; cleared only when the stop proves
        the session empty.
        """
        script = self.root / "armed_check.sh"
        script.write_text("#!/bin/sh\nsleep 60\n")
        script.chmod(0o755)
        existed = []
        real_killpg = os.killpg

        def record_killpg(pgid, sig):
            existed.append(checks.unverified_path(self.repo).exists())
            return real_killpg(pgid, sig)

        thread = threading.Thread(target=checks.run_check, args=([str(script)], self.repo))
        thread.start()
        deadline = time.monotonic() + 30
        while checks._active_check is None:
            self.assertLess(time.monotonic(), deadline, "the check never registered")
            time.sleep(0.01)
        root = checks._active_check.pid
        stderr = io.StringIO()
        with patch.object(checks.os, "killpg", record_killpg), redirect_stderr(stderr):
            checks.stop_and_record(self.repo, grace=1.0)
        thread.join(timeout=30)

        self.assertTrue(existed and existed[0],
                        "nothing was recorded before the check was signalled")
        self.assertNotRunning(root, "the check survived the stop")
        self.assertFalse(checks.unverified_path(self.repo).exists(),
                         "a stop that accounted for everything must clear the record it armed")

    def test_a_record_that_cannot_be_written_is_never_reported_as_recorded(self):
        """A suppressed write failure left the hook claiming a marker it had not made.

        The next push then finds nothing, takes the lock, and builds into a directory
        the interrupted run may still be writing to. The write cannot be made to
        succeed, so it must at least not be reported as having succeeded.
        """
        def unwritable(*_args, **_kwargs):
            raise OSError(28, "No space left on device")

        stderr = io.StringIO()
        with patch.object(checks.Path, "write_text", unwritable), redirect_stderr(stderr):
            self.assertFalse(checks.write_unverified(self.repo, {4242}, 4242))
            checks.record_unverified_stop(self.repo, {4242}, 4242)
        message = stderr.getvalue()
        self.assertIn("FAILED to record", message)
        self.assertNotIn("The next push will refuse", message,
                         "the hook claimed a record it could not write")
        self.assertFalse(checks.unverified_path(self.repo).exists())

    def test_only_a_plan_that_builds_takes_the_build_lock(self):
        """The lock serializes builds, and a documentation-only push builds nothing.

        Its whole plan is `git diff --check`, which cannot collide with anything, yet
        it used to queue behind another worktree's full build for the 15-minute wait
        and then refuse the push with status 75.
        """
        def refuse(*_args, **_kwargs):
            raise AssertionError("a plan that builds nothing must not take the build lock")

        docs = checks.Plan([], [], [], {}, [checks.Check("whitespace", ["true"])], [])
        with patch.object(checks, "single_flight", refuse):
            self.assertEqual(checks.guarded_run(self.repo, docs, runner=lambda *_: 0), 0)
            building = checks.Plan([], [], [], {},
                                   [checks.Check("cargo", ["true"], builds=True)], [])
            with self.assertRaises(AssertionError):
                checks.guarded_run(self.repo, building, runner=lambda *_: 0)

    def test_the_checks_that_claim_the_lock_are_the_ones_that_build(self):
        """Which checks are build-capable, asserted at the selection layer."""
        docs = checks.commands({"docs": ["README.md"]}, ["README.md"],
                               [("base", "head")], ["head"], "Darwin")
        self.assertTrue(docs, "a documentation push still plans its whitespace check")
        self.assertFalse(any(check.builds for check in docs),
                         f"a documentation push must plan no build: {[c.name for c in docs]}")
        plan_paths = [f"{checks.PLAN}/docs/x.md"]
        plan_only = checks.commands({"plan": plan_paths}, plan_paths, [], [], "Darwin")
        self.assertTrue(plan_only)
        self.assertFalse(any(check.builds for check in plan_only),
                         f"plan validation builds nothing: {[c.name for c in plan_only]}")
        for profile, paths in (("srtop", ["apps/srtop/src/main.rs"]), ("full", ["Cargo.toml"])):
            for system in ("Darwin", "Linux"):
                planned = checks.commands({profile: paths}, paths, [], [], system)
                self.assertTrue(any(check.builds for check in planned),
                                f"{profile} on {system} must hold the lock: "
                                f"{[c.name for c in planned]}")


class TargetIgnoreTests(unittest.TestCase):
    """`target/` matched directories only, so a symlinked build cache was untracked noise."""

    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix="srui-pre-push-ignore-")
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.repo = self.root / "repo"
        self.repo.mkdir()
        checks.git(self.repo, "init", "-q", "--initial-branch=main")
        shutil.copyfile(ROOT / ".gitignore", self.repo / ".gitignore")

    def check_ignore(self, *paths):
        return subprocess.run(
            ["git", "check-ignore", "-v", "--", *paths], cwd=self.repo,
            env=checks.check_environment(), capture_output=True, text=True,
        )

    def test_a_target_symlink_is_ignored_like_a_target_directory(self):
        cache = self.root / "buildcache"
        cache.mkdir()
        (self.repo / "server-rust").mkdir()
        (self.repo / "target").mkdir()
        os.symlink(cache, self.repo / "server-rust/target")
        self.assertTrue((self.repo / "server-rust/target").is_symlink())
        result = self.check_ignore("target", "server-rust/target")
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertEqual(len(result.stdout.splitlines()), 2, result.stdout)
        self.assertEqual(checks.git(self.repo, "status", "--porcelain", "--untracked-files=all"),
                         "?? .gitignore")

    def test_neighbouring_paths_are_still_visible(self):
        for name in ("server-rust/targets/keep.rs", "docs/target.md", "src/target.rs"):
            path = self.repo / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text("keep\n")
            with self.subTest(name=name):
                self.assertEqual(self.check_ignore(name).returncode, 1)

    def test_no_tracked_path_is_named_target(self):
        # The unanchored pattern also matches a *file* named `target`. Nothing tracked is,
        # and this fails the moment something becomes so, before the file silently vanishes.
        tracked = subprocess.run(["git", "ls-files", "-z"], cwd=ROOT, check=True,
                                 env=checks.check_environment(), capture_output=True, text=True)
        named = [path for path in tracked.stdout.split("\0")
                 if PurePosixPath(path).name == "target"]
        self.assertEqual(named, [])


if __name__ == "__main__":
    unittest.main()
