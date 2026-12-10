# P18.6.4 — a seek table's frames coalesced at D113's spacing: notes

What `18.7` and `18.8` inherit from spacing a seek table's units by the
caller's base alone
([`../design/roadmap-P18-zstd.md`](../design/roadmap-P18-zstd.md), "Units of
many frames, and what is refused"). The decision is D290, the warning D19.

## What landed

- **`pgdt_zstd_seek::SeekTable::index` spaces its units at `base`**, which
  `pgdt-io` passes as `CHECKPOINT_SPACING`; the frames' windows enter only
  `Index::largest_window`, the unit decode's charge (D287). A pass still
  widens its spacing to twelve first-frame windows (`frame::spacing`, D286),
  so a table-read index and a pass's agree only where no window does that.
- **D19's seek-table warning names smaller frames alone** as its remedy, its
  units "coalesced {spacing} bytes apart" with no first frame's window.
- **Tests re-pointed**: `seekable::tests::frames_coalesce_into_units_their_windows_their_entries`
  holds a base below twelve windows unwidened; `pgdt`'s
  `a_seekable_zstd_file_too_coarse_to_seek_by_is_warned_in_its_own_words`
  warns one 52 MiB frame at gzip's spacing and holds 2 MiB frames under an
  8 MiB window unwarned, three units where twelve windows made one.
- **`CACHE_FORMAT_VERSION` 115**: the same file's stored checkpoints are
  chosen otherwise. Neither pinned digest moved (no fixture is seekable).

## What later slices inherit

- **A level-17-to-19 `zeekstd` file is now as seekable as a level-3 one**,
  its units D113's size plus a frame; `18.7`'s readings and `18.8`'s manual
  section describe that, and a seekable file is warned only for frames near
  a spacing wide.
- **A fetched seekable file is unchanged**: its index is still a pass's
  (D291, D292), spaced by twelve first-frame windows where wider.
