#!/usr/bin/env python3
"""Unit tests for unsafe_free.py, run with
`uv run python -m unittest test_unsafe_free`.

Stdlib `unittest`, no dependency added. The half that matters is not that a
clean graph passes -- the repo's own does that on every run, and the structural
test at the bottom is what asserts it -- but that each way of *not* carrying the
claim is caught. A check whose value is failing closed is worthless the moment
it can pass on something it did not read, so the cases below are mostly the
ones where a weaker implementation would print a clean line:

* a declaration that is present in the source but gated on a feature this
  configuration does not resolve;
* a declaration that is real but sits inside an inline `mod`, so it is not
  crate-wide;
* a build script, which is a second crate root the library's attribute does not
  reach;
* a build-dependency, drawn under a `[build-dependencies]` header, which is
  audited rather than skipped;
* a crate with nothing unpacked to read, which must be a failure and not a skip;
* a path package sharing a published one's name and version, which is read as
  its own crate rather than folded into the other;
* an allowlist entry with no subject left in the graph.

Each but the inline `mod`'s, which `inner_attributes` answers alone, builds a
small `CARGO_HOME` in a temp directory and feeds `check` a `cargo tree`
transcript, so none of them runs Cargo; `StructuralTest` runs
`cargo tree` over the real configuration.
"""

from __future__ import annotations

import io
import tempfile
import unittest
from pathlib import Path

import unsafe_free

REGISTRY = "index.crates.io-1949cf8c6b5b557f"


def write(path: Path, text: str) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text, encoding="utf-8")


class Fixture:
    """A `CARGO_HOME` with unpacked crates in it, and a repo beside it."""

    def __init__(self, root: Path) -> None:
        self.root = root
        self.cargo_home = root / "cargo"
        self.repo = root / "repo"
        self.repo.mkdir(parents=True, exist_ok=True)
        (self.cargo_home / "registry" / "src" / REGISTRY).mkdir(parents=True)

    def crate(self, name: str, version: str, lib: str, manifest: str = "") -> Path:
        directory = (
            self.cargo_home / "registry" / "src" / REGISTRY / f"{name}-{version}"
        )
        write(directory / "Cargo.toml", manifest or f'[package]\nname = "{name}"\n')
        write(directory / "src" / "lib.rs", lib)
        return directory

    def check(self, tree: str, allowlist: dict[str, str] | None = None):
        out = io.StringIO()
        code = unsafe_free.check(
            repo=self.repo,
            cargo_homes=(self.cargo_home,),
            tree_text=tree,
            allowlist=allowlist or {},
            out=out,
        )
        return code, out.getvalue()


class ParseTreeTest(unittest.TestCase):
    def test_reads_the_drawing_the_features_and_the_path_source(self) -> None:
        crates, problems = unsafe_free.parse_tree(
            "pgdt-xz-seek v0.1.0 (/tmp/repo) xz4rust\n"
            "├── crc v3.4.0 \n"
            "│   └── crc-catalog v2.5.0 \n"
            "└── xz4rust v0.2.3 alloc,bcj,delta,no_unsafe,std\n"
        )
        self.assertEqual(problems, [])
        by_name = {c.name: c for c in crates}
        self.assertEqual(set(by_name), {"pgdt-xz-seek", "crc", "crc-catalog", "xz4rust"})
        self.assertEqual(by_name["pgdt-xz-seek"].source, "/tmp/repo")
        self.assertEqual(by_name["pgdt-xz-seek"].features, frozenset({"xz4rust"}))
        self.assertEqual(by_name["crc"].features, frozenset())
        self.assertIn("no_unsafe", by_name["xz4rust"].features)

    def test_a_repeated_subtree_does_not_erase_the_features(self) -> None:
        """A `(*)` line repeats a printed entry and is skipped, so a crate's
        features are read once, from its full entry."""
        crates, problems = unsafe_free.parse_tree(
            "a v1.0.0 one,two\n└── b v1.0.0 \na v1.0.0 one,two (*)\n"
        )
        self.assertEqual(problems, [])
        self.assertEqual(len(crates), 2)
        self.assertEqual(
            next(c for c in crates if c.name == "a").features, frozenset({"one", "two"})
        )

    def test_a_proc_macro_annotation_is_not_read_as_a_source(self) -> None:
        crates, _ = unsafe_free.parse_tree("m v1.0.0 (proc-macro) \n")
        self.assertIsNone(crates[0].source)

    def test_a_build_dependency_is_read_under_its_section_line(self) -> None:
        crates, problems = unsafe_free.parse_tree(
            "a v1.0.0 \n"
            "├── b v1.0.0 \n"
            "[build-dependencies]\n"
            "└── cc v1.4.4 parallel\n"
            "    └── shlex v1.3.0 \n"
        )
        self.assertEqual(problems, [])
        self.assertEqual({c.name for c in crates}, {"a", "b", "cc", "shlex"})

    def test_one_name_and_version_from_two_sources_is_two_crates(self) -> None:
        """A `[patch]`ed or vendored copy beside the published one: each is a
        source of its own, so neither is skipped as the other's repeat."""
        crates, problems = unsafe_free.parse_tree(
            "a v1.0.0 \n├── b v1.0.0 std\n└── c v1.0.0 \n    └── b v1.0.0 (/vendor/b) \n"
        )
        self.assertEqual(problems, [])
        self.assertEqual(
            sorted(c.id for c in crates if c.name == "b"),
            ["b 1.0.0", "b 1.0.0 (/vendor/b)"],
        )

    def test_a_section_it_was_not_asked_for_is_a_problem(self) -> None:
        _, problems = unsafe_free.parse_tree("a v1.0.0 \n[dev-dependencies]\n└── t v1.0.0 \n")
        self.assertEqual(len(problems), 1)
        self.assertIn("[dev-dependencies]", problems[0])

    def test_a_line_it_cannot_parse_is_a_problem(self) -> None:
        _, problems = unsafe_free.parse_tree("this is not a package\n")
        self.assertTrue(problems)


class InnerAttributeTest(unittest.TestCase):
    def test_walks_comments_and_stops_at_the_first_item(self) -> None:
        attrs = unsafe_free.inner_attributes(
            "//! docs\n"
            "// a line comment\n"
            "/* a /* nested */ block */\n"
            "#![no_std]\n"
            "#![forbid(unsafe_code)]\n"
            "\n"
            "pub mod inner {\n"
            "    #![allow(unsafe_code)]\n"
            "}\n"
        )
        self.assertEqual([a for _, a in attrs], ["no_std", "forbid(unsafe_code)"])
        self.assertEqual(attrs[1][0], 5)

    def test_a_declaration_inside_an_inline_mod_is_not_crate_wide(self) -> None:
        attrs = unsafe_free.inner_attributes(
            "pub mod inner {\n    #![deny(unsafe_code)]\n}\n"
        )
        self.assertEqual(attrs, [])

    def test_a_bracket_inside_a_string_does_not_close_the_attribute(self) -> None:
        attrs = unsafe_free.inner_attributes('#![doc = "a ] bracket"]\n#![deny(unsafe_code)]\n')
        self.assertEqual([a for _, a in attrs], ['doc = "a ] bracket"', "deny(unsafe_code)"])


class CfgTest(unittest.TestCase):
    def test_a_feature_predicate_reads_the_resolved_set(self) -> None:
        on = frozenset({"no_unsafe"})
        self.assertIs(unsafe_free.eval_cfg('feature = "no_unsafe"', on), True)
        self.assertIs(unsafe_free.eval_cfg('feature = "other"', on), False)

    def test_not_all_and_any(self) -> None:
        on = frozenset({"a"})
        self.assertIs(unsafe_free.eval_cfg('not(feature = "a")', on), False)
        self.assertIs(
            unsafe_free.eval_cfg('all(feature = "a", feature = "b")', on), False
        )
        self.assertIs(
            unsafe_free.eval_cfg('any(feature = "a", feature = "b")', on), True
        )

    def test_anything_it_does_not_understand_is_unknown_not_a_guess(self) -> None:
        on = frozenset({"a"})
        self.assertIsNone(unsafe_free.eval_cfg('target_arch = "x86_64"', on))
        self.assertIsNone(unsafe_free.eval_cfg('not(target_arch = "x86_64")', on))
        self.assertIsNone(
            unsafe_free.eval_cfg('all(feature = "a", target_arch = "x86_64")', on)
        )
        # A False term settles an `all` without needing the unknown one.
        self.assertIs(
            unsafe_free.eval_cfg('all(feature = "b", target_arch = "x86_64")', on), False
        )
        # And a True term settles an `any`.
        self.assertIs(
            unsafe_free.eval_cfg('any(feature = "a", target_arch = "x86_64")', on), True
        )


class DeclarationTest(unittest.TestCase):
    def test_forbid_and_deny_count_and_warn_does_not(self) -> None:
        none: frozenset[str] = frozenset()
        self.assertTrue(unsafe_free.declares_no_unsafe("forbid(unsafe_code)", none))
        self.assertTrue(
            unsafe_free.declares_no_unsafe("deny(missing_docs, unsafe_code)", none)
        )
        self.assertFalse(unsafe_free.declares_no_unsafe("warn(unsafe_code)", none))
        self.assertFalse(unsafe_free.declares_no_unsafe("deny(clippy::pedantic)", none))

    def test_a_gated_declaration_counts_only_when_the_feature_resolves(self) -> None:
        attr = 'cfg_attr(feature = "no_unsafe", deny(unsafe_code))'
        self.assertTrue(
            unsafe_free.declares_no_unsafe(attr, frozenset({"no_unsafe"}))
        )
        self.assertFalse(unsafe_free.declares_no_unsafe(attr, frozenset()))
        self.assertTrue(unsafe_free.gated_declaration(attr))


class GraphTest(unittest.TestCase):
    def setUp(self) -> None:
        self._tmp = tempfile.TemporaryDirectory()
        self.fx = Fixture(Path(self._tmp.name))
        self.addCleanup(self._tmp.cleanup)

    def clean_graph(self) -> str:
        self.fx.crate("clean", "1.0.0", "#![forbid(unsafe_code)]\n")
        self.fx.crate(
            "gated",
            "2.0.0",
            '#![cfg_attr(feature = "no_unsafe", deny(unsafe_code))]\n',
        )
        return "clean v1.0.0 \n└── gated v2.0.0 no_unsafe\n"

    def test_a_graph_that_carries_the_claim_passes(self) -> None:
        code, text = self.fx.check(self.clean_graph())
        self.assertEqual(code, 0, text)
        self.assertIn("Nothing in this graph permits `unsafe`", text)

    def test_a_crate_with_no_declaration_fails_and_is_named(self) -> None:
        self.fx.crate("loose", "1.0.0", "pub fn f() {}\n")
        code, text = self.fx.check("loose v1.0.0 \n")
        self.assertEqual(code, 1)
        self.assertIn("loose 1.0.0", text)
        self.assertIn("permits `unsafe`", text)

    def test_a_declaration_gated_on_an_unresolved_feature_fails(self) -> None:
        """The case the whole `{f}` half of the command exists for: the
        attribute is in the source and means nothing here."""
        self.fx.crate(
            "gated", "2.0.0", '#![cfg_attr(feature = "no_unsafe", deny(unsafe_code))]\n'
        )
        code, text = self.fx.check("gated v2.0.0 alloc,std\n")
        self.assertEqual(code, 1)
        self.assertIn("not true under the features this configuration resolves", text)
        self.assertIn("alloc, std", text)

    def test_a_crate_with_nothing_unpacked_fails_rather_than_skipping(self) -> None:
        code, text = self.fx.check("absent v9.9.9 \n")
        self.assertEqual(code, 1)
        self.assertIn("no unpacked source", text)
        self.assertIn("build the configuration first", text)

    def test_a_build_dependency_without_a_declaration_fails(self) -> None:
        self.fx.crate("clean", "1.0.0", "#![forbid(unsafe_code)]\n")
        self.fx.crate("cc", "1.4.4", "pub fn compile() {}\n")
        code, text = self.fx.check(
            "clean v1.0.0 \n[build-dependencies]\n└── cc v1.4.4 parallel\n"
        )
        self.assertEqual(code, 1)
        self.assertIn("cc 1.4.4", text)
        self.assertIn("permits `unsafe`", text)

    def test_a_build_script_is_a_second_crate_root(self) -> None:
        directory = self.fx.crate("built", "1.0.0", "#![forbid(unsafe_code)]\n")
        write(directory / "build.rs", "fn main() {}\n")
        code, text = self.fx.check("built v1.0.0 \n")
        self.assertEqual(code, 1)
        self.assertIn("build script root", text)

    def test_build_false_leaves_only_the_library(self) -> None:
        directory = self.fx.crate(
            "built",
            "1.0.0",
            "#![forbid(unsafe_code)]\n",
            manifest='[package]\nname = "built"\nbuild = false\n',
        )
        write(directory / "build.rs", "fn main() {}\n")
        code, text = self.fx.check("built v1.0.0 \n")
        self.assertEqual(code, 0, text)

    def test_a_manifest_lib_path_is_followed(self) -> None:
        directory = (
            self.fx.cargo_home / "registry" / "src" / REGISTRY / "odd-1.0.0"
        )
        write(
            directory / "Cargo.toml",
            '[package]\nname = "odd"\n\n[lib]\npath = "lib/entry.rs"\n',
        )
        write(directory / "lib" / "entry.rs", "#![forbid(unsafe_code)]\n")
        write(directory / "src" / "lib.rs", "pub fn decoy() {}\n")
        code, text = self.fx.check("odd v1.0.0 \n")
        self.assertEqual(code, 0, text)

    def test_a_path_package_is_read_from_its_own_directory(self) -> None:
        write(self.fx.repo / "Cargo.toml", '[package]\nname = "here"\n')
        write(self.fx.repo / "src" / "lib.rs", "#![forbid(unsafe_code)]\n")
        code, text = self.fx.check(f"here v0.1.0 ({self.fx.repo}) \n")
        self.assertEqual(code, 0, text)
        self.assertIn("src/lib.rs", text)

    def test_a_path_copy_of_a_published_crate_is_read_on_its_own(self) -> None:
        """The published `twin` declares; the path one beside it, same name
        and version, does not, and is the one named."""
        self.fx.crate("a", "1.0.0", "#![forbid(unsafe_code)]\n")
        self.fx.crate("twin", "1.0.0", "#![forbid(unsafe_code)]\n")
        local = self.fx.root / "local-twin"
        write(local / "Cargo.toml", '[package]\nname = "twin"\n')
        write(local / "src" / "lib.rs", "pub fn f() {}\n")
        code, text = self.fx.check(
            f"a v1.0.0 \n├── twin v1.0.0 \n└── twin v1.0.0 ({local}) \n"
        )
        self.assertEqual(code, 1, text)
        self.assertIn(f"twin 1.0.0 ({local}): lib root", text)
        self.assertNotIn("twin 1.0.0: lib root", text)
        self.assertIn(f"source: {local}", text)

    def test_an_empty_graph_is_a_failure_not_a_clean_run(self) -> None:
        code, text = self.fx.check("\n")
        self.assertEqual(code, 1)
        self.assertIn("nothing was checked", text)

    def test_the_allowlist_exempts_a_crate_and_prints_its_reason(self) -> None:
        self.fx.crate("loose", "1.0.0", "pub fn f() {}\n")
        code, text = self.fx.check(
            "loose v1.0.0 \n", allowlist={"loose 1.0.0": "KD9 — a reason"}
        )
        self.assertEqual(code, 0, text)
        self.assertIn("allowlisted — KD9 — a reason", text)

    def test_an_allowlist_entry_with_no_subject_fails(self) -> None:
        code, text = self.fx.check(
            self.clean_graph(), allowlist={"gone 1.0.0": "KD9 — a reason"}
        )
        self.assertEqual(code, 1)
        self.assertIn("an exception with no subject", text)


class CargoHomesTest(unittest.TestCase):
    """The image's `CARGO_HOME` is read first and the host's after it."""

    def setUp(self) -> None:
        self._tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self._tmp.cleanup)
        self.image = Fixture(Path(self._tmp.name) / "image")
        self.host = Fixture(Path(self._tmp.name) / "host")
        self.roots = [
            root
            for home in (self.image.cargo_home, self.host.cargo_home)
            for root in unsafe_free.registry_roots(home)
        ]

    def test_a_crate_in_both_is_read_from_the_image(self) -> None:
        image = self.image.crate("both", "1.0.0", "#![forbid(unsafe_code)]\n")
        self.host.crate("both", "1.0.0", "#![forbid(unsafe_code)]\n")
        crate = unsafe_free.Crate("both", "1.0.0", None)
        self.assertEqual(unsafe_free.resolve_source(crate, self.roots), (image, None))

    def test_a_crate_only_the_host_unpacked_is_found_there(self) -> None:
        host = self.host.crate("hostonly", "1.0.0", "#![forbid(unsafe_code)]\n")
        crate = unsafe_free.Crate("hostonly", "1.0.0", None)
        self.assertEqual(unsafe_free.resolve_source(crate, self.roots), (host, None))

    def test_the_default_puts_the_release_state_first(self) -> None:
        import release

        homes = unsafe_free.default_cargo_homes()
        self.assertEqual(homes[0], release.state_dirs()["cargo-home"])
        self.assertEqual(len(homes), 2)


class StructuralTest(unittest.TestCase):
    """The real check over the real tree, which is how `check.py` runs it.

    Its own `cargo tree` unpacks every registry source it prints into the
    host's `CARGO_HOME`, which the check reads after the release image's, so a
    failure here is a real one.
    """

    def test_the_repository_carries_the_claim(self) -> None:
        out = io.StringIO()
        code = unsafe_free.check(out=out)
        self.assertEqual(code, 0, out.getvalue())
        self.assertEqual(unsafe_free.ALLOWLIST, {})


if __name__ == "__main__":
    unittest.main()
