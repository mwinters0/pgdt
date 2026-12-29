"""gzip's charge terms: what a first pass, a speculative decode, a task and a parcel-decoding reader
hold resident, from the decoder's and the library's constants, and what a `gzip-resident` leg is
billed under them."""

from __future__ import annotations

from generate_gzip_input import BGZF_BLOCK

from measurement import memory_model


# -- what a gzip scan holds against its charge ------------------------------

#: `pgdt_io`'s `CHECKPOINT_SPACING`, mirrored: the plaintext a pallet holds
#: at least, and so what a BGZF file's members are coalesced to
#: (`bgzf_pallet`).
LIBRARY_GZIP_SPACING = 24 << 20

#: `pgdt_gzip_seek::DECODER_BYTES`, mirrored: the inflater's own state, which a gzip
#: decode is charged whichever engine it runs on.
GZIP_DECODER_BYTES = 64 * 1024

#: `pgdt_gzip_seek::WINDOW_SIZE`, mirrored: deflate's 32 KiB history, read as a pallet's
#: decode begins and copied out at each checkpoint a first pass places.
GZIP_WINDOW_BYTES = 32 * 1024

#: The compressed layer's `INPUT_CHUNK` (`source/compressed/codec.rs`), mirrored:
#: the compressed input a decode pulls through at a time, and what a local
#: task reads its reach in.
GZIP_INPUT_CHUNK = 1 << 20

#: `first_pass/ahead.rs`'s `REACH_BYTES`, mirrored: how many compressed bytes
#: a first pass cuts a reach at (`Reaches::SHIPPED`), rapidgzip's length
#: (`docs/design/decisions.md`, "D121"). **Not `GZIP_INPUT_CHUNK`**: a task's
#: charge and a file's reach count read this, a decode's input buffer that.
GZIP_REACH = 4 << 20

#: `pgdt_gzip_seek::SPECULATION_LIMIT`, mirrored: twice the largest block zlib ends,
#: `lit_bufsize - 1` symbols of at most 258 bytes at its largest `memLevel` —
#: the most plaintext one speculation or decode ahead of the frontier holds,
#: and most of what a task is charged (`gzip_task_bytes`).
GZIP_SPECULATION_LIMIT = 2 * ((1 << (9 + 6)) - 1) * 258

#: `first_pass/ahead.rs`'s `DECODES_A_TASK` and `GUESSES_A_TASK`, mirrored:
#: how many decodes and guesses a task may hold for the frontier, which
#: `gzip_task_bytes` charges.
GZIP_DECODES_A_TASK = 2

GZIP_GUESSES_A_TASK = 5

#: `pgdt-gzip-seek`'s `EVENTS_A_GUESS` (`speculate.rs`), mirrored: the most events a
#: guess spans before a bound cuts it, which bounds what a reach's decode
#: records (`gzip_decode_bytes`).
GZIP_EVENTS_A_GUESS = 16 * (GZIP_SPECULATION_LIMIT // ((1 << (8 + 6)) - 1))

#: The bytes of one event and one piece a reach's decode records
#: (`size_of::<(u64, Event)>()` and `size_of::<(u64, u64, u32)>()` in
#: `pgdt-gzip-seek`'s `reach.rs`), mirrored.
GZIP_EVENT_BYTES = 24

GZIP_PIECE_BYTES = 24

#: `pgdt-gzip-seek`'s `STATE_BYTES` (`speculate.rs`), mirrored: what a task's own
#: state holds besides the buffers its bound names.
GZIP_TASK_STATE_BYTES = 32 * 1024

#: `pgdt-gzip-seek`'s `LONGEST_HEADER` (`native/inflate.rs`), `PAD`
#: (`native/input.rs`) and `ROOM_PAST_LIMIT` (`native/sink.rs`), mirrored:
#: what a speculation's input holds past where its decode waits, the padding
#: past its bytes, and the room each sink keeps past its limit.
GZIP_LONGEST_HEADER = (3 + 5 + 5 + 4 + 19 * 3 + (288 + 32) * 7 + 7) // 8

GZIP_INPUT_PAD = 8

GZIP_ROOM_PAST_LIMIT = 258 + 32

#: `pgdt-gzip-seek`'s `CHAIN_PAST` (`speculate.rs`), mirrored: the most a BGZF chain
#: read holds past its reach, a member as long as a `BSIZE` states and a header.
GZIP_CHAIN_PAST = (1 << 16) + 18

#: What a pallet decode of one gzip file holds beside its output and its input
#: chunk, `DeflateCodec`'s lending footprint (`deflate.rs`), mirrored: the
#: inflater, and the window read as the pallet begins.
GZIP_PALLET_DECODE = GZIP_DECODER_BYTES + GZIP_WINDOW_BYTES

#: The first pass's `SKIP_SCRATCH` (`first_pass/pass.rs`), mirrored: what a
#: read skipping to its first wanted byte decodes into.
GZIP_SKIP_SCRATCH = 64 * 1024


def gzip_pass_bytes() -> int:
    """What a first pass holds besides its tasks: two forward decodes — the
    frontier and one behind it — each its inflater, its window copy and its
    input chunk, and the skip scratch. Its windows are on disk.

    `PASS_BYTES` (`first_pass.rs`), mirrored."""
    decode = GZIP_DECODER_BYTES + GZIP_WINDOW_BYTES + GZIP_INPUT_CHUNK
    return 2 * decode + GZIP_SKIP_SCRATCH


def gzip_speculation_bytes(reach: int, feed: int) -> int:
    """The most one running speculation holds: its input, from its reach to
    the limit's worth past it, a block's header and a feed; its two sinks at
    their rooms, the marked one two bytes a value; the guess it hands back;
    and its state.

    `pgdt_gzip_seek::ReachTask::speculation_bytes` (`speculate.rs`, `most_held`),
    mirrored."""
    limit = GZIP_SPECULATION_LIMIT
    past = max(limit, GZIP_CHAIN_PAST)
    held = reach + past + GZIP_LONGEST_HEADER + feed + GZIP_INPUT_PAD
    sinks = 3 * (limit + GZIP_ROOM_PAST_LIMIT)
    return held + sinks + 2 * GZIP_WINDOW_BYTES + GZIP_TASK_STATE_BYTES


def gzip_decode_bytes() -> int:
    """The most one reach's decode holds, handed out or done: its window, its
    plaintext and a byte, its events and pieces, its engine and its state.

    `pgdt_gzip_seek::ReachTask::decode_bytes` (`reach.rs`, `most_held`), mirrored."""
    guessed = GZIP_EVENTS_A_GUESS + 3
    events = (2 * guessed + 1) * GZIP_EVENT_BYTES
    pieces = guessed * GZIP_PIECE_BYTES
    buffers = GZIP_WINDOW_BYTES + GZIP_SPECULATION_LIMIT + 1 + events + pieces
    return buffers + GZIP_DECODER_BYTES + GZIP_TASK_STATE_BYTES


def gzip_task_bytes(reach: int = GZIP_REACH) -> int:
    """What one task ahead of a first pass's frontier is charged: a running
    speculation, fed a read of `INPUT_CHUNK` or a reach where that is longer;
    `DECODES_A_TASK` decodes held for the frontier; `GUESSES_A_TASK` guesses,
    each with the window of a decode queued behind it; and its read buffer.
    No decode's plaintext buffer is freed while the pass runs, the pass
    keeping each for the next decode (D124).

    `Reaches::task_bytes` at `Reaches::SHIPPED` (`first_pass/ahead.rs`),
    mirrored, or at a `reach` a measured leg cuts in its place
    (`GZPASS_REACH_BYTES`). **All of it but a few reaches' worth is six
    speculation limits** — a speculation's input past its reach and its two
    sinks four, and two decodes held — which is why this figure is
    what prices that constant: no leg varies it, and a first-pass
    cell's remainder is read against a charge it dominates
    (`docs/design/decisions.md`, "D124")."""
    feed = max(reach, GZIP_INPUT_CHUNK)
    running = max(gzip_speculation_bytes(reach, feed), gzip_decode_bytes())
    decodes, guesses = GZIP_DECODES_A_TASK, GZIP_GUESSES_A_TASK
    held = decodes * gzip_decode_bytes() + guesses * 3 * GZIP_WINDOW_BYTES
    return running + held + GZIP_INPUT_CHUNK


def gzip_first_pass_charge(jobs: int, stored_size: int) -> int:
    """What the budget rule charges `jobs` workers of a single member's first
    pass over a `stored_size`-byte file: each the larger of the pass's own
    charge and a task's, on a file of more than one reach, where a task can
    run at all, and the pass's alone otherwise. **No pool**: a first pass
    retains no parcel, its index being the by-product.

    `FirstPass::default_worker_memory`, mirrored — a local file, so no
    download is added. Charged at one worker too, though a serial pass runs no
    task: the charge is per worker whatever runs on it."""
    reaches = max(1, -(-stored_size // GZIP_REACH))
    per_worker = max(gzip_pass_bytes(), gzip_task_bytes()) if reaches > 1 else gzip_pass_bytes()
    return jobs * per_worker


def gzip_parcel_reader_bytes(parcel: int) -> int:
    """What one parcel-decoding reader of a local gzip file with
    `parcel`-sized parcels holds: its parcel slot, the scan's chunk, and the
    decode's pulling footprint — the inflater, the window read as the pallet
    begins, and the input chunk, every registered parcel compressing past
    `GZIP_INPUT_CHUNK` so
    the chunk saturates its cap, as `XZ_DECODE_FOOTPRINT`'s does.

    `StreamCharge::reader_bytes` over `DeflateCodec::pulling_footprint`,
    mirrored — `reader_bytes` with gzip's decoder in place of liblzma's."""
    return parcel + memory_model.LIBRARY_CHUNK_BYTES + GZIP_PALLET_DECODE + GZIP_INPUT_CHUNK


def gzip_parcel_charge(parcel: int, jobs: int) -> int:
    """What the budget rule charges `jobs` parcel-decoding readers of a gzip
    file with `parcel`-sized parcels: the per-reader term times the count, plus
    the retention list they share (`pool_bytes`), as `charge_bytes` is for
    `.xz`."""
    return jobs * gzip_parcel_reader_bytes(parcel) + memory_model.pool_bytes(parcel, jobs)


def bgzf_pallet() -> int:
    """The plaintext a pallet of a BGZF file holds where every member is a full
    `BGZF_BLOCK`: members join a pallet until it holds the spacing, so a pallet
    is the fewest members reaching it (`pgdt_gzip_seek::Walk`, `placement.rs`),
    and is one parcel. Every pallet of `control_bgzf` but its last is this size,
    the plaintext holding many pallets, and the last is smaller, so it is the
    file's largest pallet and largest parcel."""
    members = -(-LIBRARY_GZIP_SPACING // BGZF_BLOCK)
    return members * BGZF_BLOCK


def gzip_leg_charge(kind: str, jobs: int, stored_size: int) -> tuple[int, int]:
    """`(billed, pool)` for one `gzip-resident` leg of `kind`
    (`shapes.GZIP_RSS_LEGS`): what the rule charges `jobs` workers under the
    leg's charge, and the part of it a retention list holds. **An indexed
    member's is not predicted**: its largest parcel is where a deflate block
    ended past the spacing, which no constant states, so it is read off the
    run's bill (`frame_charge.solved_parcel`)."""
    if kind in ("pass", "gathering"):
        return gzip_first_pass_charge(jobs, stored_size), 0
    if kind == "walked":
        parcel = bgzf_pallet()
        return gzip_parcel_charge(parcel, jobs), memory_model.pool_bytes(parcel, jobs)
    raise ValueError(f"no gzip charge named {kind!r}")
