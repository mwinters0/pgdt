#!/usr/bin/env python3
"""Unit tests for generate_fixtures.py's pure parts, run with
`uv run python -m unittest test_generate_fixtures`.

The generator's runs need a container and are checked by what they write;
what is tested here is what decides which DDL a major loads and what each
flag set is, which a run would only show as a load failure or a missing file.
"""

from __future__ import annotations

import contextlib
import io
import re
import sys
import unittest
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest import mock

import generate_fixtures as gf


def tree(*names: str) -> TemporaryDirectory:
    tmp = TemporaryDirectory()
    for name in names:
        (Path(tmp.name) / name).write_text("")
    return tmp


class Sidecars(unittest.TestCase):
    def names(self, directory: str, schema: str, version: str) -> list[str]:
        return [p.name for p in gf.schema_files(schema, version, Path(directory))]

    def test_a_sidecar_loads_after_the_base_at_its_major_and_above(self):
        with tree("fixture_schema_types.sql", "fixture_schema_types.18.sql") as d:
            self.assertEqual(self.names(d, "types", "17"), ["fixture_schema_types.sql"])
            self.assertEqual(
                self.names(d, "types", "18"),
                ["fixture_schema_types.sql", "fixture_schema_types.18.sql"],
            )

    def test_sidecars_load_lowest_major_first_and_numerically(self):
        with tree(
            "fixture_schema_types.sql",
            "fixture_schema_types.18.sql",
            "fixture_schema_types.9.sql",
            "fixture_schema_types.16.sql",
        ) as d:
            self.assertEqual(
                self.names(d, "types", "18")[1:],
                [
                    "fixture_schema_types.9.sql",
                    "fixture_schema_types.16.sql",
                    "fixture_schema_types.18.sql",
                ],
            )

    def test_another_schema_s_files_are_not_sidecars(self):
        with tree(
            "fixture_schema_edge_cases.sql",
            "fixture_schema_edge_cases_tenant.sql",
            "fixture_schema_types.18.sql",
        ) as d:
            self.assertEqual(self.names(d, "edge_cases", "18"), ["fixture_schema_edge_cases.sql"])

    def test_a_sidecar_name_without_a_major_is_an_error(self):
        with tree("fixture_schema_types.sql", "fixture_schema_types.v18.sql") as d:
            with self.assertRaises(ValueError):
                gf.schema_files("types", "18", Path(d))


class CommittedSchemas(unittest.TestCase):
    def test_every_committed_sidecar_names_a_schema_and_a_routine_major(self):
        clusters = {c.file.removeprefix("fixture_schema_").removesuffix(".sql") for c in gf.CLUSTER_SCRIPTS.values()}
        for path in gf.SCRIPT_DIR.glob("fixture_schema_*.*.sql"):
            schema, major = path.name.removeprefix("fixture_schema_").split(".")[:2]
            with self.subTest(path=path.name):
                self.assertIn(schema, set(gf.SCHEMAS) | clusters)
                self.assertIn(major, gf.ROUTINE_VERSIONS)

    def test_a_cluster_script_belongs_to_a_schema_and_makes_what_is_dropped(self):
        # What the script creates is what drop_fixture_db removes, or the next
        # schema's `pg_dumpall` in the same container would hold it.
        for schema, cluster in gf.CLUSTER_SCRIPTS.items():
            text = (gf.SCRIPT_DIR / cluster.file).read_text()
            every = "".join(path.read_text() for path in cluster.files(max(gf.ROUTINE_VERSIONS, key=int)))
            with self.subTest(schema=schema):
                self.assertEqual(
                    sorted(re.findall(r"^CREATE ROLE (\w+);", every, re.MULTILINE)), sorted(cluster.roles)
                )
                self.assertIn(schema, gf.SCHEMAS)
                self.assertIn(f"LOCATION '{cluster.tablespace_dir}'", text)
                for tablespace in cluster.tablespaces:
                    self.assertIn(f"CREATE TABLESPACE {tablespace} ", text)
                for database in cluster.databases:
                    self.assertIn(f'CREATE DATABASE "{database}"', text)

    def test_a_flag_set_runs_from_its_first_major_to_its_last(self):
        self.assertNotIn("stats", dict(gf.flag_sets("objects", "17")))
        self.assertEqual(dict(gf.flag_sets("objects", "18"))["stats"], ["--statistics"])
        off = "standard-conforming-strings-off"
        self.assertIsInstance(dict(gf.flag_sets("emitters", "18"))[off], gf.Setting)
        self.assertNotIn(off, dict(gf.flag_sets("emitters", "19")))
        self.assertEqual(dict(gf.flag_sets("objects", "13"))["verbose"], ["--verbose"])

    def test_a_setting_variant_names_one_setting_and_carries_no_flags(self):
        settings = [
            spec
            for sets in gf.SCHEMAS.values()
            for named in sets.values()
            for spec in [named.flags if isinstance(named, gf.Majors) else named]
            if isinstance(spec, gf.Setting)
        ]
        self.assertTrue(settings)
        for spec in settings:
            with self.subTest(setting=spec.name):
                self.assertNotIn("=", spec.name)
                self.assertNotIn("'", spec.value)

    def test_a_compressing_set_is_written_under_its_method_and_every_other_as_sql(self):
        # A `.sql.gz`, `.sql.lz4` or `.sql.zst` is outside every `*.sql` sweep, the
        # generator's own register join and `pgdt_fixtures::all_fixtures` both.
        compressing = [
            (schema, name, gf.compression_method(spec.flags if isinstance(spec, gf.Majors) else spec))
            for schema, sets in gf.SCHEMAS.items()
            for name, spec in sets.items()
        ]
        self.assertEqual(
            [c for c in compressing if c[2]],
            [
                ("edge_cases", "compress", "gzip"),
                ("edge_cases", "compress-lz4", "lz4"),
                ("edge_cases", "compress-zstd", "zstd"),
                ("edge_cases", "compress-zstd-long", "zstd"),
            ],
        )
        for flags in (["-Z", "6"], ["-Z6"], ["--compress=gzip:9"], ["--compress", "6"]):
            with self.subTest(flags=flags):
                self.assertEqual(gf.output_suffix(flags), ".sql.gz")
        for flags in (["--compress=lz4"], ["--compress=lz4:3"], ["-Z", "lz4"]):
            with self.subTest(flags=flags):
                self.assertEqual(gf.output_suffix(flags), ".sql.lz4")
        for flags in (["--compress=zstd"], ["--compress=zstd:long"], ["-Z", "zstd:level=9"]):
            with self.subTest(flags=flags):
                self.assertEqual(gf.output_suffix(flags), ".sql.zst")
        for flags in ([], ["--no-toast-compression"], gf.Dumpall(("--clean",)), gf.Setting("a", "b")):
            with self.subTest(flags=flags):
                self.assertEqual(gf.output_suffix(flags), ".sql")

    def test_a_method_no_fixture_is_written_in_is_refused(self):
        with self.assertRaisesRegex(ValueError, "bzip2"):
            gf.output_suffix(["--compress=bzip2"])

    def test_the_lz4_and_zstd_sets_run_from_16(self):
        expected = {
            "compress-lz4": ["--compress=lz4"],
            "compress-zstd": ["--compress=zstd"],
            "compress-zstd-long": ["--compress=zstd:long"],
        }
        for name, flags in expected.items():
            with self.subTest(name=name):
                self.assertNotIn(name, dict(gf.flag_sets("edge_cases", "15")))
                self.assertEqual(dict(gf.flag_sets("edge_cases", "16"))[name], flags)


class Archives(unittest.TestCase):
    def sets(self, schema: str, version: str) -> list[tuple[str, gf.FlagSet]]:
        if schema != gf.TIMESCALEDB_SCHEMA:
            return gf.flag_sets(schema, version)
        return [(name, flags) for name, (majors, flags) in gf.TIMESCALEDB_FLAG_SETS.items() if version in majors]

    def test_every_schema_is_dumped_in_each_format_at_every_major_after_its_twins(self):
        # Last, because each is held to its twin as it is written.
        for version in gf.ROUTINE_VERSIONS:
            for schema in (*gf.SCHEMAS, *([gf.TIMESCALEDB_SCHEMA] if version in gf.TIMESCALEDB_PINS else [])):
                with self.subTest(version=version, schema=schema):
                    sets = self.sets(schema, version)
                    formats = {flags.format for _, flags in sets if isinstance(flags, gf.Archive)}
                    self.assertEqual(formats, set(gf.ARCHIVE_SUFFIXES))
                    order = [name for name, _ in sets]
                    for name, flags in sets:
                        if isinstance(flags, gf.Archive):
                            self.assertLess(order.index(flags.twin), order.index(name))

    def test_an_archive_passes_its_twin_s_flags_and_the_container_s_alone(self):
        for version in gf.ROUTINE_VERSIONS:
            for schema in (*gf.SCHEMAS, gf.TIMESCALEDB_SCHEMA):
                sets = dict(self.sets(schema, version))
                for name, flags in sets.items():
                    if not isinstance(flags, gf.Archive):
                        continue
                    with self.subTest(version=version, schema=schema, flag_set=name):
                        shared = [f for f in flags.flags if not f.startswith("--compress=")]
                        self.assertEqual(shared, sets[flags.twin])
                        self.assertEqual(flags.argv()[0], f"--format={flags.format}")
                        self.assertEqual(name.split("-")[0], flags.format)
                        self.assertEqual(gf.output_suffix(flags), gf.ARCHIVE_SUFFIXES[flags.format])

    def test_only_an_archive_whose_offsets_are_unset_is_cut(self):
        # An interrupted `pg_dump` never rewrote its table of contents.
        for name, spec in gf.CONTAINER_FLAG_SETS.items():
            archive = spec.flags if isinstance(spec, gf.Majors) else spec
            with self.subTest(flag_set=name):
                self.assertTrue(archive.piped or not archive.cut)
                self.assertTrue(archive.format == "custom" or not archive.piped)

    def test_a_tar_is_given_no_compression_which_pg_dump_refuses_it(self):
        for name, spec in {**gf.ARCHIVE_FLAG_SETS, **gf.CONTAINER_FLAG_SETS}.items():
            archive = spec.flags if isinstance(spec, gf.Majors) else spec
            if archive.format == "tar":
                with self.subTest(flag_set=name):
                    self.assertFalse([f for f in archive.flags if f.startswith("--compress")])

    def test_a_directory_s_size_is_its_files(self):
        with TemporaryDirectory() as d:
            (Path(d) / "toc.dat").write_bytes(b"12345")
            (Path(d) / "5.dat").write_bytes(b"123")
            self.assertEqual(gf.stored_size(Path(d)), 8)
            self.assertEqual(gf.stored_size(Path(d) / "5.dat"), 3)


class OneFlagSet(unittest.TestCase):
    def test_only_narrows_a_schema_to_the_sets_it_names_at_their_majors(self):
        only = frozenset({"stats", "verbose"})
        self.assertEqual([name for name, _ in gf.flag_sets("objects", "18", only)], ["verbose", "stats"])
        self.assertEqual([name for name, _ in gf.flag_sets("objects", "17", only)], ["verbose"])
        self.assertEqual(gf.flag_sets("partitions", "18", only), [])

    def test_the_timescaledb_sets_are_named_at_their_pins(self):
        only = frozenset({"tables"})
        self.assertEqual(gf.run_flag_sets(gf.TIMESCALEDB_SCHEMA, "18", only), ["tables"])
        self.assertEqual(gf.run_flag_sets(gf.TIMESCALEDB_SCHEMA, "16", only), [])
        self.assertEqual(gf.run_flag_sets(gf.TIMESCALEDB_SCHEMA, "14"), [])
        self.assertEqual(
            gf.run_flag_sets(gf.TIMESCALEDB_SCHEMA, "13"), list(gf.TIMESCALEDB_FLAG_SETS)
        )

    def test_a_set_no_named_schema_runs_at_a_named_version_is_unrun(self):
        self.assertEqual(gf.unrun_flag_sets(["stats"], ["objects"], ["17"]), ["stats"])
        self.assertEqual(gf.unrun_flag_sets(["stats"], ["objects"], ["17", "18"]), [])
        self.assertEqual(gf.unrun_flag_sets(["tables"], [gf.TIMESCALEDB_SCHEMA], ["16"]), ["tables"])
        self.assertEqual(
            gf.unrun_flag_sets(["tables", "stats"], [gf.TIMESCALEDB_SCHEMA, "objects"], ["18"]), []
        )
        self.assertEqual(gf.unrun_flag_sets(["nonesuch"], list(gf.SCHEMAS), ["18"]), ["nonesuch"])

    def refused(self, *argv: str) -> str:
        # Refused by the parser, before any container is started.
        stderr = io.StringIO()
        with (
            mock.patch.object(sys, "argv", ["generate_fixtures.py", *argv]),
            mock.patch.object(gf, "generate_for_version") as routine,
            mock.patch.object(gf, "generate_timescaledb") as timescaledb,
            contextlib.redirect_stderr(stderr),
            self.assertRaises(SystemExit),
        ):
            gf._run()
        routine.assert_not_called()
        timescaledb.assert_not_called()
        return stderr.getvalue()

    def test_a_flag_set_needs_a_schema_and_dumps_and_a_set_that_runs(self):
        self.assertIn("needs --schema", self.refused("--flag-set", "default"))
        self.assertIn(
            "--skip-dumps takes none",
            self.refused("--schema", "types", "--flag-set", "default", "--skip-dumps"),
        )
        self.assertIn(
            "stats", self.refused("--schema", "objects", "--version", "17", "--flag-set", "stats")
        )

    def test_a_run_reaches_only_the_versions_its_sets_run_at(self):
        with (
            mock.patch.object(
                sys,
                "argv",
                [
                    "generate_fixtures.py",
                    "--schema",
                    gf.TIMESCALEDB_SCHEMA,
                    "--flag-set",
                    "tables",
                    "--skip-oracle",
                    "--skip-floor",
                    "--skip-values",
                ],
            ),
            mock.patch.object(gf, "generate_for_version") as routine,
            mock.patch.object(gf, "generate_timescaledb") as timescaledb,
            contextlib.redirect_stdout(io.StringIO()),
        ):
            self.assertEqual(gf._run(), 0)
        routine.assert_not_called()
        self.assertEqual(
            [(c.args[0], c.kwargs["only"]) for c in timescaledb.call_args_list],
            [("13", frozenset({"tables"})), ("18", frozenset({"tables"}))],
        )


class TimescalePins(unittest.TestCase):
    def test_each_pin_is_on_a_routine_major_and_its_scripts_exist(self):
        for major, pin in gf.TIMESCALEDB_PINS.items():
            with self.subTest(major=major):
                self.assertIn(major, gf.ROUTINE_VERSIONS)
                self.assertIn(f"pg{major}.", pin.image)
                self.assertTrue(pin.image.endswith(f"-ts{pin.release}"), pin.image)
                for script in pin.scripts:
                    self.assertTrue((gf.SCRIPT_DIR / script).is_file(), script)
                    # Not a sidecar, which would load at every later major.
                    self.assertFalse(gf._SIDECAR.match(script), script)

    def test_every_flag_set_runs_at_pins_only_and_default_at_all(self):
        self.assertEqual(set(gf.TIMESCALEDB_FLAG_SETS["default"][0]), set(gf.TIMESCALEDB_PINS))
        for name, (majors, _) in gf.TIMESCALEDB_FLAG_SETS.items():
            with self.subTest(flag_set=name):
                self.assertLessEqual(set(majors), set(gf.TIMESCALEDB_PINS))

    def test_timescaledb_is_no_routine_schema(self):
        # It runs on its own servers, not in the routine container's loop.
        self.assertNotIn(gf.TIMESCALEDB_SCHEMA, gf.SCHEMAS)
        self.assertLessEqual(set(gf.ANSWERED_SCHEMAS), set(gf.SCHEMAS))


class Containers(unittest.TestCase):
    def test_every_removal_takes_the_container_s_volume_with_it(self):
        with mock.patch.object(gf.subprocess, "run") as ran:
            gf.stop_container(gf.start_container("18", "postgres:18"))
        removals = [argv for (argv, *_), _ in ran.call_args_list if "rm" in argv]
        self.assertEqual(removals, [[*gf.RUNTIME, "rm", "-f", "-v", "pgdt-fixture-18"]] * 2)


class Answers(unittest.TestCase):
    def test_a_restore_error_loses_its_location_and_nothing_else_is_kept(self):
        stderr = (
            "psql:<stdin>:193: ERROR:  relation \"x\" does not exist at character 85\n"
            "psql:<stdin>:200: NOTICE:  skipping\n"
            "ERROR:  schema \"public\" already exists\n"
        )
        self.assertEqual(
            gf.psql_errors(stderr),
            ['ERROR:  relation "x" does not exist at character 85', 'ERROR:  schema "public" already exists'],
        )

    def test_only_held_reads_with_the_planner_inactive(self):
        # A root's own rows as its restore holds them (TS8); the server's two
        # readings run under its defaults.
        for mode, (settings, source) in gf.READINGS.items():
            with self.subTest(mode=mode):
                expected = ["SET timescaledb.restoring = on"] if mode == "held" else []
                self.assertEqual(settings, expected)
                only = "public.metrics" if mode == "descendants" else "ONLY public.metrics"
                self.assertEqual(source.format("public.metrics"), only)

    def test_answers_sit_beside_the_dump(self):
        self.assertEqual(
            gf.answers_path("16", "inheritance", "default"),
            gf.FIXTURES_DIR / "16" / "inheritance" / "default.answers.tsv",
        )


if __name__ == "__main__":
    unittest.main()
