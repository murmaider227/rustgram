#!/usr/bin/env python3
"""The full check of the workspace: format, clippy on all targets, all tests. Works on Linux and Windows.

    python3 tools/check.py

It does what `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings` and `cargo test --no-fail-fast` do
one after another, in less time:

- One compiler pass instead of two. `clippy-driver` is the whole compiler with the lints added, so it builds the
  test programs itself and nothing is compiled twice. Every warning in a crate of the workspace fails the check,
  as `-D warnings` does, but the tests still run.
- The cargo profile `verify` (see the root `Cargo.toml`).
- Test programs run side by side (`--jobs`), each with its own temp folder. `ALONE` names the ones that get the
  machine for themselves. The first ones start while the last programs are still being linked.

Exit code 0: everything passed. Output of failed programs is printed, all of it is in `<target>/verify/check-logs`.
"""

import argparse
import collections
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import threading
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
PROFILE = "verify"
WINDOWS = os.name == "nt"

# (package, target name or "*"). These use every core by themselves, measure real time while they load the CPU, or
# change something the whole system shares (registry, session bus, installed files).
ALONE = {
    ("tg-app", "*"),
    ("tg-platform", "*"),
    ("tg-updater", "*"),
    ("tg-voip", "*"),
    ("tg-test-support", "*"),
}
# The proxy of the machine: with one set, the app's HTTP clients send even 127.0.0.1 through it, and tests that
# talk to a server of their own fail or wait for ever.
PROXY_VARS = ("HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY", "NO_PROXY")

Program = collections.namedtuple("Program", "package target kind exe cwd version")
Result = collections.namedtuple("Result", "name code seconds counts output")

print_lock = threading.Lock()


def say(text=""):
    with print_lock:
        print(text, flush=True)


def private_session():
    """On Linux the tests need a display and a session bus of their own: start again inside both."""
    if not sys.platform.startswith("linux") or os.environ.get("RUSTGRAM_CHECK_SESSION"):
        return
    wrap = []
    env = dict(os.environ, RUSTGRAM_CHECK_SESSION="1")
    if shutil.which("dbus-run-session"):
        wrap += ["dbus-run-session", "--"]
        env["RUSTGRAM_TEST_DBUS"] = "1"
    if shutil.which("xvfb-run"):
        wrap += ["xvfb-run", "-a"]
    if len(wrap) < 4:
        say("note: dbus-run-session or xvfb-run is missing; tests that need them may fail")
    if wrap:
        command = [*wrap, sys.executable, os.path.abspath(__file__), *sys.argv[1:]]
        os.execvpe(command[0], command, env)


def build_env():
    env = dict(os.environ)
    sysroot = subprocess.check_output(["rustc", "--print", "sysroot"], text=True, cwd=ROOT).strip()
    driver = Path(sysroot, "bin", "clippy-driver" + (".exe" if WINDOWS else ""))
    if not driver.exists():
        sys.exit(f"{driver} is missing: rustup component add clippy")
    env["RUSTC_WORKSPACE_WRAPPER"] = str(driver)
    env["CLIPPY_ARGS"] = ""
    return env


def test_env():
    env = {k: v for k, v in os.environ.items() if k.upper() not in PROXY_VARS}
    # The tg-app* crates build at opt-level 0; their test threads overflow the default 2 MB stack.
    env.setdefault("RUST_MIN_STACK", "16777216")
    env.setdefault("RUSTGRAM_HEADLESS_AUDIO", "1")
    env.setdefault("RUSTGRAM_AGENT", "1")
    env.setdefault("RUST_BACKTRACE", "1")
    return env


def metadata():
    command = ["cargo", "metadata", "--no-deps", "--format-version", "1"]
    return json.loads(subprocess.check_output(command, cwd=ROOT))


def is_test_program(target):
    return bool(target["test"]) or "test" in target["kind"]


class Build:
    """Runs `cargo build --all-targets` through clippy-driver and collects lints and test programs."""

    def __init__(self, meta, cargo_args):
        self.packages = {p["id"]: p for p in meta["packages"]}
        # Programs cargo is going to build, so that `run` knows when only the last few are missing.
        self.expected = sum(is_test_program(t) for p in meta["packages"] for t in p["targets"])
        self.programs = []
        self.problems = collections.OrderedDict()
        self.code = None
        self.changed = threading.Condition()
        # The targets `cargo clippy --all-targets` checks. `cargo test --no-run` leaves out a program (`[[bin]]`)
        # that no test needs.
        command = ["cargo", "build", "--workspace", "--profile", PROFILE, "--all-targets", "--keep-going"]
        command += ["--message-format=json-diagnostic-rendered-ansi", *cargo_args]
        self.process = subprocess.Popen(
            command, cwd=ROOT, env=build_env(), stdout=subprocess.PIPE, text=True, encoding="utf-8"
        )
        self.reader = threading.Thread(target=self.read)
        self.reader.start()

    def read(self):
        for line in self.process.stdout:
            if not line.startswith("{"):
                continue
            message = json.loads(line)
            reason = message["reason"]
            if reason == "compiler-message" and message["package_id"] in self.packages:
                diagnostic = message["message"]
                # A library is compiled with and without `cfg(test)`: show its lints once.
                if diagnostic["level"] != "note" and diagnostic["rendered"] not in self.problems:
                    self.problems[diagnostic["rendered"]] = True
                    say(diagnostic["rendered"])
            elif reason == "compiler-artifact" and message["executable"] and message["profile"]["test"]:
                package = self.packages[message["package_id"]]
                target = message["target"]
                program = Program(
                    package["name"],
                    target["name"],
                    target["kind"][0],
                    message["executable"],
                    str(Path(package["manifest_path"]).parent),
                    package["version"],
                )
                with self.changed:
                    self.programs.append(program)
                    self.changed.notify_all()
        code = self.process.wait()
        with self.changed:
            self.programs.insert(0, Program("workspace", "doc tests", "doc", "", str(ROOT), ""))
            self.code = code
            self.changed.notify_all()

    def missing(self):
        return self.expected - len(self.programs)


def program_name(program):
    return f"{program.package} {program.target} ({program.kind})"


def is_alone(program):
    return (program.package, "*") in ALONE or (program.package, program.target) in ALONE


def counts_of(output):
    found = re.findall(r"^test result: \w+\. (\d+) passed; (\d+) failed; (\d+) ignored", output, re.M)
    return tuple(sum(int(row[i]) for row in found) for i in range(3))


def run_program(program, args, limit, logs):
    name = program_name(program)
    if program.kind == "doc":
        # The same compiler settings as the build, so that nothing is built again.
        env = {**test_env(), **{k: build_env()[k] for k in ("RUSTC_WORKSPACE_WRAPPER", "CLIPPY_ARGS")}}
        command = ["cargo", "test", "--workspace", "--profile", PROFILE, "--doc", "--no-fail-fast", "--", *args]
    else:
        env = dict(
            test_env(),
            CARGO=shutil.which("cargo") or "cargo",
            CARGO_MANIFEST_DIR=program.cwd,
            CARGO_PKG_NAME=program.package,
            CARGO_PKG_VERSION=program.version,
        )
        command = [program.exe, *args]
    start = time.monotonic()
    log = logs / (re.sub(r"\W+", "_", name) + ".log")
    # Some tests use fixed names in the temp folder.
    with tempfile.TemporaryDirectory(prefix="rg", ignore_cleanup_errors=True) as temp:
        env.update(TMPDIR=temp, TMP=temp, TEMP=temp)
        with open(log, "wb") as out:
            try:
                code = subprocess.run(
                    command, cwd=program.cwd, env=env, stdin=subprocess.DEVNULL, stdout=out,
                    stderr=subprocess.STDOUT, timeout=limit,
                ).returncode
            except subprocess.TimeoutExpired:
                out.write(f"\nstopped: still running after {limit} s\n".encode())
                code = "time limit"
            except OSError as error:
                out.write(f"\ndid not start: {error}\n".encode())
                code = "not started"
    output = log.read_text(encoding="utf-8", errors="replace")
    return Result(name, code, time.monotonic() - start, counts_of(output), output)


class Tests:
    """Runs the test programs of a build that may still be going on."""

    def __init__(self, build, jobs, limit, args, logs):
        self.build, self.jobs, self.limit, self.args, self.logs = build, jobs, limit, args, logs
        self.started = set()
        self.running = 0
        self.alone_running = False
        self.results = []

    def next_program(self):
        """The next program that may start now. Call with `build.changed` held."""
        built = self.build.code is not None
        if self.alone_running or self.running >= self.jobs:
            return None
        # While the last programs are being linked there are idle cores.
        if not built and self.running >= 3 - self.build.missing():
            return None
        waiting = [p for p in self.build.programs if p.exe not in self.started]
        shared = [p for p in waiting if not is_alone(p)]
        if shared:
            return shared[0]
        return waiting[0] if built and waiting and self.running == 0 else None

    def finished(self):
        return self.build.code is not None and len(self.started) == len(self.build.programs)

    def worker(self):
        changed = self.build.changed
        while True:
            with changed:
                while (program := self.next_program()) is None:
                    if self.finished():
                        return
                    changed.wait()
                self.started.add(program.exe)
                self.running += 1
                self.alone_running = is_alone(program)
            result = run_program(program, self.args, self.limit, self.logs)
            report(result)
            with changed:
                self.results.append(result)
                self.running -= 1
                self.alone_running = False
                changed.notify_all()

    def run(self):
        threads = [threading.Thread(target=self.worker) for _ in range(self.jobs)]
        for thread in threads:
            thread.start()
        for thread in threads:
            thread.join()
        return self.results


def report(result):
    passed, failed, ignored = result.counts
    state = "ok    " if result.code == 0 else "FAILED"
    text = f"{state} {result.seconds:6.1f} s  {passed:4} passed {failed:2} failed {ignored:3} ignored  {result.name}"
    say(text if result.code == 0 else f"{result.output}\n{text} [{result.code}]")


def unlisted_test_files():
    """Files in `tests/all/` that its `main.rs` does not name: rustc would leave them out without a word."""
    lost = []
    for main in sorted(ROOT.glob("*/*/tests/all/main.rs")):
        listed = set(re.findall(r"^mod (\w+);", main.read_text(encoding="utf-8"), re.M))
        lost += [f for f in sorted(main.parent.glob("*.rs")) if f.name != "main.rs" and f.stem not in listed]
    return [str(f.relative_to(ROOT)) for f in lost]


def main():
    parser = argparse.ArgumentParser(description="Format, clippy and all tests of the workspace.")
    parser.add_argument("--jobs", type=int, default=2, help="test programs at the same time (default: 2)")
    parser.add_argument("--repeat", type=int, default=1, help="run the tests this many times (default: 1)")
    parser.add_argument("--time-limit", type=int, default=600, help="seconds for one test program (default: 600)")
    parser.add_argument("--list", action="store_true", help="build, then list the tests instead of running them")
    parser.add_argument("--timings", action="store_true", help="let cargo write its build report")
    parser.add_argument("test_args", nargs="*", help="after `--`: arguments for every test program")
    options = parser.parse_args()
    sys.stdout.reconfigure(encoding="utf-8", errors="replace")
    private_session()

    start = time.monotonic()
    clock = lambda: f"{time.monotonic() - start:.0f} s"
    meta = metadata()
    logs = Path(meta["target_directory"], PROFILE, "check-logs")
    logs.mkdir(parents=True, exist_ok=True)
    failures = [f"{f}: not in main.rs, its tests do not run" for f in unlisted_test_files()]

    fmt = subprocess.Popen(
        ["cargo", "fmt", "--all", "--", "--check"], cwd=ROOT, stdout=subprocess.PIPE, stderr=subprocess.STDOUT
    )
    fmt_output = []
    fmt_reader = threading.Thread(target=lambda: fmt_output.append(fmt.communicate()[0]))
    fmt_reader.start()

    build = Build(meta, ["--timings"] if options.timings else [])
    if options.list:
        build.reader.join()
        for program in sorted(p for p in build.programs if p.kind != "doc"):
            for flag in ([], ["--ignored"]):
                command = [program.exe, "--list", *flag]
                output = subprocess.run(command, cwd=program.cwd, env=test_env(), stdout=subprocess.PIPE, text=True)
                for test in re.findall(r"^(.*): test$", output.stdout, re.M):
                    say(f"{'ignored' if flag else 'test'}\t{program.package}\t{program.target}\t{test}")
        doc = next(p for p in build.programs if p.kind == "doc")
        for test in re.findall(r"^(.*): test$", run_program(doc, ["--list"], 600, logs).output, re.M):
            say(f"test\t{doc.package}\t{doc.target}\t{test}")
        return build.code

    args = options.test_args
    results = Tests(build, options.jobs, options.time_limit, args, logs).run()
    build_done = clock()
    build.reader.join()
    fmt_reader.join()
    if fmt.returncode:
        say(fmt_output[0].decode("utf-8", "replace"))
        failures.append("cargo fmt --check")
    if build.problems:
        failures.append(f"{len(build.problems)} warnings or errors from the compiler and clippy, shown above")
    if build.code:
        failures.append(f"the build (cargo exit code {build.code}); programs that were not built did not run")

    for turn in range(2, options.repeat + 1):
        say(f"--- tests, run {turn} of {options.repeat}")
        results += Tests(build, options.jobs, options.time_limit, args, logs).run()

    failures += [f"{r.name} [{r.code}]" for r in results if r.code != 0]
    totals = tuple(sum(r.counts[i] for r in results) for i in range(3))
    say(f"\n{len(results)} test programs: {totals[0]} passed, {totals[1]} failed, {totals[2]} ignored")
    say(f"build and tests {build_done}, all {clock()}, logs in {logs}")
    for failure in failures:
        say(f"FAILED: {failure}")
    say("check failed" if failures else "check passed")
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
