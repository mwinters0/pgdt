"""zstd's and lz4's charge terms: what a frame's decode, its first pass and a parcel-decoding reader
hold resident, from the decoders' constants, and what a `zstd-resident` leg is billed under them;
and the parcel a parcel-path bill of any codec's file solves to (`solved_parcel`)."""

from __future__ import annotations

from dataclasses import dataclass

from generate_frame_input import HEADERS

from measurement import gzip_charge
from measurement import memory_model


# -- zstd -------------------------------------------------------------------

#: `pgdt_zstd_seek`'s `BLOCK_SIZE_MAX` (`frame.rs`), mirrored: the largest block
#: the format admits, whatever the window.
ZSTD_BLOCK_SIZE_MAX = 128 * 1024

#: `pgdt_zstd_seek`'s block `HEADER_LEN` (`block.rs`), mirrored.
ZSTD_BLOCK_HEADER = 3

#: `pgdt_zstd_seek`'s `ENTROPY_MAX` (`carried.rs`), mirrored: the longest
#: encoding of the entropy a checkpoint carries before its history.
ZSTD_ENTROPY_MAX = 12 + 1 + 128 + 3 * (2 + 255)

#: `pgdt_zstd_seek`'s `CONTEXT_BYTES` (`frame.rs`), mirrored: libzstd's context
#: besides the buffers its window sizes.
ZSTD_CONTEXT_BYTES = 256 * 1024

#: libzstd's `WILDCOPY_OVERLENGTH`, which `LIBZSTD_PAST_WINDOW` counts past
#: each of its two blocks (`frame.rs`), mirrored.
ZSTD_WILDCOPY_OVERLENGTH = 32

#: `pgdt_zstd_seek::WINDOWS_A_PALLET`, mirrored: how many declared windows a
#: pass's spacing is at least (`docs/design/decisions.md`, "D286").
ZSTD_WINDOWS_A_PALLET = 12

#: The first pass's `SKIP_SCRATCH` (`first_pass/pass.rs`),
#: mirrored: gzip's (`gzip_charge.GZIP_SKIP_SCRATCH`), held equal by a test.
FRAME_SKIP_SCRATCH = 64 * 1024


def zstd_decoder_bytes(window: int) -> int:
    """`pgdt_zstd_seek::decoder_bytes`, mirrored: three windows, this side's
    three blocks each at its header and the largest body, libzstd's two
    blocks and the room it copies past each, two entropy encodings and the
    context (`docs/design/decisions.md`, "D287")."""
    block_held = ZSTD_BLOCK_SIZE_MAX + ZSTD_BLOCK_HEADER
    past_window = 2 * ZSTD_BLOCK_SIZE_MAX + 2 * ZSTD_WILDCOPY_OVERLENGTH
    return (
        3 * window
        + 3 * block_held
        + past_window
        + 2 * ZSTD_ENTROPY_MAX
        + ZSTD_CONTEXT_BYTES
    )


def zstd_window_bytes(window: int) -> int:
    """`pgdt_zstd_seek::window_bytes`, mirrored: the most a checkpoint's window
    holds, its entropy then the history."""
    return window + ZSTD_ENTROPY_MAX


def zstd_pallet_decode_bytes(window: int) -> int:
    """What a pallet decode of a frame declaring `window` is charged beside its
    output: the adapter's `decoder_bytes` (`zstd.rs`), the decode and the
    window read as it begins — a parcel-decoding reader's lending footprint."""
    return zstd_decoder_bytes(window) + zstd_window_bytes(window)


def zstd_pass_bytes(window: int) -> int:
    """What a zstd first pass over frames declaring `window` holds: two
    forward decodes, the frontier and one behind it, each a pallet decode and
    the compressed input chunk, and the skip scratch.

    `sizing`'s `pass_bytes` over `decode_bytes` (`zstd/first_pass.rs`,
    `zstd/first_pass/codec.rs`), mirrored."""
    decode = zstd_pallet_decode_bytes(window) + gzip_charge.GZIP_INPUT_CHUNK
    return 2 * decode + FRAME_SKIP_SCRATCH


def zstd_pallet_spacing(window: int) -> int:
    """The plaintext a pass over frames declaring `window` owes a checkpoint
    at least every: D113's spacing, or `ZSTD_WINDOWS_A_PALLET` windows where
    that is wider (`pgdt_zstd_seek::spacing`'s `checkpoint`). Its parcels are
    at D113's spacing whatever the window (its `parcel`)."""
    return max(gzip_charge.LIBRARY_GZIP_SPACING, ZSTD_WINDOWS_A_PALLET * window)


def zstd_header_window(header: bytes) -> int:
    """The window a zstd frame header declaring no single segment states: its
    window descriptor's exponent and mantissa (RFC 8878, "Window_Descriptor")."""
    if header[:4] != bytes.fromhex("28b52ffd"):
        raise ValueError(f"{header[:4].hex()} is no zstd frame's magic")
    if header[4] & 0b0010_0000:
        raise ValueError("a single-segment frame states no window descriptor")
    descriptor = header[5]
    base = 1 << (10 + (descriptor >> 3))
    return base + base // 8 * (descriptor & 0b111)


# -- lz4 --------------------------------------------------------------------

#: `pgdt_lz4_seek::WINDOW_SIZE` (`frame.rs`), mirrored: the history a linked
#: block reaches into.
LZ4_WINDOW = 64 * 1024

#: `pgdt_lz4_seek::LEGACY_BLOCK` and its `LEGACY_BOUND` (`frame.rs`), mirrored:
#: a legacy frame's block, and the most it is stored in.
LZ4_LEGACY_BLOCK = 8 << 20

LZ4_LEGACY_BOUND = LZ4_LEGACY_BLOCK + LZ4_LEGACY_BLOCK // 255 + 16


def lz4_descriptor_bytes(block_max: int) -> int:
    """`Descriptor::decoder_bytes` for a frame of `block_max`-byte blocks,
    mirrored: a block's stored bytes and its length, its plaintext, and the
    window. A frame's stored block is at most its block maximum."""
    return block_max + 4 + block_max + LZ4_WINDOW


#: `pgdt_lz4_seek::DECODER_BYTES_MAX`, mirrored: a legacy frame's
#: `Descriptor::decoder_bytes`, what a first pass charges a decode, meeting
#: frames it has not read (`docs/design/decisions.md`, "D285").
LZ4_DECODER_BYTES_MAX = LZ4_LEGACY_BOUND + 4 + LZ4_LEGACY_BLOCK + LZ4_WINDOW


def lz4_pallet_decode_bytes(block_max: int) -> int:
    """What a pallet decode of a file whose largest frame has `block_max`-byte
    blocks is charged beside its output: the adapter's `decoder_bytes`
    (`lz4.rs`), the descriptor's and the window read as it begins — a
    parcel-decoding reader's lending footprint."""
    return lz4_descriptor_bytes(block_max) + LZ4_WINDOW


def lz4_pass_bytes() -> int:
    """What an lz4 first pass holds: two forward decodes, each a legacy
    frame's, the window read as a decode behind begins and the copy a
    checkpoint is read out of, and the input chunk; and the skip scratch.
    Whatever the file's blocks.

    `PASS_BYTES` over `DECODE_BYTES` (`lz4/first_pass.rs`), mirrored."""
    decode = LZ4_DECODER_BYTES_MAX + 2 * LZ4_WINDOW + gzip_charge.GZIP_INPUT_CHUNK
    return 2 * decode + FRAME_SKIP_SCRATCH


def lz4_header_block_max(header: bytes) -> int:
    """The block maximum an LZ4 frame header's descriptor states: its `BD`
    byte's block maximum size, 64 KiB at 4 to 4 MiB at 7."""
    if header[:4] != bytes.fromhex("04224d18"):
        raise ValueError(f"{header[:4].hex()} is no LZ4 frame's magic")
    size_id = (header[5] >> 4) & 0b111
    if not 4 <= size_id <= 7:
        raise ValueError(f"block maximum {size_id} is none the format defines")
    return 1 << (2 * size_id + 8)


# -- what a file's legs are charged ------------------------------------------


@dataclass(frozen=True)
class FrameTerms:
    """What a file of one frame shape is charged, read off the header its
    generator holds it to (`generate_frame_input.HEADERS`): its first pass
    whole, a pallet decode, the spacing its parcels are at least, what a
    reader's slot holds, and the spacing its pallets are at least where the
    share keeps every checkpoint, where a decode may begin."""

    pass_bytes: int
    pallet_decode: int
    parcel: int
    pallet: int


def frame_terms(frame: str) -> FrameTerms:
    """`FrameTerms` for `generate_frame_input`'s frame `frame`: a zstd frame's
    by its declared window, an lz4 frame's by its block maximum, an lz4 pass
    being charged a legacy frame's decode whatever the file's blocks."""
    if frame not in HEADERS:
        raise ValueError(f"no frame named {frame!r}")
    header = HEADERS[frame]
    if frame.startswith("zstd"):
        window = zstd_header_window(header)
        return FrameTerms(
            zstd_pass_bytes(window),
            zstd_pallet_decode_bytes(window),
            gzip_charge.LIBRARY_GZIP_SPACING,
            zstd_pallet_spacing(window),
        )
    if frame.startswith("lz4"):
        return FrameTerms(
            lz4_pass_bytes(),
            lz4_pallet_decode_bytes(lz4_header_block_max(header)),
            gzip_charge.LIBRARY_GZIP_SPACING,
            gzip_charge.LIBRARY_GZIP_SPACING,
        )
    raise ValueError(f"no frame named {frame!r}")


# -- what a leg is billed ----------------------------------------------------


#: `WorkerMemory`'s `PARCELS_AHEAD`, mirrored: how many parcels a first pass
#: keeps decoded ahead of its readers.
PARCELS_AHEAD = 3

#: A first pass's parcel slot at the shipped spacing, `parcel_slot`
#: (`first_pass/filing.rs`), mirrored: the spacing and how far past it one goes.
FIRST_PASS_PARCEL_SLOT = gzip_charge.LIBRARY_GZIP_SPACING + (4 << 20)


def frame_first_pass_charge(jobs: int, pass_bytes: int, gathers: bool = False) -> int:
    """What the budget rule charges `jobs` workers of a frame's first pass
    holding `pass_bytes`: the pass once, one of them its own, and the read of
    each beside it. Where its rows are gathered, which has it decode ahead from
    two workers, the parcels it keeps ahead and a read's own buffer once
    besides, and a parcel for each worker beside it
    (`docs/design/decisions.md`, "D344").

    `FirstPass::default_worker_memory`, mirrored, over a local file."""
    beside = jobs - 1
    if not gathers or beside == 0:
        return pass_bytes + beside * memory_model.LIBRARY_CHUNK_BYTES
    once = pass_bytes + memory_model.LIBRARY_CHUNK_BYTES + PARCELS_AHEAD * FIRST_PASS_PARCEL_SLOT
    return once + beside * (FIRST_PASS_PARCEL_SLOT + memory_model.LIBRARY_CHUNK_BYTES)


#: `QueryOptions::default`'s `max_source_span` (`pgdt-query`'s `options.rs`),
#: mirrored: the span a query's reader holds through its batch, charged in
#: full beside one reader of a source retaining by the read chunk, as a first
#: pass does (`span_term`; `docs/design/decisions.md`, "D84").
QUERY_SOURCE_SPAN = 64 << 20


def frame_cold_query_charge(pass_bytes: int) -> int:
    """What a cold `query`'s replay is billed through a frame's first pass
    still open: one reader, the pass's charge (`frame_first_pass_charge`),
    and the span its batch pins (`QUERY_SOURCE_SPAN`). Its settle is billed
    the pass alone; the replay's is the larger bill, carved once the settle is
    done (`docs/design/decisions.md`, "D85")."""
    return frame_first_pass_charge(1, pass_bytes) + QUERY_SOURCE_SPAN


def frame_parcel_reader_bytes(parcel: int, decode: int) -> int:
    """What one parcel-decoding reader of a local zstd or lz4 file holds: its
    `parcel`-sized slot, the scan's chunk, and the decode's pulling footprint —
    the codec's `decode`, its lending footprint, and the input chunk, every
    registered parcel compressing past `INPUT_CHUNK`.

    `StreamCharge::reader_bytes` over `pulling_footprint` (`zstd.rs`,
    `lz4.rs`), mirrored, as `gzip_charge.gzip_parcel_reader_bytes` is."""
    return parcel + memory_model.LIBRARY_CHUNK_BYTES + decode + gzip_charge.GZIP_INPUT_CHUNK


def frame_parcel_charge(parcel: int, decode: int, jobs: int) -> int:
    """What the budget rule charges `jobs` parcel-decoding readers of a file of
    `parcel`-sized parcels whose decode is charged `decode`: the per-reader term
    times the count, and the retention list they share (`pool_bytes`)."""
    return jobs * frame_parcel_reader_bytes(parcel, decode) + memory_model.pool_bytes(parcel, jobs)


def solved_parcel(budget: int, jobs: int, decode: int) -> float:
    """The parcel `frame_parcel_charge` names where it bills `budget` at `jobs`
    readers of a decode charged `decode`: the bill's one term no constant
    states, a parcel's plaintext being where its start landed.

    **Read off the run rather than predicted**, since a parcel start lands at
    the first block boundary past each multiple of the spacing and a held RLE
    table can carry it further (`pgdt_zstd_seek`'s `forward.rs`), so no
    arithmetic over the frame's constants states the largest parcel. What holds
    the mirror is that every count of one file solves to one integral parcel,
    within a few blocks of the spacing (`parcel_problem`): a term drifted by `δ`
    moves the solution by `jobs·δ` over `jobs + POOL_DEPTH.max(jobs) − 1`,
    which differs between any two counts the figure reads."""
    shares = jobs + max(memory_model.LIBRARY_POOL_DEPTH, jobs) - 1
    fixed = jobs * (memory_model.LIBRARY_CHUNK_BYTES + decode + gzip_charge.GZIP_INPUT_CHUNK)
    return (budget - fixed) / shares


#: How far past its spacing a parcel may run before `parcel_problem` reads its
#: solution as a drifted mirror rather than a parcel start's landing: sixteen
#: of zstd's largest blocks, the boundary and held RLE tables a parcel start
#: waits for, and four of the lz4 CLI's 4 MiB blocks in lz4's place. A gzip
#: parcel waits for a deflate block's end alone, at `pg_dump`'s `memLevel` at
#: most `lit_bufsize - 1` symbols of 258 bytes.
PARCEL_PAST_SPACING = {
    "zstd": 16 * ZSTD_BLOCK_SIZE_MAX,
    "lz4": 4 * (4 << 20),
    "gzip": ((1 << (8 + 6)) - 1) * 258,
}


def parcel_problem(solved: dict[int, float], spacing: int, codec: str) -> str | None:
    """Why one file's parcel cells, `solved` the parcel each count's bill solves
    to (`solved_parcel`), do not bill one parcel of that file, or `None`: every
    solution integral, all equal, and at least `spacing` and at most
    `PARCEL_PAST_SPACING` past it."""
    parcels = set(solved.values())
    if any(u != int(u) for u in parcels):
        return (
            "a bill solves to a fractional parcel ("
            + ", ".join(f"{u:.2f} at `--jobs {j}`" for j, u in solved.items())
            + "), so the mirror's per-reader terms are not the library's"
        )
    if len(parcels) != 1:
        return (
            "the counts' bills solve to different parcels ("
            + ", ".join(f"{int(u)} at `--jobs {j}`" for j, u in solved.items())
            + "), so the mirror's per-reader terms are not the library's"
        )
    parcel = int(parcels.pop())
    if not spacing <= parcel <= spacing + PARCEL_PAST_SPACING[codec]:
        return (
            f"the bills solve to a parcel of {parcel} bytes, outside the {spacing}-byte spacing and "
            f"{PARCEL_PAST_SPACING[codec]} past it, so either the mirror or the spacing is not the "
            "library's"
        )
    return None
