"""Whether a range moved a setting's part (`declaration.Part`): its value read out of the file at
the range's base and in the tree, and compared.

*Rejected:* the range's changed lines intersected with the part's span at each end. They take a
figure on a reflow, a comment beside the part, the item moved within its file and a change
reverted inside the range, none of which changes what the build compiles, and both ends are
read to place the part either way. For a `const` whose initializer names no other item and
which carries no attribute but its doc, every change to its value is a change to the text
compared; `test_register.SettingFigures` holds each named one to that."""

from __future__ import annotations

import re
import tomllib

from measurement import config
from measurement import git
from measurement.figures.declaration import Part


def value(part: Part, text: str) -> object | None:
    """What `part` names in `text`, the file's contents, or `None` where the file holds no such
    part or cannot be read as its kind.

    Read as a value, never as lines: a `const` item's text, whitespace folded, from its line's
    start, visibility included, to the first `;` outside brackets and string literals, so a
    `[u8; 4]` type is part of it and its doc comment and a reflow are not the setting, though a
    comment inside the item is; a TOML key's
    parsed value, so a comment is not, and an entry inheriting from the workspace
    (`workspace = true`) is that entry, not the root manifest's; a lock file's entries of one
    package, every version, so a bump of any is. A `const` declared under several `cfg`s is
    each declaration, in file order, without its attributes."""
    if part.path.endswith(".rs"):
        found = tuple(
            " ".join(text[m.start() : end].split())
            for m in _const(part.name).finditer(text)
            if (end := _item_end(text, m.end())) is not None
        )
        return found or None
    try:
        doc = tomllib.loads(text)
    except tomllib.TOMLDecodeError:
        return None
    if part.path.endswith("Cargo.lock"):
        found = sorted(
            (p for p in doc.get("package", ()) if p.get("name") == part.name),
            key=lambda p: str(p.get("version")),
        )
        return found or None
    node: object = doc
    for key in part.name.split("."):
        if not isinstance(node, dict) or key not in node:
            return None
        node = node[key]
    return node


def attributes(part: Part, text: str) -> tuple[str, ...]:
    """The names of the outer attributes on each declaration of the `const` `part` names in
    `text`, a `.rs` file's contents, in file order, `doc` left out: what `value` does not read,
    so a `#[cfg]` choosing between declarations is no change it sees. Read from the lines
    directly above the item, back to a blank line or the end of the one before it, comment
    lines skipped."""
    found: list[str] = []
    for m in _const(part.name).finditer(text):
        above: list[str] = []
        for line in reversed(text[: m.start()].splitlines()):
            stripped = line.strip()
            if stripped.startswith("//"):
                continue
            if not stripped or stripped.endswith((";", "{", "}")):
                break
            above.append(stripped)
        found.extend(n for n in re.findall(r"#\s*\[\s*([\w:]+)", " ".join(reversed(above))) if n != "doc")
    return tuple(found)


def _item_end(text: str, start: int) -> int | None:
    """Just past the `;` ending the item whose text runs on from `start`: the first at bracket
    depth zero outside a string literal, or `None` where none does."""
    depth = 0
    i = start
    while i < len(text):
        c = text[i]
        if c == '"':
            i += 1
            while i < len(text) and text[i] != '"':
                i += 2 if text[i] == "\\" else 1
        elif c in "([{":
            depth += 1
        elif c in ")]}":
            depth -= 1
        elif c == ";" and depth <= 0:
            return i + 1
        i += 1
    return None


def _const(name: str) -> re.Pattern[str]:
    return re.compile(rf"^[ \t]*(?:pub(?:\([^)]*\))?[ \t]+)?const[ \t]+{re.escape(name)}[ \t]*:", re.M)


def moved(part: Part, base: str) -> bool:
    """Whether the tree's value of `part` differs from `base`'s, which `stale.gated` asks of a
    named part whose file the range changed. Every doubt moves it: a file absent at either end,
    or a part either cannot be read for — so a gate takes the figure rather than leaving a
    setting it could not read untimed."""
    before = git._git(["show", f"{base}:{part.path}"])
    try:
        after = (config.REPO / part.path).read_text()
    except OSError:
        return True
    if before is None:
        return True
    was, now = value(part, before), value(part, after)
    return was is None or now is None or was != now
