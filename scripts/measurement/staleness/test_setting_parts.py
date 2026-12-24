"""Tests of `measurement.staleness.setting_parts`."""

from __future__ import annotations

import unittest
import unittest.mock

from measurement.figures.declaration import Part
from measurement.staleness import setting_parts


RUST = """\
/// The default, which a doc comment may reword freely.
pub const DEFAULT_SIZE: usize = 1 << 20;

pub(crate) const POOL: usize =
    8 << 20;

#[cfg(a)]
pub const MARKER: &str = "a";
#[cfg(not(a))]
pub const MARKER: &str = "b";

const DEFAULT_SIZE_TOO: usize = 3;

/// A type holding a `;`, and a string holding one.
#[allow(dead_code)]
const MAGIC: [u8; 4] = [0x28, 0xb5, 0x2f, 0xfd];
const SEPARATOR: &str = "a;b";
"""

MANIFEST = """\
[features]
# The engine that ships.
default = ["zlib-rs"]
zlib-rs = ["dep:libz-rs-sys"]

[dependencies]
libz-rs-sys = { version = "=0.6.8", optional = true }
tokio = "1"

[profile.release]
lto = "fat"
"""

LOCK = """\
version = 4

[[package]]
name = "liblzma"
version = "0.4.8"

[[package]]
name = "mimalloc"
version = "0.1.50"

[[package]]
name = "mimalloc"
version = "0.1.40"
"""


class Value(unittest.TestCase):
    def test_a_const_is_its_item_alone(self):
        got = setting_parts.value(Part("x.rs", "DEFAULT_SIZE"), RUST)
        self.assertEqual(got, ("pub const DEFAULT_SIZE: usize = 1 << 20;",))

    def test_a_const_over_lines_is_folded(self):
        got = setting_parts.value(Part("x.rs", "POOL"), RUST)
        self.assertEqual(got, ("pub(crate) const POOL: usize = 8 << 20;",))

    def test_a_const_under_several_cfgs_is_each_declaration(self):
        got = setting_parts.value(Part("x.rs", "MARKER"), RUST)
        self.assertEqual(len(got), 2)

    def test_its_doc_comment_and_its_layout_are_not_the_setting(self):
        reworded = RUST.replace("which a doc comment may reword freely", "reworded").replace(
            "pub const DEFAULT_SIZE: usize = 1 << 20;", "pub const DEFAULT_SIZE: usize =\n    1 << 20;"
        )
        part = Part("x.rs", "DEFAULT_SIZE")
        self.assertEqual(setting_parts.value(part, RUST), setting_parts.value(part, reworded))

    def test_a_const_ends_at_its_first_semicolon_outside_brackets_and_strings(self):
        got = setting_parts.value(Part("x.rs", "MAGIC"), RUST)
        self.assertEqual(got, ("const MAGIC: [u8; 4] = [0x28, 0xb5, 0x2f, 0xfd];",))
        got = setting_parts.value(Part("x.rs", "SEPARATOR"), RUST)
        self.assertEqual(got, ('const SEPARATOR: &str = "a;b";',))

    def test_a_const_its_file_lacks_is_none(self):
        self.assertIsNone(setting_parts.value(Part("x.rs", "ABSENT"), RUST))

    def test_a_manifest_key_is_its_parsed_value(self):
        self.assertEqual(setting_parts.value(Part("Cargo.toml", "features.default"), MANIFEST), ["zlib-rs"])
        self.assertEqual(setting_parts.value(Part("Cargo.toml", "profile.release"), MANIFEST), {"lto": "fat"})

    def test_a_manifest_comment_is_not_the_setting(self):
        part = Part("Cargo.toml", "features")
        self.assertEqual(
            setting_parts.value(part, MANIFEST),
            setting_parts.value(part, MANIFEST.replace("# The engine that ships.", "# Reworded.")),
        )

    def test_a_manifest_key_it_lacks_is_none(self):
        self.assertIsNone(setting_parts.value(Part("Cargo.toml", "profile.release-thin"), MANIFEST))
        self.assertIsNone(setting_parts.value(Part("Cargo.toml", "features.default.x"), MANIFEST))

    def test_a_lock_package_is_every_entry_of_its_name(self):
        got = setting_parts.value(Part("Cargo.lock", "mimalloc"), LOCK)
        self.assertEqual([p["version"] for p in got], ["0.1.40", "0.1.50"])
        self.assertIsNone(setting_parts.value(Part("Cargo.lock", "xz4rust"), LOCK))

    def test_an_unreadable_manifest_is_none(self):
        self.assertIsNone(setting_parts.value(Part("Cargo.toml", "features"), "[features"))


class Attributes(unittest.TestCase):
    def test_each_declarations_attributes_but_its_doc(self):
        self.assertEqual(setting_parts.attributes(Part("x.rs", "MARKER"), RUST), ("cfg", "cfg"))
        self.assertEqual(setting_parts.attributes(Part("x.rs", "MAGIC"), RUST), ("allow",))
        self.assertEqual(setting_parts.attributes(Part("x.rs", "DEFAULT_SIZE"), RUST), ())

    def test_a_doc_attribute_and_a_comment_ending_like_an_item_are_not_read(self):
        text = '#[doc = "x"]\n// a comment;\n#[cfg(any(\n    a,\n    b,\n))]\nconst X: u8 = 1;\n'
        self.assertEqual(setting_parts.attributes(Part("x.rs", "X"), text), ("cfg",))


class Moved(unittest.TestCase):
    def moved(self, part: Part, before: str | None, after: str) -> bool:
        with (
            unittest.mock.patch.object(setting_parts.git, "_git", return_value=before),
            unittest.mock.patch.object(setting_parts.config, "REPO") as repo,
        ):
            (repo / part.path).read_text.return_value = after
            return setting_parts.moved(part, "base")

    def test_a_change_beside_the_part_does_not_move_it(self):
        part = Part("Cargo.toml", "features.default")
        self.assertFalse(self.moved(part, MANIFEST, MANIFEST.replace('tokio = "1"', 'tokio = "2"')))

    def test_a_change_to_its_value_moves_it(self):
        part = Part("Cargo.toml", "features.default")
        self.assertTrue(self.moved(part, MANIFEST, MANIFEST.replace('["zlib-rs"]', '["zlib"]')))

    def test_a_bump_of_one_locked_version_moves_the_package(self):
        part = Part("Cargo.lock", "mimalloc")
        self.assertTrue(self.moved(part, LOCK, LOCK.replace("0.1.40", "0.1.41")))
        self.assertFalse(self.moved(part, LOCK, LOCK.replace("0.4.8", "0.4.9")))

    def test_every_doubt_moves_it(self):
        part = Part("x.rs", "DEFAULT_SIZE")
        self.assertTrue(self.moved(part, None, RUST))
        self.assertTrue(self.moved(part, RUST.replace("DEFAULT_SIZE:", "RENAMED:"), RUST))
        self.assertTrue(self.moved(part, RUST, RUST.replace("DEFAULT_SIZE:", "RENAMED:")))

    def test_a_file_gone_from_the_tree_moves_it(self):
        part = Part("x.rs", "DEFAULT_SIZE")
        with (
            unittest.mock.patch.object(setting_parts.git, "_git", return_value=RUST),
            unittest.mock.patch.object(setting_parts.config, "REPO") as repo,
        ):
            (repo / part.path).read_text.side_effect = FileNotFoundError
            self.assertTrue(setting_parts.moved(part, "base"))


if __name__ == "__main__":
    unittest.main()
