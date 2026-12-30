"""Tests of `measurement.figures.register`."""

from __future__ import annotations

import re
import tomllib
import unittest
import unittest.mock

import concepts

from measurement import config
from measurement import count_pair
from measurement import inputs
from measurement.figures import declaration
from measurement.figures import register
from measurement.staleness import outside_sections
from measurement.staleness import setting_parts


class Register(unittest.TestCase):
    def test_ids_are_unique(self):
        ids = [f.id for f in register.ALL_FIGURES]
        self.assertEqual(len(ids), len(set(ids)))

    def test_every_figure_declares_what_invalidates_it(self):
        # A figure that cannot say what invalidates it is one nobody has
        # thought about.
        for fig in register.ALL_FIGURES:
            with self.subTest(figure=fig.id):
                self.assertTrue(fig.depends)

    def test_every_declared_path_exists(self):
        for fig in register.ALL_FIGURES:
            for dep in fig.depends:
                with self.subTest(figure=fig.id, dep=dep):
                    self.assertTrue((config.REPO / dep).exists(), dep)

    def test_a_mechanism_declares_each_module_beneath_one_it_names(self):
        # A declared path is matched by prefix and `ledger.rs` is not one of
        # `ledger/`, so a module split out of a declared one is in no figure's
        # range until it is named, and a change to it stales nothing.
        beneath = (
            (declaration.STREAM, "crates/pgdt-mapping/src/backfill"),
            (declaration.STREAM, "crates/pgdt-mapping/src/forward"),
            (declaration.STREAM, "crates/pgdt-query/src/stream"),
            (declaration.READ, "crates/pgdt-io/src/kept"),
            (declaration.READ, "crates/pgdt-io/src/ledger"),
            (declaration.NESTED, "crates/pgdt-codec/src/value/nested/input"),
            (declaration.NESTED, "crates/pgdt-codec/src/value/nested/output"),
            (declaration.NESTED, "crates/pgdt-query/src/batch"),
        )
        for declared, module in beneath:
            names = self._modules_beneath(module)
            self.assertTrue(names, module)
            for path in (f"{module}.rs", *names):
                with self.subTest(module=module, path=path):
                    self.assertIn(path, declared)

    def _modules_beneath(self, module: str) -> list[str]:
        """Every file `module` declares at any depth, but one under `#[cfg(test)]`."""
        text = (config.REPO / f"{module}.rs").read_text()
        found = []
        for test, name in re.findall(r"^(#\[cfg\(test\)\]\n)?(?:pub(?:\([^)]*\))? )?mod (\w+);", text, re.M):
            if not test:
                found += [f"{module}/{name}.rs", *self._modules_beneath(f"{module}/{name}")]
        return found

    def test_every_figure_reading_a_run_declares_the_runs_read(self):
        # An `INSERT` run's input reaches the run's state and the tuple reader,
        # which no `COPY` input does (`KD9`), so a figure reading one is moved
        # by them.
        runs = {*inputs.INSERT_RUN_INPUTS, *(n for n in inputs.LONG_LINE_INPUTS if "_insert_" in n)}
        reading = [
            fig
            for fig in register.EVERY_FIGURE
            if runs & set(fig.read_inputs)
        ]
        self.assertTrue(reading)
        for fig in reading:
            with self.subTest(figure=fig.id):
                for path in declaration.INSERT_RUN:
                    self.assertIn(path, fig.depends)

    def test_every_named_input_is_defined(self):
        for fig in register.FIGURES:
            for name in fig.read_inputs:
                with self.subTest(figure=fig.id, input=name):
                    self.assertIn(name, inputs.INPUTS)

    def test_a_borrower_is_declared_after_what_it_borrows_from(self):
        order = [f.id for f in register.FIGURES]
        for fig in register.FIGURES:
            for dep in fig.requires:
                with self.subTest(figure=fig.id, requires=dep):
                    self.assertLess(order.index(dep), order.index(fig.id))

    def test_every_defined_input_is_consumed(self):
        """An input no figure takes is a control that goes stale in silence.

        `one_block` was exactly that: the doc quoted a one-block parse at
        "under 10 ms" and gave the command that regenerates the *input*, while
        no figure took the reading — so nothing re-took it when the code it
        controls for moved.

        **An input `--count-pair` counts is taken too**: every pair re-reads
        it, regenerated where its stamp moved, so it is no control left
        behind, and a pair's counts are never a quoted number, so none can go
        stale. No input is a count's alone today: `insert_held`, the per-line
        join's, is `held-unit-join`'s too, its cost being wakes a count does
        not see.

        **So is the plaintext a taken input derives from**: its stamp folds
        into the derivation's, so it is regenerated whenever the file a figure
        reads is, as `zstd-resident`'s `long` frame's `control_long` is."""
        used = {
            n
            for f in register.SELECTABLE
            for n in f.read_inputs
        } | {name for *_, name in count_pair.COUNT_PAIR_SHAPES}
        used |= {inputs.INPUTS[n].derives_from for n in used if inputs.INPUTS[n].derives_from}
        self.assertEqual(sorted(set(inputs.INPUTS) - used), [])

    def test_the_quadratic_carries_its_one_block_control(self):
        # The series says a cost rises with block count; only the control says
        # how much of the cost *is* block count.
        fig = register.FIGURES_BY_ID["per-block-quadratic"]
        self.assertIn("one_block", fig.warm_inputs)
        self.assertEqual(register._QUADRATIC_ROWS[0][0], "one_block")

    def test_every_generator_named_by_an_input_exists(self):
        for spec in inputs.INPUTS.values():
            with self.subTest(input=spec.name):
                self.assertTrue((config.SCRIPTS / spec.generator).exists())


class Tree(unittest.TestCase):
    """Every production `.rs` under `crates/*/src/`, declared by some figure or in
    `declaration.UNTIMED` with its reason."""

    files: set[str]

    @classmethod
    def setUpClass(cls) -> None:
        # Once for the class: it reads every source file.
        held = concepts.production_files(config.REPO)
        cls.files = {concepts.located(c, f) for c, files in held.items() if c != concepts.SCRIPTS for f in files}

    def test_every_production_file_is_declared_or_named_untimed(self):
        # A file in neither is one whose change stales nothing and no gate takes
        # a figure for.
        self.assertTrue(self.files)
        placed = tuple(d for fig in register.EVERY_FIGURE for d in fig.depends) + tuple(declaration.UNTIMED)
        self.assertEqual(sorted(f for f in self.files if not _within(f, placed)), [])

    def test_no_file_is_both(self):
        untimed = [f for f in self.files if _within(f, tuple(declaration.UNTIMED))]
        for fig in register.EVERY_FIGURE:
            both = [f for f in untimed if _within(f, fig.depends)]
            with self.subTest(figure=fig.id):
                self.assertEqual(sorted(both), [])

    def test_every_untimed_path_names_a_production_file(self):
        for path, why in declaration.UNTIMED.items():
            with self.subTest(path=path):
                self.assertTrue(why)
                if path.endswith("/"):
                    self.assertTrue(any(f.startswith(path) for f in self.files))
                else:
                    self.assertIn(path, self.files)

    def test_a_file_untimed_for_its_re_exports_holds_nothing_else(self):
        item = re.compile(
            r"(?:pub(?:\([^)]*\))? )?"
            r"(?:mod \w+(?:;| \{)|use [^;]+;|type [^;]+;|const [^;({]+;)|\}"
        )
        for path, why in declaration.UNTIMED.items():
            if why != declaration.REEXPORTS:
                continue
            text = (config.REPO / path).read_text()
            text = re.sub(r"^\s*//.*$|^\s*#!?\[.*\]$", "", text, flags=re.M)
            with self.subTest(path=path):
                self.assertEqual(item.sub("", text).split(), [])


class Untaken(unittest.TestCase):
    """An instrument that is built and whose figure has not been taken.

    It has to be selectable and runnable, and it must not be mistaken for a
    figure the doc is missing — those pull in opposite directions, which is why
    the two registers are separate.

    What an entry waits on is a **commit to name** as its sitting, since a
    figure published outside a stamped sweep declares one inside its own marker
    and a sitting taken from a tree that carries the instrument uncommitted has
    none. `xz-decode-scaling`, the two `parallel-*` figures, `release-profile`,
    `inflate-throughput`, `gzseek-backend`, `gzseek-spacing` and
    `first-parse-readers` each waited here for exactly that and left when the
    commit existed."""

    def test_an_untaken_instrument_is_not_a_figure_the_doc_must_carry(self):
        for fig in register.UNTAKEN:
            with self.subTest(figure=fig.id):
                self.assertNotIn(fig, register.ALL_FIGURES)

    def test_a_sweep_does_not_take_it(self):
        # `--all` is `FIGURES`; an untaken instrument needs asking for by name.
        for fig in register.UNTAKEN:
            with self.subTest(figure=fig.id):
                self.assertNotIn(fig.id, [f.id for f in register.FIGURES])

    def test_it_is_still_selectable_by_name(self):
        for fig in register.UNTAKEN:
            with self.subTest(figure=fig.id):
                got = [f.id for f in outside_sections.resolve_selection([fig.id])]
                self.assertEqual(got, [fig.id])

    def test_its_inputs_and_declared_paths_are_real(self):
        # The structural checks `Register` applies to a figure apply here too:
        # an instrument nobody can stage is not built.
        for fig in register.UNTAKEN:
            for name in fig.read_inputs:
                with self.subTest(figure=fig.id, input=name):
                    self.assertIn(name, inputs.INPUTS)
            for path in fig.depends:
                with self.subTest(figure=fig.id, path=path):
                    self.assertTrue((config.REPO / path).exists(), path)

    def test_no_id_collides_with_a_figure(self):
        ids = [f.id for f in register.ALL_FIGURES] + [f.id for f in register.UNTAKEN]
        self.assertEqual(len(ids), len(set(ids)))


def _within(path: str, declared: tuple[str, ...]) -> bool:
    """Whether `path` is one of `declared` or under one, the prefix match `depends` takes."""
    return any(path == d or path.startswith(d) for d in declared)


class SettingFigures(unittest.TestCase):
    """A figure choosing a setting, which a gate takes only where a change moves it
    (`declaration.Setting`)."""

    SETTING_FIGURES = (
        "allocator",
        "release-profile",
        "purge-delay",
        "purge-delay-resident",
        "chunk-size",
        "gzseek-backend",
        "gzseek-spacing",
        "xzseek-backend",
    )

    def test_these_figures_and_no_others_choose_a_setting(self):
        # `xzseek-checks` and `xzseek-decoder-reuse` vary the unsafe-free
        # build's options, under a decoder `pgdt` does not ship, so no workload
        # figure times a leg of theirs: a gate takes them as a workload's.
        got = tuple(f.id for f in register.EVERY_FIGURE if f.setting is not None)
        self.assertEqual(sorted(got), sorted(self.SETTING_FIGURES))

    def test_a_setting_lies_inside_what_its_figure_declares(self):
        for fig in register.EVERY_FIGURE:
            if fig.setting is None:
                continue
            for part in fig.setting.parts:
                with self.subTest(figure=fig.id, path=part.path):
                    self.assertTrue((config.REPO / part.path).exists(), part.path)
                    self.assertTrue(_within(part.path, fig.depends), part.path)
            for path in fig.setting.apparatus:
                with self.subTest(figure=fig.id, apparatus=path):
                    self.assertIn(path, fig.depends)

    def test_each_named_part_is_in_its_file(self):
        # A part its file no longer holds is a setting no gate can see move.
        for fig in register.EVERY_FIGURE:
            if fig.setting is None:
                continue
            for part in fig.setting.parts:
                if not part.name:
                    continue
                with self.subTest(figure=fig.id, path=part.path, part=part.name):
                    self.assertFalse(part.path.endswith("/"))
                    text = (config.REPO / part.path).read_text()
                    self.assertIsNotNone(setting_parts.value(part, text))

    def test_a_named_dependency_is_named_with_its_resolution(self):
        # An inherited entry beside the root's, and a requirement the lock
        # resolves beside the lock's package: either moving without its part
        # is a setting no gate sees move.
        for fig in register.EVERY_FIGURE:
            if fig.setting is None:
                continue
            parts = set(fig.setting.parts)
            for part in fig.setting.parts:
                if not part.path.endswith("Cargo.toml"):
                    continue
                keys = part.name.split(".")
                if keys[-2:-1] != ["dependencies"] or keys[:-2] not in ([], ["workspace"]):
                    continue
                name = keys[-1]
                entry = setting_parts.value(part, (config.REPO / part.path).read_text())
                with self.subTest(figure=fig.id, path=part.path, part=part.name):
                    if isinstance(entry, dict) and entry.get("workspace") is True:
                        root = declaration.Part("Cargo.toml", f"workspace.dependencies.{name}")
                        self.assertIn(root, parts)
                        continue
                    if isinstance(entry, dict):
                        name = entry.get("package", name)
                        entry = entry.get("version")
                    if entry is None or re.match(r"=\s*\d+\.\d+\.\d+", entry):
                        continue
                    self.assertIn(declaration.Part("Cargo.lock", name), parts)

    #: Packages a named dependency resolves to that are no engine: what builds or
    #: finds a C library, and the C types and functions a binding declares.
    NO_ENGINE = frozenset({"cc", "cmake", "cty", "libc", "pkg-config", "vcpkg"})

    def test_a_named_dependency_is_named_with_the_engine_beneath_it(self):
        # No manifest of ours states a package pulled in transitively, and its
        # parent's requirement need be no exact pin (`libz-rs-sys`'s of
        # `zlib-rs`), so the lock's package is the engine. A package new
        # beneath one fails here until it is named or listed in `NO_ENGINE`.
        beneath: dict[str, set[str]] = {}
        for package in tomllib.loads((config.REPO / "Cargo.lock").read_text())["package"]:
            # "name", or "name version" where the lock holds several.
            names = {d.split()[0] for d in package.get("dependencies", ())}
            beneath.setdefault(package["name"], set()).update(names)
        for fig in register.EVERY_FIGURE:
            if fig.setting is None:
                continue
            for part in fig.setting.parts:
                keys = part.name.split(".")
                if not part.path.endswith("Cargo.toml") or keys[-2:-1] != ["dependencies"]:
                    continue
                entry = setting_parts.value(part, (config.REPO / part.path).read_text())
                name = entry.get("package", keys[-1]) if isinstance(entry, dict) else keys[-1]
                self.assertIn(name, beneath)
                reached, frontier = set(), [name]
                while frontier:
                    new = beneath[frontier.pop()] - self.NO_ENGINE - reached
                    reached |= new
                    frontier.extend(new)
                for engine in sorted(reached):
                    with self.subTest(figure=fig.id, dependency=name, engine=engine):
                        self.assertIn(declaration.Part("Cargo.lock", engine), fig.setting.parts)

    def test_a_named_const_is_literals_under_no_attribute_but_its_doc(self):
        # `setting_parts.value` reads the item's text alone: an identifier in
        # its initializer, or a `cfg` choosing between declarations, can move
        # with the text unchanged.
        for fig in register.EVERY_FIGURE:
            if fig.setting is None:
                continue
            for part in fig.setting.parts:
                if not (part.name and part.path.endswith(".rs")):
                    continue
                text = (config.REPO / part.path).read_text()
                with self.subTest(figure=fig.id, path=part.path, part=part.name):
                    self.assertEqual(setting_parts.attributes(part, text), ())
                    for item in setting_parts.value(part, text) or ():
                        initializer = item.split("=", 1)[1]
                        initializer = re.sub(r'"(?:[^"\\]|\\.)*"', "", initializer)
                        initializer = re.sub(r"\b\d[\w.]*", "", initializer)
                        names = set(re.findall(r"[A-Za-z_]\w*", initializer)) - {"true", "false"}
                        self.assertFalse(names, item)

    def test_its_shipped_leg_is_timed_by_a_workload_figure_the_gate_takes(self):
        for fig in register.EVERY_FIGURE:
            if fig.setting is None:
                continue
            self.assertTrue(fig.setting.shipped_by, fig.id)
            for wid in fig.setting.shipped_by:
                with self.subTest(figure=fig.id, shipped_by=wid):
                    self.assertIn(wid, register.FIGURES_BY_ID)
                    self.assertIsNone(register.FIGURES_BY_ID[wid].setting)

    def test_every_other_path_it_declares_moves_a_workload_figure_too(self):
        # So a change it is left out of the gate for still reaches the gate,
        # through a figure timing the shipped leg; the rest of a file a part
        # narrows included, but a manifest's or the lock file's, whose rest is
        # the build's dependencies (`declaration.Setting`).
        for fig in register.EVERY_FIGURE:
            if fig.setting is None:
                continue
            workload = tuple(
                d for wid in fig.setting.shipped_by for d in register.FIGURES_BY_ID[wid].depends
            )
            whole = tuple(p.path for p in fig.setting.parts if not p.name)
            for path in fig.depends:
                if path in whole or path in fig.setting.apparatus:
                    continue
                if path.rsplit("/", 1)[-1] in ("Cargo.toml", "Cargo.lock"):
                    continue
                with self.subTest(figure=fig.id, path=path):
                    self.assertTrue(_within(path, workload), path)


class SharedSections(unittest.TestCase):
    def test_the_two_throughput_tables_share_one_section(self):
        # The INSERT path's per-byte CPU is then a division within one place,
        # which is the defect that allocated the warm table.
        cold = register.FIGURES_BY_ID["scan-throughput-cold"]
        warm = register.FIGURES_BY_ID["scan-throughput-warm"]
        self.assertEqual(cold.section, warm.section)

    def test_a_shared_section_labels_each_table(self):
        by_section: dict[str, list[declaration.Figure]] = {}
        for fig in register.FIGURES:
            by_section.setdefault(fig.section, []).append(fig)
        for section, figs in by_section.items():
            if len(figs) > 1:
                for fig in figs:
                    with self.subTest(section=section, figure=fig.id):
                        self.assertTrue(fig.table_label)


if __name__ == "__main__":
    unittest.main()
