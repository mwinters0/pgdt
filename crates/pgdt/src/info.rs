//! `pgdt info`.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use clap::Args;
use pgdt_dump::cache::{CacheStatus, Held, LoadedCache, OfflineCache, Opened, Unpaired, Unusable};
use pgdt_io::{Extent, Origin};
use pgdt_model::{DataBlock, DumpIndex, SpanBody};

use crate::args::{IdentityArgs, cache_mode};
use crate::refusal::{refusal, spelled};
use json::print_index_json;
// `parse` prints the map it leaves as the listing prints it.
pub(crate) use text::{print_diagnostics, print_index, print_metadata};

mod files;
mod json;
mod labels;
mod logical;
mod statistics;
#[cfg(test)]
mod tests;
mod text;

/// `pgdt info`'s flags.
#[derive(Args)]
pub(crate) struct InfoArgs {
    /// The dump the cache belongs to — a path or a URL, as `parse`
    /// takes it: its size is checked against the cache's, so a changed
    /// source is caught. Omit it to answer from `--cache` alone —
    /// cache-only mode, which then requires `--cache` and cannot check
    /// anything.
    #[arg(long)]
    source: Option<String>,
    /// Cache file path, defaulting to the dump's name plus `.pgdt`:
    /// beside a local dump, and for a URL in the working directory, named
    /// after the URL's last path segment. Required when `--source` is
    /// omitted — that is the cache-only entry point, and there is nothing
    /// else to answer from.
    #[arg(long, required_unless_present = "source")]
    cache: Option<PathBuf>,
    /// Also report each `COPY` block's and `INSERT` run's byte offsets, a
    /// run's longest hold and checkpoints, and, per column that
    /// has something to say, what it became: the Arrow type it resolved
    /// to, or — for a column that came back as a string for a reason —
    /// why. A column that is simply text says nothing. Names beneath
    /// each block what a strict parse does not check in it, which the
    /// listing otherwise counts, and lists each TimescaleDB chunk's block,
    /// which it otherwise folds under its hypertable's. Turns the
    /// `user-defined types` count
    /// into a listing of the types themselves, on a compressed dump adds
    /// the container's shape, and closes the listing, above its totals,
    /// with the statistics `parse` gathered, per table and column: over
    /// how many blocks, at what group size, and in how many groups each
    /// column keeps bounds and a dictionary.
    #[arg(long)]
    detail: bool,
    // Kept out of the help below: `docs/design/decisions.md`, "D34".
    /// List every span the map holds — DDL objects and framing included,
    /// not just `COPY` blocks and `INSERT` runs — instead of the per-table
    /// listing.
    #[arg(long)]
    map: bool,
    // Kept out of the help below: `docs/design/decisions.md`, "D67".
    /// Print the internal index as compact JSON instead of the
    /// human-readable listing: the `DumpIndex` and the envelope around it
    /// — format version, container kind and source identity — with its
    /// coverage, its diagnostics, and each block's type resolution, with
    /// each `INSERT` run's first statement a query does not take as written.
    /// `--detail` adds what grows with the dump's data, all the cache
    /// file holds but an archive entry's own index and the history a
    /// checkpoint resumes with: every block's per-group statistics, not rolled
    /// up per table as the listing rolls them, each `INSERT` run's
    /// checkpoints, the places a read enters each entry of a custom
    /// archive at, and a compressed dump's seek table or checkpoints.
    /// Without it those keys are absent, not `null`.
    /// No schema stability is promised — this is a raw dump of our
    /// internal representation, not a supported interchange format.
    /// Incompatible with `--map`, whose every span this already carries.
    #[arg(long)]
    json: bool,
    #[command(flatten)]
    identity: IdentityArgs,
}

/// `pgdt info`: report what the cache holds, or with none what an archive's
/// table of contents states, never scanning.
pub(crate) async fn run(args: InfoArgs) -> Result<()> {
    let InfoArgs { source: file, cache, detail, map, json, identity } = args;
    if json && map {
        anyhow::bail!("--json already carries every span --map lists — drop one of them");
    }
    let Some(file) = file else {
        // Cache-only mode (`docs/design/decisions.md`, "D61"): no
        // live dump file at all, so clap already required
        // `--cache` for us — and refused `--strict-identity`, which
        // has nothing here to bind.
        let path = cache.expect("clap requires --cache when --source is omitted");
        return info_offline(&path, detail, map, json).await;
    };
    // `info` never scans, so `--cache none` — "ignore the cache" —
    // leaves nothing to answer from but an archive's table of contents,
    // which no flag is needed to read, and the message names the way
    // out. Formed here rather than in `Error::CacheDisabled` because
    // it interpolates the user's own `--source` path, which the
    // library error does not have.
    let origin = Origin::resolve(&file)?;
    // `info` reads nothing of the dump past opening it, so a source no
    // in-flight check can cover is never refused here
    // (`SourceWatch::require_checkable` is where a read begins).
    let mode = cache_mode(&origin, cache.as_deref()).with_strict_identity(identity.resolve());
    let path = mode
        .require_enabled("info")
        .with_context(|| {
            format!(
                "`--cache none` cannot be combined with `info`, which never scans — run \
                 `pgdt parse --source {origin} --cache <path>` to build a cache \
                 somewhere writable, then pass that same `--cache <path>` here"
            )
        })?
        .to_path_buf();
    // A cache `info` cannot use leaves it nothing to report from, and
    // it says so having read no more than the file's leading bytes, or a
    // directory's table of contents, in the library's sentence with `pgdt`'s spelling, then the `parse` the
    // ways out enable: it never writes. A strict-identity refusal is
    // about a source that moved, so it goes out through the classifier
    // the scanning commands use; the selection means here what it means
    // on the commands that scan (`docs/design/decisions.md`, "D21").
    // It reports the cache itself, never a `Dump` (`docs/design/decisions.md`, "D61").
    let Opened { cache, contents, .. } = match mode.open(&origin).await {
        Ok(opened) => opened,
        Err(err @ pgdt_core::Error::CacheUnusable { .. }) => {
            anyhow::bail!(unusable_cache_message(err, Some(&origin)))
        }
        Err(e) => return Err(refusal(e, &origin)),
    };
    let loaded = match (cache, contents) {
        (Held::Loaded(loaded), _) => loaded,
        // An archive states its whole map, which the open read.
        (Held::Missing, Some(contents)) => contents,
        (Held::Missing, None) => {
            anyhow::bail!(
                "no cache at {} — run `pgdt parse --source {origin}` first",
                path.display()
            )
        }
        (Held::Disabled | Held::Replacing(_), _) => {
            unreachable!("`info` opens an enabled cache it never replaces")
        }
    };
    report(&loaded, detail, map, json)
}

/// `pgdt info` with no `--source`: answer strictly from the cache at `path`
/// (`docs/design/decisions.md`, "D61"). An incomplete cache is
/// reported like any other, with its coverage stated — cache-only mode has no
/// scan to extend it with, but "as far as the scan got" is still an answer.
async fn info_offline(path: &Path, detail: bool, map: bool, json: bool) -> Result<()> {
    match OfflineCache::new(path).load().await? {
        CacheStatus::Loaded(loaded) => report(&loaded, detail, map, json),
        CacheStatus::Missing => anyhow::bail!("no cache at {}", path.display()),
        CacheStatus::Unusable(unusable) => anyhow::bail!(unusable_cache_message(
            pgdt_core::Error::CacheUnusable { path: path.to_path_buf(), unusable },
            None
        )),
    }
}

/// What `pgdt info` says of a cache it cannot use: the library's own refusal,
/// [`pgdt_core::Error::CacheUnusable`], as the scanning commands say it —
/// worded once, so `info` and a scan never disagree on why — and, with a
/// source and a cache recognisably ours, the `parse` its ways out enable. A
/// file pgdt did not write names no `parse`, no scan being allowed to
/// write over it (`docs/design/decisions.md`, "D20"), nor does a cache whole
/// once the map beside it, not its own, is gone.
///
/// `source` is `None` in cache-only mode, which cannot reach
/// [`pgdt_core::Unusable::SourceChanged`],
/// [`pgdt_core::Unusable::DirectoryChanged`] or
/// [`pgdt_core::Unusable::CompressionContradicted`] at
/// all, there being no live file to compare against — what its
/// `CacheOffline` diagnostic warns about.
fn unusable_cache_message(err: pgdt_core::Error, source: Option<&Origin>) -> String {
    let owes_a_parse = matches!(
        &err,
        pgdt_core::Error::CacheUnusable { unusable, .. }
            if unusable.overwritable() && *unusable != Unusable::Unpaired(Unpaired::StrayMap)
    );
    match source {
        Some(s) if owes_a_parse => {
            format!("{}; `pgdt parse --source {s}` then builds a fresh one", refusal(err, s))
        }
        Some(s) => refusal(err, s).to_string(),
        None => spelled(&err),
    }
}

/// How much of the file the index covers, stated **once, at the top**, with
/// nothing below it qualified (`docs/design/decisions.md`, "D67").
///
/// A partial index lacks *records*, not confidence: a block's record enters the
/// map only at a `CopyEnd` or `RunEnd` watermark, holding what its level records of every
/// row, so every record it holds is complete in itself, and there is no
/// half-known block: one the map lists that no pass has read says so on its
/// own line, its rows alone unknown.
/// The percentage floors, so it reads 100% only for a finished scan. A
/// first pass over a source whose end it has not reached has no ratio, and
/// says so rather than dividing by a bound.
fn completion_line(scanned_through: u64, extent: Extent) -> String {
    let Some(total_size) = extent.exact() else {
        return format!(
            "Scan completion: {scanned_through} bytes scanned; the total is not known until a \
             scan reaches the end"
        );
    };
    // A zero-byte file is trivially covered in full, and has no ratio.
    let percent = (scanned_through.min(total_size) * 100).checked_div(total_size).unwrap_or(100);
    format!("Scan completion: {percent}% ({scanned_through} bytes)")
}

/// [`completion_line`] for an archive, whose map covers it whole from its open:
/// how many of its tables' entries a pass has read, and of their stored bytes,
/// where it says where each entry is and the file's `extent` is known, the last
/// entry's ending where the file does (`docs/design/decisions.md`, "D315").
fn archive_completion_line(index: &DumpIndex, extent: Extent) -> String {
    let (mut tables, mut read, mut stored, mut stored_read) = (0, 0, 0, 0);
    for span in &index.spans {
        let bytes = span.end - span.start;
        match &span.body {
            SpanBody::Data(DataBlock::Rows(_)) => {
                (read, stored_read) = (read + 1, stored_read + bytes);
            }
            SpanBody::Data(DataBlock::Unread(_)) => {}
            _ => continue,
        }
        (tables, stored) = (tables + 1, stored + bytes);
    }
    let counted = format!("Scan completion: {read} of {tables} table(s) read");
    let placed = index.archive.as_ref().is_some_and(|archive| !archive.unplaced());
    match tables > 0 && placed && extent.exact().is_some() {
        true => format!("{counted} ({stored_read} of {stored} stored bytes)"),
        false => counted,
    }
}

/// Every `pgdt info` rendering goes through here: the coverage line, then the
/// listing — or the export alone, which carries its coverage as fields.
fn report(loaded: &LoadedCache, detail: bool, map: bool, json: bool) -> Result<()> {
    if json {
        return print_index_json(loaded, detail);
    }
    let LoadedCache { index, extent, compression, .. } = loaded;
    let complete = loaded.is_complete();
    println!(
        "{}",
        match index.archive {
            Some(_) => archive_completion_line(index, *extent),
            None => completion_line(index.scanned_through, *extent),
        }
    );
    println!();
    print_index(index, *compression, detail, map, complete, detail);
    Ok(())
}
