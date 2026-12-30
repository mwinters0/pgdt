#!/usr/bin/env python3
"""Run a reading in a memory-limited container, and refuse one that is not, or a host cargo build.

**Every run of a built binary a reading takes is made in the release image, or
a figure's in that image's base, under a memory limit**
(`docs/design/measurements.md`, "The apparatus"): a
figure, a profile, a heaptrack recording, a traced save count, a hand probe.
This machine-protecting limit is not a figure's budget; a figure's container
states its own, under the same ceiling (`MAX_FRACTION`). `measure.py` runs its
figures in containers of their own, asks a binary or an image what it is
without this script, and starts everything else through `argv` here; its
printed recipes and any hand-run reading run this script.

It runs the command in the release image (`release.ensure_image`), whose glibc
binaries built there are held to and which carries `perf`, `heaptrack`,
`valgrind`, `strace` and libc's debug symbols, as the invoking user, `-m` and
`--memory-swap` both at `--memory`, and killed before the session where the
host itself runs out (`memory_limits.OOM_SCORE_ADJ`). **Every path the command names is mounted
at the same path**, the repository included, but one whose directory is never
mounted whole (`UNMOUNTABLE`, `VIRTUAL`) -- a file directly in `/tmp` is not
there -- so a recipe line reads exactly as
it would on the host: an absolute argument, the path after a `=`, a relative one
that exists, each mounted at its own path and its real one. A binary built on
the host may need a newer glibc than the image's; build it in the image
(`release.py build`) instead.

`--hook` is the check: a Claude Code `PreToolUse` hook (`.claude/settings.json`)
handing it a Bash command, which it refuses when the command runs a built
binary or a profiler outside a container (`uncontained`), or builds or tests
with cargo on the host (`host_cargo`): a host build is unbounded in memory, and
can take the machine with it, so every one runs in the release image under a
limit (`release.py run -- cargo …`, `mise run check`). The printed recipes are
held to the same classifiers in `scripts/measurement/recipes/test_recipes.py`.
It refuses too an `rm` or
`rmdir` naming what it removes by a variable, a substitution or a glob, or
handed it by `xargs` (`unnamed_removal`): Claude Code holds some of those for a
person's approval even where its permissions are bypassed, and an unattended
session would wait on one for good.

Usage:

    python3 scripts/contained.py [--memory 4g] [-e NAME=VALUE] [--mount DIR] -- <command> [args...]
    python3 scripts/contained.py --print -- <command>   # the container line, not run
    python3 scripts/contained.py --hook < event.json    # exit 2 refuses
    cd scripts && uv run python -m unittest test_contained
"""

from __future__ import annotations

import argparse
import json
import os
import re
import shlex
import subprocess
import sys
from pathlib import Path
from typing import Iterable, Sequence

import container_runtime
from memory_limits import machine_bytes, size_bytes

REPO = Path(__file__).resolve().parent.parent

#: The limit a run is given unless it states one: above most readings' resident
#: sets, and far below the machine.
DEFAULT_MEMORY = "4g"

#: The largest limit a run may state, as a fraction of the machine's memory: a
#: limit near the machine's is no limit. **The one ceiling**, a figure's and a
#: leg's own container held to it as this script's is
#: (`measurement.preflight.memory_preflight`).
MAX_FRACTION = 0.5

#: Each path never mounted whole, however a command names it, beside a link
#: directly under `ROOT` (`_unmountable`). A directory below one is mounted, so
#: naming `/usr/bin/perf` still puts the host's `/usr/bin` over the image's;
#: name `perf`.
UNMOUNTABLE = frozenset(
    Path(p) for p in ("/", "/dev", "/etc", "/home", "/mnt", "/proc", "/sys", "/tmp", "/usr", "/var")
)
ROOT = Path("/")

#: Trees nothing under is mounted: the container has its own. `/dev/shm` is the
#: exception, being where warm inputs are staged.
VIRTUAL = (Path("/proc"), Path("/sys"), Path("/dev"))
STAGED = Path("/dev/shm")


def check_memory(size: str, machine: int, what: str = "--memory") -> None:
    """Refuse a limit past `MAX_FRACTION` of the machine's memory: this
    script's `--memory`, and each container a figure or a leg states, which
    `measurement.preflight.memory_preflight` refuses before the first reading."""
    if size_bytes(size) > machine * MAX_FRACTION:
        raise ValueError(
            f"{what} {size} is over {MAX_FRACTION:.0%} of this machine's "
            f"{machine / 1024**3:.1f} GiB: a limit near the machine's is no limit"
        )


def _unmountable(directory: Path) -> bool:
    """Whether `directory` is never mounted whole: one `UNMOUNTABLE` names, or
    a link directly under `/`. `/bin`, `/sbin` and `/lib` lead into `/usr` on a
    merged system, so mounting one would put the host's copy over the image's,
    at its target and where named alike."""
    return directory in UNMOUNTABLE or (directory.parent == ROOT and directory.is_symlink())


def _existing(path: Path) -> Path | None:
    """The directory a mount carries `path` in: `path` if it is one, the
    directory of a file or of a path not yet written, `None` where that is one
    never mounted whole."""
    if any(v == path or v in path.parents for v in VIRTUAL) and STAGED not in path.parents:
        return None
    for candidate in (path, *path.parents):
        if candidate.is_dir():
            return None if _unmountable(candidate) else candidate
        if candidate.exists():
            # A file is carried by its directory: a cache's map is saved beside
            # it, by a rename, which a file's own bind leaves out.
            continue
    return None


def _path_words(words: Iterable[str]) -> Iterable[str]:
    """Each word, the part of it after a `=`, and the words of one holding a
    shell string, which may name paths of its own."""
    for word in words:
        yield word
        yield word.partition("=")[2]
        if any(c.isspace() for c in word):
            try:
                inner = shlex.split(word, comments=True)
            except ValueError:
                continue
            for part in inner:
                yield part
                yield part.partition("=")[2]


def mounts(
    words: Iterable[str], cwd: Path, extra: Iterable[Path] = ()
) -> list[tuple[Path, Path]]:
    """The `(source, destination)` binds that let `words` run as written: the
    repository and what its top-level links lead to, the working directory,
    the directory of each path a word names, and each of `extra`, which a
    program reads without its command naming it — the binary `perf report`
    resolves a recording's symbols from.

    Each is mounted at its real path, so a link inside another mount leads
    there, and at the path as named where that differs and no mount already
    holds it, so a link outside every mount still resolves."""
    named: list[Path] = [REPO, cwd, *(p for p in REPO.iterdir() if p.is_symlink()), *extra]
    for part in _path_words(words):
        if part.startswith("/"):
            named.append(Path(part))
        elif part and not part.startswith("-") and (cwd / part).exists():
            named.append(cwd / part)
    dirs = []
    for path in named:
        at = _existing(Path(os.path.abspath(path)))
        if at is not None and at not in dirs:
            dirs.append(at)
    binds: list[tuple[Path, Path]] = []
    for real in sorted({Path(os.path.realpath(at)) for at in dirs}, key=lambda d: len(d.parts)):
        if not any(dest in real.parents for _, dest in binds):
            binds.append((real, real))
    for at in dirs:
        real = Path(os.path.realpath(at))
        held = any(dest == at or dest in at.parents for _, dest in binds)
        if real != at and not held:
            binds.append((real, at))
    # A parent before anything mounted inside it.
    return sorted(binds, key=lambda b: (len(b[1].parts), str(b[1])))


def argv(
    command: Sequence[str],
    memory: str = DEFAULT_MEMORY,
    env: Sequence[str] = (),
    image: str | None = None,
    cwd: Path | None = None,
    container: Sequence[str] | None = None,
    mount: Sequence[Path] = (),
) -> list[str]:
    """The container run executing `command` under `memory`.

    `image` is the release image's tag, built first when `None`
    (`release.ensure_image`). **Seccomp is unconfined**, as the suite's run is
    (`release.run_in_image`), so `perf_event_open` reaches the kernel, whose
    `perf_event_paranoid` then decides as it would on the host."""
    cwd = Path.cwd() if cwd is None else cwd
    container = container_runtime.container() if container is None else list(container)
    if image is None:
        import release

        image = release.ensure_image(container)
    out = [
        *container_runtime.run_argv(container), "--rm",
        "-m", memory, "--memory-swap", memory,
        "--security-opt", "seccomp=unconfined",
        *container_runtime.user_args(container, os.getuid(), os.getgid()),
        "-e", "HOME=/tmp",
        "-w", str(cwd),
    ]  # fmt: skip
    for pair in env:
        out += ["-e", pair]
    for source, at in mounts([*command, *env], cwd, mount):
        out += ["-v", f"{source}:{at}"]
    return [*out, image, *command]


# --- the check ---------------------------------------------------------------

#: Programs that run their arguments in a container: a segment naming one is
#: contained whatever it runs.
CONTAINERS = frozenset({"nerdctl", "docker", "podman", "ctr"})

#: Words that run the rest of a command line as a program, each with the flags
#: that take a value after them: as the next word, a value attached (`-n1`,
#: `--max-args=1`) being one word with its flag. A flag whose value is
#: optional takes one only attached, as `xargs`'s `-i`, `-l`, `-e` and their
#: long forms do, so it is not listed.
WRAPPERS: dict[str, frozenset[str]] = {
    "sudo": frozenset({"-u", "-g", "-C", "-D", "-h", "-p", "-r", "-t", "-U"}),
    "env": frozenset({"-u", "-C", "-S"}),
    "time": frozenset({"-f", "-o"}),
    "exec": frozenset({"-a"}),
    "nice": frozenset({"-n"}),
    "ionice": frozenset({"-c", "-n", "-p"}),
    "nohup": frozenset(),
    "setsid": frozenset(),
    "stdbuf": frozenset({"-i", "-o", "-e"}),
    "command": frozenset(),
    "builtin": frozenset(),
    "taskset": frozenset(),
    "timeout": frozenset({"-s", "-k"}),
    "xargs": frozenset({
        "-a", "-d", "-E", "-I", "-L", "-n", "-P", "-s", "--arg-file", "--delimiter",
        "--max-args", "--max-procs", "--max-chars", "--process-slot-var",
    }),
}

#: Words naming the program that follows them positionally: `timeout`'s
#: duration, `taskset`'s mask.
_POSITIONAL = {"timeout": 1, "taskset": 1}

#: Two-word wrappers (`_program`): `mise exec` and `mise x` run what follows
#: their `--`, or their `-c` string (`_mise_command`); `uv run` runs what
#: follows its options, of which these take a value after them.
MISE_EXEC = frozenset({"exec", "x"})
UV_RUN_VALUED = frozenset({
    "--with", "-w", "--with-editable", "--with-requirements", "-p", "--python",
    "--project", "--directory", "--package", "--extra", "--group", "--only-group",
    "--no-group", "--env-file", "--index", "--default-index", "--index-url",
    "--extra-index-url", "--cache-dir", "--config-file",
})  # fmt: skip

#: Words of the shell's grammar a simple command may follow in its segment.
KEYWORDS = frozenset({"if", "then", "elif", "else", "while", "until", "do", "{", "!"})

#: Shells whose `-c` string is itself checked.
SHELLS = frozenset({"sh", "bash", "zsh", "dash"})

#: Instruments that run what they are handed: refused outside a container.
#: `perf` only for the subcommands that run a program; `heaptrack_print` and
#: `perf report` read a file.
INSTRUMENTS = frozenset({"heaptrack", "valgrind", "strace", "ltrace", "hyperfine", "samply"})
PERF_RUNNING = frozenset({"record", "stat", "trace", "top", "mem", "sched", "c2c", "kmem", "lock"})

#: The programs this project builds that are told by file name wherever they
#: lie, the rest by `BUILT_DIRS`. `pgdt-elevate` is none: it
#: is a script, `pgdt_elevate.py`'s installed copy (`machine_setup.py`).
BUILT_RE = re.compile(r"^(pgdt(-(?!elevate$).+)?|gzip-inflate|peak-rss|count-instructions|gz_read|xz_decode)$")

#: Where a binary this project builds lives, as a path component.
BUILT_DIRS = ("target", "runs", "alloc-builds", "release-image")

#: Arguments that ask a binary about itself and run nothing.
SELF_REPORTS = frozenset({"--version", "-V", "--help", "-h"})

#: The cargo subcommands that build nothing, which run where they are. Every
#: other is refused on the host (`host_cargo`): a list of the ones that build
#: would miss a plugin that does, `cargo hack`, `llvm-cov` or `expand`, and
#: whatever is installed next. `run` and `bench` run a reading as well.
CARGO_BUILDING_NOTHING = frozenset({
    "fmt", "metadata", "tree", "update", "fetch", "vendor", "generate-lockfile", "search",
    "help", "locate-project", "pkgid", "verify-project", "read-manifest", "init", "new",
    "add", "remove", "rm", "clean", "owner", "login", "logout", "yank", "info", "config",
    "report", "uninstall", "version", "about",
})  # fmt: skip

#: cargo's own options that take the next word as their value, before its
#: subcommand.
CARGO_VALUED = frozenset({"-C", "--config", "-Z", "--color", "--explain"})

#: A heredoc's operator and delimiter: a quote around the delimiter, or a
#: backslash before it, makes the body literal; without one the shell expands
#: the body's substitutions. A `<<<` is a here-string, which opens no body.
_HEREDOC_RE = re.compile(r"(?<!<)<<(?!<)-?\s*(\\?)(['\"]?)([A-Za-z_][A-Za-z0-9_]*)\2")

#: What starts a word, so that a `#` after it starts a comment.
_WORD_START = frozenset(" \t\r\n;&|()")


def _uncommented(text: str) -> str:
    """`text` without its comments, read as a command line: a `#` starting a
    word outside quotes, to the end of its line, the newline kept. A `#`
    inside a word, as in `a#b`, `$#` or `${#x}`, is a character."""
    out: list[str] = []
    single = double = False
    i = 0
    while i < len(text):
        c = text[i]
        if single:
            single = c != "'"
        elif c == "\\":
            out.append(text[i : i + 2])
            i += 2
            continue
        elif c == "'" and not double:
            single = True
        elif c == '"':
            double = not double
        elif c == "#" and not double and (i == 0 or text[i - 1] in _WORD_START):
            end = text.find("\n", i)
            i = len(text) if end < 0 else end
            continue
        out.append(c)
        i += 1
    return "".join(out)


def _without_arithmetic(line: str) -> str:
    """`line` without its `((…))` and `$((…))` spans, whose `<<` is a shift."""
    i = line.find("((")
    while i >= 0:
        line = line[:i] + line[_closing(line, i + 1) + 1 :]
        i = line.find("((", i)
    return line


def _heredocs(command: str) -> tuple[str, list[tuple[str, bool, str]]]:
    """`command` without its heredoc bodies, and each body with the line that
    opened it and whether its delimiter was quoted. An operator in a comment
    or in arithmetic opens none."""
    out: list[str] = []
    bodies: list[tuple[str, bool, str]] = []
    pending: list[tuple[str, bool, str]] = []
    body: list[str] = []
    for line in command.split("\n"):
        if pending:
            if line.strip() == pending[0][2]:
                opened, quoted, _ = pending.pop(0)
                bodies.append((opened, quoted, "\n".join(body)))
                body = []
            else:
                body.append(line)
            continue
        out.append(line)
        operators = _HEREDOC_RE.finditer(_without_arithmetic(_uncommented(line)))
        pending += [(line, bool(m.group(1) or m.group(2)), m.group(3)) for m in operators]
    if pending:
        bodies.append((pending[0][0], pending[0][1], "\n".join(body)))
    return "\n".join(out), bodies


def _strip_heredocs(command: str) -> str:
    """`command` without its heredoc bodies, which are data, not commands."""
    return _heredocs(command)[0]


def _closing(text: str, start: int) -> int:
    """Where the `$(` whose body starts at `start` closes, or the end of
    `text`: parentheses counted, quoting not, as a guard need not be a shell."""
    depth = 1
    for i in range(start, len(text)):
        if text[i] == "(":
            depth += 1
        elif text[i] == ")":
            depth -= 1
            if depth == 0:
                return i
    return len(text)


def _substitutions(text: str, quotes: bool = True) -> list[str]:
    """The commands `text`'s `$(…)` and backquoted substitutions run, the
    outermost of each. With `quotes`, as the shell reads a command line: none
    inside single quotes or a comment, and those inside double quotes too.
    Without, as it reads an unquoted heredoc's body, where a quote and a `#`
    are characters."""
    if quotes:
        text = _uncommented(text)
    found: list[str] = []
    single = double = False
    i = 0
    while i < len(text):
        c = text[i]
        if single:
            single = c != "'"
        elif c == "\\":
            i += 1
        elif quotes and c == "'" and not double:
            single = True
        elif quotes and c == '"':
            double = not double
        elif text.startswith("$(", i):
            end = _closing(text, i + 2)
            found.append(text[i + 2 : end])
            i = end
        elif c == "`":
            end = i + 1
            while end < len(text) and text[end] != "`":
                end += 2 if text[end] == "\\" else 1
            found.append(text[i + 1 : end])
            i = end
        i += 1
    return found


def segments(command: str) -> list[list[str]]:
    """`command`'s simple commands, as words, split at `;`, `&&`, `||`, `|`,
    `&`, newlines and parentheses outside quotes; comments and heredoc bodies
    dropped."""
    return _segments(_strip_heredocs(command))


def _segments(stripped: str) -> list[list[str]]:
    """`segments` of a command whose heredoc bodies are already gone. Its
    comments go as `_substitutions` drops them: shlex's own would end a
    comment inside a word and take the newline after it, joining two lines'
    commands into one."""
    lexer = shlex.shlex(_uncommented(stripped), posix=True, punctuation_chars="();<>|&\n")
    lexer.commenters = ""
    lexer.whitespace = " \t\r"
    lexer.whitespace_split = True
    out: list[list[str]] = [[]]
    redirect = False
    for word in lexer:
        if word and all(c in "();|&\n" for c in word):
            out.append([])
            redirect = False
        elif word and all(c in "<>" for c in word):
            redirect = True
        elif redirect:
            redirect = False
        elif word:
            out[-1].append(word)
    return [seg for seg in out if seg]


#: A shell's options that take the next word as their value: `-o`/`+o` and
#: bash's `-O`/`+O` inside a cluster, as in `-euo pipefail`, and these whole.
_SHELL_VALUED = "oO"
_SHELL_VALUED_LONG = frozenset({"--rcfile", "--init-file"})


def _shell_reads(words: list[str]) -> tuple[str, str | None]:
    """What the shell `words` runs: `("c", string)` for a `-c` (`None` if no
    string follows), `("stdin", None)` with no script file or after `-s`,
    whose remaining words are positional parameters, else `("file", None)`."""
    i, string, stdin = 1, False, False
    while i < len(words):
        word = words[i]
        if word in ("-", "--"):
            i += 1
            break
        if word in _SHELL_VALUED_LONG:
            i += 2
        elif word.startswith("--"):
            i += 1
        elif len(word) > 1 and word[0] in "-+":
            string |= word[0] == "-" and "c" in word
            stdin |= word[0] == "-" and "s" in word
            i += 1 + sum(word[1:].count(f) for f in _SHELL_VALUED)
        else:
            break
    rest = words[i:]
    if string:
        return "c", rest[0] if rest else None
    return ("stdin", None) if stdin or not rest else ("file", None)


def _reads_a_script(opened: str) -> bool:
    """Whether the line that opened a heredoc has a shell reading its standard
    input as a script: one with no `-c` and no script file, or with `-s`, as
    in `bash <<EOF`, `bash -s a b <<EOF` or `cat <<EOF | sh`."""
    try:
        found = _segments(opened)
    except ValueError:
        return False
    for seg in found:
        words = _program(seg)
        if words and os.path.basename(words[0]) in SHELLS and _shell_reads(words)[0] == "stdin":
            return True
    return False


def _program(words: list[str]) -> list[str]:
    """`words` from the program a keyword, a wrapper or an assignment leaves
    running: `mise exec … --` and `uv run`'s among them. A `mise exec` with no
    `--` runs no program of its own here, its `-c` string being read by
    `_simple_commands`."""
    i = 0
    while i < len(words):
        word = words[i]
        name = os.path.basename(word)
        if word in KEYWORDS or re.match(r"^[A-Za-z_][A-Za-z0-9_]*=", word):
            i += 1
        elif name == "mise" and words[i + 1 : i + 2] and words[i + 1] in MISE_EXEC:
            rest = words[i + 2 :]
            if "--" not in rest:
                return words[i:]
            i += 3 + rest.index("--")
        elif name == "uv" and words[i + 1 : i + 2] == ["run"]:
            i += 2
            while i < len(words) and words[i].startswith("-") and words[i] != "--":
                i += 2 if words[i] in UV_RUN_VALUED else 1
            i += words[i : i + 1] == ["--"]
        elif name in WRAPPERS:
            takes = WRAPPERS[name]
            i += 1
            while i < len(words) and words[i].startswith("-"):
                i += 2 if words[i] in takes else 1
            while i < len(words) and name == "env" and "=" in words[i]:
                i += 1
            i += _POSITIONAL.get(name, 0)
        else:
            return words[i:]
    return []


def _mise_command(words: list[str]) -> str | None:
    """The string a `mise exec -c` runs, or `None`."""
    if os.path.basename(words[0]) != "mise" or words[1:2] == [] or words[1] not in MISE_EXEC:
        return None
    rest = words[2 : words.index("--") if "--" in words else len(words)]
    for k, word in enumerate(rest):
        if word in ("-c", "--command") and k + 1 < len(rest):
            return rest[k + 1]
        if word.startswith("--command="):
            return word.partition("=")[2]
    return None


def _built(program: str) -> bool:
    name = os.path.basename(program)
    if BUILT_RE.match(name) and ("/" in program or name == "pgdt"):
        return True
    parts = Path(program).parts
    return "/" in program and any(d in parts[:-1] for d in BUILT_DIRS)


def _simple_commands(command: str) -> Iterable[tuple[list[str], list[str]]]:
    """Each simple command in `command`, in a shell's `-c` string, in each
    substitution the shell runs and in a heredoc a shell reads as its script,
    as its segment and as the words from its program on, a container
    runtime's left out. An unquoted heredoc's other text stays data, only its
    substitutions run. A command that does not parse has none: the hook is a
    guard, not a shell.

    Known blind spots, the shell's own reading being out of reach: a string
    run by `eval`, as in `eval "target/release/pgdt …"`; a here-string a
    shell reads, as in `bash <<< '…'`; and a `)` quoted inside a
    substitution, as in `"$(echo ')'; …)"`, which ends it early, `_closing`
    counting parentheses and not quotes."""
    stripped, bodies = _heredocs(command)
    try:
        found = _segments(stripped)
    except ValueError:
        return
    for seg in found:
        words = _program(seg)
        if not words:
            continue
        name = os.path.basename(words[0])
        if name in CONTAINERS:
            continue
        if name in SHELLS:
            reads, string = _shell_reads(words)
            if reads == "c":
                if string is not None:
                    yield from _simple_commands(string)
                continue
        string = _mise_command(words)
        if string is not None:
            yield from _simple_commands(string)
            continue
        yield seg, words
    # The shell runs a substitution wherever it stands but in single quotes:
    # inside double quotes, in an assignment, in a body it expands.
    for sub in _substitutions(stripped):
        yield from _simple_commands(sub)
    for opened, quoted, body in bodies:
        if _reads_a_script(opened):
            yield from _simple_commands(body)
        elif not quoted:
            for sub in _substitutions(body, quotes=False):
                yield from _simple_commands(sub)


def uncontained(command: str) -> str | None:
    """The simple command in `command` that runs a reading outside a
    container, as text, or `None`.

    A reading is a built binary run (bar `--version` and `--help`) or an
    instrument running a program; a segment whose program is a container
    runtime is contained. A `cargo run` or `cargo bench` is `host_cargo`'s,
    refused for its build first."""
    for seg, words in _simple_commands(command):
        name = os.path.basename(words[0])
        args = words[1:]
        refused = (
            (_built(words[0]) and not (args and set(args) <= SELF_REPORTS))
            or name in INSTRUMENTS
            or (name == "perf" and next((a for a in args if not a.startswith("-")), "") in PERF_RUNNING)
        )
        if refused:
            return shlex.join(seg)
    return None


def _cargo_subcommand(args: list[str]) -> str | None:
    """The subcommand cargo's `args` run, past a `+toolchain` and cargo's own
    options; `None` for none, as in `cargo --version`."""
    i = 0
    while i < len(args):
        arg = args[i]
        if arg.startswith("+"):
            i += 1
        elif arg.startswith("-"):
            i += 2 if arg in CARGO_VALUED else 1
        else:
            return arg
    return None


def host_cargo(command: str) -> str | None:
    """The simple command in `command` that may build with cargo on the
    host, as text, or `None`: any cargo subcommand but those that build
    nothing (`CARGO_BUILDING_NOTHING`), behind a `+toolchain` or a wrapper as
    anywhere. cargo naming no subcommand, as in `cargo --version`, runs
    nothing. One run in a container, as `release.py run -- cargo …` or
    `contained.py -- cargo …` runs it, is not on the host."""
    for seg, words in _simple_commands(command):
        if os.path.basename(words[0]) == "cargo":
            sub = _cargo_subcommand(words[1:])
            if sub is not None and sub not in CARGO_BUILDING_NOTHING:
                return shlex.join(seg)
    return None


def unnamed_removal(command: str) -> str | None:
    """The `rm` or `rmdir` in `command` that names what it removes by a
    variable, a substitution or a glob, or that `xargs` runs, as text, or
    `None`. `xargs` adds the words it reads to the command, so what it
    removes is unwritten whatever paths it also names. Quoting is gone by
    here, so a quoted `*` is refused as a bare one is."""
    for seg, words in _simple_commands(command):
        removes = os.path.basename(words[0]) in ("rm", "rmdir")
        fed = any(os.path.basename(word) == "xargs" for word in seg[: len(seg) - len(words)])
        if removes and (fed or any(c in word for word in words[1:] for c in "$`*?[")):
            return shlex.join(seg)
    return None


REFUSAL = (
    "Refused: `{segment}` runs a reading outside a memory-limited container. "
    "Every run of a built binary or a profiler is made "
    "in the release image under a limit (docs/design/measurements.md, \"The apparatus\"): "
    "`python3 scripts/contained.py [--memory 4g] -- <command>`, binaries built in the "
    "image by `cd scripts && uv run release.py build`."
)


CARGO_REFUSAL = (
    "Refused: `{segment}` builds with cargo on the host, unbounded in memory, which can take "
    "the machine with it. Every cargo build or test runs in the release image under a limit "
    "(CLAUDE.md, \"Standing rules\"): `cd scripts && {cargo}`, the tree "
    "mounted, or `mise run check` for the round's checks; a binary to run or profile is built "
    "by `cd scripts && uv run release.py build`, a bench run by `release.py bench`. Nothing in "
    "the command was run."
)


REMOVAL_REFUSAL = (
    "Refused: `{segment}` names what it removes by a variable, a substitution, a glob or "
    "what `xargs` reads, which can stop this session until a person approves it. Write each "
    "path out in full, with no variable, no wildcard and no `xargs`: "
    "`rm /full/path/a /full/path/b`, or `rm -r` of a "
    "directory you made, by its full path. Nothing in the command was run."
)


def hook(stdin: str) -> int:
    """A `PreToolUse` event: 2, the refusal on stderr, for a Bash command
    that is uncontained, builds with cargo on the host or removes what it does
    not name (`refused`); 0 otherwise."""
    try:
        event = json.loads(stdin)
    except json.JSONDecodeError:
        return 0
    if event.get("tool_name") != "Bash":
        return 0
    command = (event.get("tool_input") or {}).get("command") or ""
    found = refused(command)
    if found is None:
        return 0
    print(found, file=sys.stderr)
    return 2


def refused(command: str) -> str | None:
    """The refusal `command` meets, with its simple command filled in, or
    `None`: one of `uncontained`'s, `host_cargo`'s and `unnamed_removal`'s,
    the first found, so no command is refused twice."""
    for find, refusal in (
        (uncontained, REFUSAL), (host_cargo, CARGO_REFUSAL), (unnamed_removal, REMOVAL_REFUSAL)
    ):  # fmt: skip
        segment = find(command)
        if segment is not None:
            cargo = _in_image(shlex.split(segment)) if find is host_cargo else ""
            return refusal.format(segment=segment, cargo=cargo)
    return None


def _in_image(words: list[str]) -> str:
    """The `release.py run` running the cargo command `words` hold, its
    variables kept before it, of which `release.run_env` forwards its own and
    drops the rest, and a `+toolchain` dropped, the image's being pinned."""
    cargo = _program(words)
    assigned = [w for w in words[: len(words) - len(cargo)] if re.match(r"^[A-Za-z_][A-Za-z0-9_]*=", w)]
    args = [w for w in cargo[1:] if not w.startswith("+")]
    return shlex.join([*assigned, "uv", "run", "release.py", "run", "--", "cargo", *args])


def main(args: Sequence[str] | None = None) -> int:
    p = argparse.ArgumentParser(
        prog="contained.py",
        description=__doc__.split("\n\n")[0],
        formatter_class=argparse.RawDescriptionHelpFormatter,
    )
    p.add_argument("--memory", default=DEFAULT_MEMORY, help=f"the container's limit (default: {DEFAULT_MEMORY})")
    p.add_argument("-e", "--env", action="append", default=[], help="NAME=VALUE in the container (repeatable)")
    p.add_argument(
        "--mount", action="append", default=[], type=Path,
        help="a directory to mount at its own path that the command does not name (repeatable)",
    )  # fmt: skip
    p.add_argument("--print", action="store_true", help="print the container line rather than run it")
    p.add_argument("--hook", action="store_true", help="read a PreToolUse event on stdin; exit 2 refuses")
    p.add_argument("command", nargs=argparse.REMAINDER, help="the command, after --")
    parsed = p.parse_args(args)
    if parsed.hook:
        return hook(sys.stdin.read())
    command = parsed.command[1:] if parsed.command[:1] == ["--"] else parsed.command
    if not command:
        p.error("a command, after --")
    try:
        check_memory(parsed.memory, machine_bytes())
    except ValueError as e:
        print(f"contained.py: {e}", file=sys.stderr)
        return 2
    line = argv(command, parsed.memory, parsed.env, mount=parsed.mount)
    if parsed.print:
        print(shlex.join(line))
        return 0
    return subprocess.run(line).returncode


if __name__ == "__main__":
    sys.exit(main())
