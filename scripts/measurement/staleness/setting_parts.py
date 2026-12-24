"""Whether a range moved a setting's part (`declaration.Part`): its value read out of the file at
the range's base and in the tree, and compared."""

from __future__ import annotations

import re
import tomllib

from measurement import config
from measurement import git
from measurement.figures.declaration import Part


def value(part: Part, text: str) -> object | None:
    """What `part` names in `text`, the file's contents, or `None` where the file holds no such
    part or cannot be read as its kind.

    Read as the value the build sees, never as lines: a `const` item's text, whitespace folded,
    from its `const` to the first `;` after it, so its doc comment and a reflow are not the
    setting; a TOML key's parsed value, so a comment is not; a lock file's entries of one
    package, every version, so a bump of any is. A `const` declared under several `cfg`s is
    each declaration, in file order."""
    if part.path.endswith(".rs"):
        found = tuple(
            " ".join(text[m.start() : text.index(";", m.end()) + 1].split())
            for m in _const(part.name).finditer(text)
            if ";" in text[m.end() :]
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
