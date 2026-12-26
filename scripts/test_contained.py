#!/usr/bin/env python3
"""Unit tests for contained.py, run with `uv run python -m unittest test_contained`.

The classifier the hook refuses by is held here to the commands a session
actually writes, both ways: each reading outside a container refused, and the
look-alikes — a binary's name in a commit message, a heredoc, `ls` of a build —
let through. The container line is built against a fake image, nothing run.
"""

from __future__ import annotations

import contextlib
import io
import json
import os
import tempfile
import unittest
import unittest.mock
from pathlib import Path

import contained
import memory_limits
from test_container_runtime import setUpModule, tearDownModule  # noqa: F401 -- runtimes by name, never asked

REFUSED = [
    "target/release/pgdt parse --source /dev/shm/pgdt/control.sql",
    "./target/profiling/pgdt info --cache x",
    "FOO=1 time /mnt/x/pgdt parse --source a",
    "env A=1 B=2 runs/pgdt-alloc-system parse --source a",
    "cd .. && timeout 60 ./target/debug/deps/pgdt_gzip_seek-0123abcd",
    "pgdt parse --source dump.sql",
    "/x/pgdt-elevated parse --source dump.sql",
    "target/release/pgdt-elevate parse",
    "perf record -F 4999 -- target/profiling/pgdt parse",
    "perf stat -e instructions:u -- ls",
    "heaptrack --record-only -o x pgdt",
    "strace -f -e trace=openat target/release/pgdt parse",
    "valgrind ls",
    "echo $(heaptrack ls)",
    "bash -c 'target/release/pgdt parse --source x'",
    "sudo sh -c 'perf record -- ls'",
    "ls; target/release/pgdt parse",
    "ls\ntarget/release/pgdt parse",
    "setsid -f nohup target/release/pgdt parse > runs/x.log 2>&1 &",
    "for j in 1 2; do target/release/pgdt parse --jobs $j; done",
    'echo "$(target/release/pgdt parse x)"',
    'X="$(target/release/pgdt parse x)"',
    "echo `target/release/pgdt parse x`",
    'echo "`target/release/pgdt parse x`"',
    "echo \"$(ls $(target/release/pgdt parse x))\"",
    "bash <<'EOF'\ntarget/release/pgdt parse x\nEOF",
    "bash -s <<EOF\ntarget/release/pgdt parse x\nEOF",
    "cat <<'EOF' | sh\ntarget/release/pgdt parse x\nEOF",
    "cat > runs/HANDOFF.md <<EOF\nrun `pgdt sql -c` there\nEOF",
    "cat > runs/HANDOFF.md <<EOF\nmeasured $(target/release/pgdt parse x)\nEOF",
    "cat > runs/x <<EOF\nquoted '$(target/release/pgdt parse x)' still runs\nEOF",
    # A comment ends at its line, and only a `#` starting a word starts one.
    "# don't\necho \"$(target/release/pgdt parse x)\"",
    "ls # a comment\ntarget/release/pgdt parse x",
    "echo a#b; target/release/pgdt parse x",
    "echo ${#x} $#\ntarget/release/pgdt parse x",
    "# cat <<EOF\ntarget/release/pgdt parse x",
    # A shell's options: `-o` takes a value, `-s` leaves the rest positional.
    "bash -euo pipefail <<'EOF'\ntarget/release/pgdt parse x\nEOF",
    "bash -s one two <<'EOF'\ntarget/release/pgdt parse x\nEOF",
    "bash --rcfile runs/rc <<'EOF'\ntarget/release/pgdt parse x\nEOF",
    "bash - <<'EOF'\ntarget/release/pgdt parse x\nEOF",
    "sudo bash <<'EOF'\ntarget/release/pgdt parse x\nEOF",
    "bash -ec 'target/release/pgdt parse x'",
    "bash -o pipefail -c 'target/release/pgdt parse x'",
    "echo \"$(bash -c 'target/release/pgdt parse x')\"",
    # A here-string and a shift open no heredoc.
    "cat <<<foo\ntarget/release/pgdt parse x",
    "echo $((1 << n))\ntarget/release/pgdt parse x",
    "(( x << 2 ))\ntarget/release/pgdt parse x",
    # `xargs` runs what follows its options, a value as the next word or attached.
    "xargs -n1 -P4 target/release/pgdt parse",
    "ls | xargs -n 1 -P 4 target/release/pgdt parse --source",
    "ls | xargs --max-procs 4 --max-args=1 target/release/pgdt parse --source",
    "xargs -0 -a list -- perf record -- ls",
]

ALLOWED = [
    "sudo nerdctl run --rm -m 512m img /pgdt parse --source /dump.sql",
    "docker run --rm img perf record -- /pgdt parse",
    "python3 scripts/contained.py --memory 4g -- perf record -- target/profiling/pgdt parse",
    "cd scripts && uv run measure.py --figure gzip-resident",
    "cd scripts && uv run release.py build --profile profiling",
    'git commit -m "a; target/release/pgdt parse x"',
    "rg 'perf record' scripts/",
    "ls -la target/release/pgdt",
    "objdump -T target/profiling/pgdt | head",
    "target/release/pgdt --version",
    "runs/pgdt-release-thin --help",
    # The elevation helper's installed copy, a script and no build.
    "sudo -n /usr/local/libexec/pgdt-elevate drop-caches",
    "perf report -i runs/profile.data --stdio",
    "perf diff a.data b.data",
    "heaptrack_print --merge-backtraces=0 x.zst | c++filt",
    # A host cargo build is `host_cargo`'s to refuse, a run and a bench too.
    "cargo build --release -p pgdt",
    "cargo nextest run -p pgdt-gzip-seek",
    "cargo run -p pgdt -- parse --source x",
    "cat <<'EOF' > runs/x.sh\ntarget/release/pgdt parse\nperf record -- ls\nEOF\nchmod +x runs/x.sh",
    "echo 'unbalanced",
    "echo '$(target/release/pgdt parse x)'",
    'echo "\\$(target/release/pgdt parse x)"',
    "cat > runs/HANDOFF.md <<'EOF'\nrun `pgdt sql -c` there, $(target/release/pgdt parse x)\nEOF",
    "cat > runs/HANDOFF.md <<\\EOF\nrun `pgdt sql -c` there\nEOF",
    "bash runs/x.sh <<EOF\ntarget/release/pgdt parse x\nEOF",
    "cat > runs/HANDOFF.md <<EOF\nrun \\`pgdt sql -c\\` there\nEOF",
    'git commit -q -F - <<\'EOF\'\nRuns `target/release/pgdt parse` in the image\nEOF',
    'X="$(git rev-parse HEAD)"; echo "$X `date`"',
    "# run `target/release/pgdt parse x` later\nls",
    "# don't\necho '$(target/release/pgdt parse x)'",
    "echo a#b '$(target/release/pgdt parse x)'",
    "bash -x runs/x.sh <<'EOF'\ntarget/release/pgdt parse x\nEOF",
    'X="$(python3 scripts/contained.py -- target/release/pgdt parse x)"',
    "nerdctl exec c bash <<'EOF'\ntarget/release/pgdt parse x\nEOF",
    "nerdctl run img sh -c 'target/release/pgdt parse x'",
    'echo "$(target/release/pgdt --version)"',
    "git commit -m \"$(cat <<'EOF'\nruns `target/release/pgdt parse x`\nEOF\n)\"",
    "python3 - <<'EOF'\nimport subprocess\nEOF",
    "rg '$(target/release/pgdt parse x)' scripts/",
    "cat <<-EOF\n\ttarget/release/pgdt parse x\n\tEOF",
    "cat << 'EOF'\ntarget/release/pgdt parse x\nEOF",
    "ls | xargs rg foo",
    "echo x | xargs -I{} echo {}",
    "ls target/release | xargs -n 1 echo",
    # `-I`'s value is its next word, and `--max-lines`' only ever attached.
    "xargs -I target/release/pgdt echo target/release/pgdt",
    "xargs --max-lines ls target/release",
]


#: Each cargo command that compiles, on the host: refused by `host_cargo`.
HOST_CARGO = [
    *(f"cargo {sub} -p pgdt" for sub in (
        "build", "b", "check", "c", "test", "t", "nextest", "clippy", "bench", "run", "r",
        "doc", "d", "rustc", "rustdoc", "install", "miri", "fix", "package", "publish",
    )),  # fmt: skip
    # A plugin that builds, and one nobody has heard of: refused by default.
    "cargo hack check --each-feature --workspace",
    "cargo llvm-cov --workspace",
    "cargo expand -p pgdt",
    "cargo frobnicate",
    "cargo build --release -p pgdt",
    "cargo nextest run -p pgdt-gzip-seek",
    "cargo check --workspace",
    "INSTA_UPDATE=always cargo test -p pgdt --test snapshots",
    "cargo run -p pgdt -- parse --source x",
    "cargo +nightly bench -p pgdt-codec",
    "cargo +nightly t",
    "cargo +1.98.0 miri test",
    "cargo -q --locked build -p pgdt",
    "cargo --config net.offline=true check",
    "cargo -C crates/pgdt test",
    "~/.cargo/bin/cargo clippy --workspace",
    "mise exec -- cargo b",
    "mise x -- cargo nextest run -p pgdt",
    "mise exec rust@1.98.0 -- cargo test",
    "mise exec -c 'cargo test -p pgdt'",
    "mise x --command='cargo doc'",
    "uv run cargo test",
    "uv run --with foo -- cargo clippy",
    "cd crates/pgdt && cargo test",
    "timeout 600 nice -n 10 cargo nextest run",
    "env RUSTFLAGS=-g cargo build",
    "bash -c 'cargo test -p pgdt'",
    "echo \"$(cargo build -q 2>&1)\"",
    "setsid -f cargo test > runs/x.log 2>&1 &",
    "ls | xargs cargo test",
    "find . -name '*.rs' | xargs -I{} cargo build",
    "find . -name '*.rs' | xargs -I {} -n 1 cargo build",
    "xargs --max-args 1 cargo test",
    "xargs --max-args=1 -d , cargo test",
    "xargs -r -- cargo clippy",
]

#: Each cargo command that builds nothing, each one run in a container, and
#: each look-alike: let through.
CARGO_ALLOWED = [
    "cargo fmt",
    "cargo fmt --all -- --check",
    "cargo metadata --format-version 1 --no-deps",
    "cargo tree -i chrono -e normal --depth 0",
    "cargo update -p chrono",
    "cargo search xz4rust",
    "cargo --version",
    "cargo -V",
    "cargo +nightly --version",
    "cargo help build",
    "cargo locate-project --workspace",
    "cargo pkgid pgdt",
    "cargo vendor",
    "cargo fetch",
    "cargo generate-lockfile",
    "cargo init --name x -q .",
    "cargo add xz4rust@0.2.3 --no-default-features",
    "cargo clean -p pgdt",
    "cargo",
    "cargo --list",
    "cargo --explain E0499",
    *(f"cargo {sub}" for sub in sorted(contained.CARGO_BUILDING_NOTHING)),
    "mise run check",
    "mise run check --affected",
    "mise exec -- python3 scripts/machine_setup.py check",
    "mise exec -- cargo fmt",
    "cd scripts && uv run release.py run -- cargo nextest run -p pgdt",
    "cd scripts && INSTA_UPDATE=always uv run release.py run -- cargo test -p pgdt --test snapshots",
    "python3 scripts/release.py run -- cargo check --workspace",
    "cd scripts && uv run release.py build --features introspect --target-dir /x",
    "cd scripts && mise exec -- uv run release.py run -- cargo b",
    "python3 scripts/contained.py -- cargo test -p pgdt",
    "python3 scripts/contained.py --memory 4g -- cargo build",
    "podman run --rm img cargo test",
    "sudo nerdctl run --rm img sh -c 'cargo build'",
    'git commit -m "cargo test -p pgdt"',
    "rg 'cargo build' scripts/",
    "echo cargo test",
    "cat <<'EOF' > runs/x.sh\ncargo build\nEOF",
    "cd scripts && uv run python -m unittest test_contained",
    "rustc --print sysroot",
]


UNNAMED = [
    # The command a round waited six hours on.
    "D=/tmp/s/blank; mkdir -p $D; cp pgdt $D/old; rm $D/*.pgdt $D/old",
    'rm -f "$S/t1.log"',
    "rm -rf ${D}/x",
    "rm /tmp/s/*.pgdt",
    "rm /tmp/s/leg-?.log",
    "rm /tmp/s/leg-[12].log",
    "rm $(ls /tmp/s)",
    "rm /tmp/s/a $(ls /tmp/s)",
    "rm `cat list`",
    'for f in a b; do rm "$f"; done',
    "if true; then rm -r $D; fi",
    "sudo rm -r $D",
    "/usr/bin/rm $D/x",
    "rmdir $D/*",
    "bash -c 'rm $D/x'",
    "bash <<'EOF'\nrm $D/x\nEOF",
    'echo "$(rm $D/x)"',
    "ls # a comment\nrm $D/x",
    "echo a#b; rm $D/x",
    "# don't\necho \"$(rm $D/x)\"",
    "bash -euo pipefail <<'EOF'\nrm $D/x\nEOF",
    "cat <<<foo\nrm $D/x",
    # `xargs` hands `rm` what it reads, whatever `rm` names besides.
    "ls | xargs rm",
    "find . -name '*.o' | xargs rm -f",
    "find . -name '*.o' -print0 | xargs -0 rm -f /tmp/s/a",
    "ls | xargs -I{} rm /tmp/s/{}",
    "ls | xargs -n 1 sudo rm",
    "xargs -a list rmdir",
]

NAMED = [
    "rm /tmp/s/a /tmp/s/b",
    "rm -rf /tmp/s/blank",
    "D=/tmp/s; ls $D/*.log; rm /tmp/s/a.log",
    "rm /tmp/s/a && echo $HOME",
    "sudo nerdctl run --rm img rm -rf $D",
    "sudo nerdctl rm $C",
    "git rm 'docs/*.md'",
    'git commit -m "rm $D/*"',
    "rg 'rm $D' scripts/",
    "cat <<'EOF' > runs/x.sh\nrm $D/*\nEOF",
    "cat <<EOF > runs/x.sh\nrm $D/*\nEOF",
    "# rm $D/*\nls",
    "# don't\necho '$(rm $D/x)'",
    "ls | xargs rg rm",
    "ls | xargs -I{} echo rm {}",
    "rm /tmp/s/a; ls | xargs echo",
]


class Uncontained(unittest.TestCase):
    def test_each_reading_outside_a_container_is_refused(self):
        for command in REFUSED:
            with self.subTest(command=command):
                self.assertIsNotNone(contained.uncontained(command))

    def test_each_look_alike_is_let_through(self):
        for command in ALLOWED:
            with self.subTest(command=command):
                self.assertIsNone(contained.uncontained(command))

    def test_the_refusal_names_the_simple_command_alone(self):
        self.assertEqual(
            contained.uncontained("cd /x && FOO=1 target/release/pgdt parse | tail -1"),
            "FOO=1 target/release/pgdt parse",
        )


class HostCargo(unittest.TestCase):
    def test_each_cargo_build_or_test_on_the_host_is_refused(self):
        for command in HOST_CARGO:
            with self.subTest(command=command):
                self.assertIsNotNone(contained.host_cargo(command))

    def test_each_cargo_command_building_nothing_or_contained_is_let_through(self):
        for command in CARGO_ALLOWED:
            with self.subTest(command=command):
                self.assertIsNone(contained.host_cargo(command))
                self.assertIsNone(contained.refused(command))

    def test_a_cargo_command_is_refused_once_for_its_build(self):
        # `cargo run` and `cargo bench` were refused as readings; their build
        # is refused first now, and by one text alone.
        for command in HOST_CARGO:
            with self.subTest(command=command):
                self.assertIsNone(contained.uncontained(command))

    def test_the_remedy_is_the_same_cargo_command_in_the_image(self):
        said = contained.refused("cd /x && INSTA_UPDATE=always mise exec -- cargo +nightly test -p pgdt | tail")
        self.assertIn("`INSTA_UPDATE=always mise exec -- cargo +nightly test -p pgdt` builds with cargo", said)
        self.assertIn("`cd scripts && INSTA_UPDATE=always uv run release.py run -- cargo test -p pgdt`", said)
        self.assertIn("mise run check", said)


class UnnamedRemoval(unittest.TestCase):
    def test_each_rm_of_an_unwritten_path_is_refused(self):
        for command in UNNAMED:
            with self.subTest(command=command):
                self.assertIsNotNone(contained.unnamed_removal(command))

    def test_each_rm_of_written_paths_and_each_look_alike_is_let_through(self):
        for command in NAMED:
            with self.subTest(command=command):
                self.assertIsNone(contained.unnamed_removal(command))


class Hook(unittest.TestCase):
    def event(self, command: str, tool: str = "Bash") -> str:
        return json.dumps({"tool_name": tool, "tool_input": {"command": command}})

    def test_a_refused_command_exits_2_with_the_remedy(self):
        with contextlib.redirect_stderr(io.StringIO()) as err:
            code = contained.hook(self.event("perf record -- ls"))
        self.assertEqual(code, 2)
        self.assertIn("scripts/contained.py", err.getvalue())
        self.assertIn("perf record -- ls", err.getvalue())

    def test_a_host_cargo_build_exits_2_naming_the_image(self):
        for command in ("cargo nextest run -p pgdt", "mise exec -- cargo b", "cargo +nightly t"):
            with self.subTest(command=command), contextlib.redirect_stderr(io.StringIO()) as err:
                self.assertEqual(contained.hook(self.event(command)), 2)
                self.assertIn("release.py run -- cargo", err.getvalue())
                self.assertIn("builds with cargo on the host", err.getvalue())

    def test_a_refused_removal_exits_2_and_says_to_write_the_path(self):
        with contextlib.redirect_stderr(io.StringIO()) as err:
            code = contained.hook(self.event("rm $D/*.pgdt"))
        self.assertEqual(code, 2)
        self.assertIn("Write each path out in full", err.getvalue())

    def test_anything_else_exits_0(self):
        self.assertEqual(contained.hook(self.event("ls")), 0)
        self.assertEqual(contained.hook(self.event("cargo fmt")), 0)
        self.assertEqual(contained.hook(self.event("mise run check")), 0)
        self.assertEqual(contained.hook(self.event("perf record -- ls", tool="Read")), 0)
        self.assertEqual(contained.hook("not json"), 0)

    def test_settings_run_this_hook_on_bash(self):
        settings = json.loads((contained.REPO / ".claude/settings.json").read_text())
        hooks = [
            h["command"]
            for entry in settings["hooks"]["PreToolUse"]
            if entry.get("matcher") == "Bash"
            for h in entry["hooks"]
        ]
        self.assertTrue(any("scripts/contained.py" in h and "--hook" in h for h in hooks), hooks)


class Memory(unittest.TestCase):
    def test_a_limit_near_the_machine_s_is_refused(self):
        contained.check_memory("4g", 32 * 1024**3)
        with self.assertRaises(ValueError):
            contained.check_memory("20g", 32 * 1024**3)

    def test_a_refusal_names_what_stated_the_limit(self):
        with self.assertRaisesRegex(ValueError, "^a figure's container 20g is over 50%"):
            contained.check_memory("20g", 32 * 1024**3, "a figure's container")

    def test_main_refuses_it_before_building_anything(self):
        with unittest.mock.patch.object(contained, "argv") as built, \
                contextlib.redirect_stderr(io.StringIO()):
            self.assertEqual(contained.main(["--memory", "100000g", "--", "true"]), 2)
        built.assert_not_called()


class Argv(unittest.TestCase):
    def line(self, command, **kw):
        return contained.argv(command, image="img", container=["docker"], **kw)

    def test_the_limit_is_memory_and_swap_both(self):
        line = self.line(["true"], memory="2g")
        self.assertEqual(line[line.index("-m") + 1], "2g")
        self.assertEqual(line[line.index("--memory-swap") + 1], "2g")
        self.assertEqual(line[line.index("--user") + 1], f"{os.getuid()}:{os.getgid()}")
        self.assertEqual(line[-2:], ["img", "true"])

    def test_it_is_killed_before_the_session(self):
        line = self.line(["true"])
        self.assertEqual(line[line.index("--oom-score-adj") + 1], str(memory_limits.OOM_SCORE_ADJ))

    def test_every_path_named_is_mounted_by_its_directory_at_its_own_path(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
            (root / "data").mkdir()
            (root / "data/dump.sql").write_text("")
            line = self.line(
                ["pgdt", "parse", f"--source={root}/data/dump.sql", "--cache", f"{root}/out/new.pgdt"],
                cwd=root,
            )
        binds = {line[i + 1] for i, w in enumerate(line) if w == "-v"}
        self.assertIn(f"{root}:{root}", binds)
        self.assertIn(f"{contained.REPO}:{contained.REPO}", binds)
        # The file's directory, never the file: a cache is saved by a rename.
        self.assertNotIn(f"{root}/data/dump.sql:{root}/data/dump.sql", binds)

    def test_a_link_is_mounted_at_its_target_and_where_named(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
            (root / "real").mkdir()
            (root / "link").symlink_to(root / "real")
            binds = contained.mounts([f"{root}/link/x"], Path("/nonexistent"))
        self.assertIn((root / "real", root / "real"), binds)

    def test_a_path_inside_a_shell_string_is_mounted(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
            binds = contained.mounts(["sh", "-c", f"cat {root}/f > /dev/null"], Path("/nonexistent"))
        self.assertIn((root, root), binds)

    def test_a_path_under_no_mountable_directory_mounts_nothing(self):
        binds = contained.mounts(["/dump.sql", "/tmp/result.csv"], contained.REPO)
        self.assertFalse([b for b in binds if b[1] in contained.UNMOUNTABLE])

    def test_a_top_level_link_is_never_mounted(self):
        # `/bin -> usr/bin`, as on a merged system: the host's `/usr/bin`
        # mounted at either path would cover the image's.
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
            (root / "usr/bin").mkdir(parents=True)
            (root / "usr/bin/perf").write_text("")
            (root / "bin").symlink_to("usr/bin")
            with unittest.mock.patch.object(contained, "ROOT", root):
                binds = contained.mounts([f"{root}/bin/perf"], Path("/nonexistent"))
        self.assertFalse([b for b in binds if root / "usr" in b[0].parents or b[1] == root / "bin"], binds)

    def test_nothing_under_proc_sys_or_dev_is_mounted_but_staging(self):
        binds = contained.mounts(
            ["cat /proc/self/status /sys/fs/cgroup/memory.max /dev/null", "/dev/shm/pgdt/x"],
            Path("/nonexistent"),
        )
        dests = [str(d) for _, d in binds]
        self.assertFalse([d for d in dests if d.startswith(("/proc", "/sys"))], dests)
        # The staging path's nearest existing directory is mounted, which is
        # `/dev/shm` itself wherever nothing is staged yet.
        staged = [d for d in dests if Path(d) == contained.STAGED or contained.STAGED in Path(d).parents]
        self.assertFalse([d for d in dests if d.startswith("/dev") and d not in staged], dests)

    def test_the_environment_reaches_the_container_and_its_paths_are_mounted(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
            line = self.line(["true"], env=[f"OUT={root}/report.txt"])
        self.assertIn(f"OUT={root}/report.txt", line)
        self.assertIn(f"{root}:{root}", line)


if __name__ == "__main__":
    unittest.main()
