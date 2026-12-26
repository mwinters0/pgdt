#!/bin/sh
# SessionEnd hook: remove what a Claude Code process's sessions leave in its
# temp directory, their scratchpads and `tasks/`. This is the backstop for
# `CLAUDE.md`'s rule "The session scratchpad is not a home", not the rule
# itself: by the time a session ends, what a later one needs has already moved.
#
# A session has two directories: `/tmp/claude-<uid>/<project>/<session_id>`,
# holding `tasks/`, and `/tmp/claude-<uid>/s/<12 digits>`, holding
# `scratchpad/`, which the event names as `scratchpad_dir`.
#
# `/clear` and `/resume` end a session and not its process, whose background
# commands go on writing to both, and which keeps the first session's `tasks/`
# for the later ones. So those delete nothing: the session is noted under the
# process's id, and the process's exit, whose event names its last session
# alone, removes every one noted.
#
# Only those two directories are ever removed, and only when `session_id` is a
# UUID and `scratchpad_dir` has exactly the form above, read from the event or
# from a note alike, so a malformed one cannot widen the path.
set -eu

root="/tmp/claude-$(id -u)"
project="$root/$(printf '%s' "${CLAUDE_PROJECT_DIR:?}" | sed 's/[^A-Za-z0-9]/-/g')"

is_session() {
  case "$1" in
    *[!0-9a-f-]*) return 1 ;;
    ????????-????-????-????-????????????) return 0 ;;
    *) return 1 ;;
  esac
}

is_pad() {
  case "$1" in
    *[!0-9]*) return 1 ;;
    ????????????) return 0 ;;
    *) return 1 ;;
  esac
}

remove() {
  is_session "$1" || return 0
  rm -rf -- "${project:?}/$1"
  if is_pad "$2"; then rm -rf -- "$root/s/$2"; fi
}

event=$(cat)
field() { printf '%s' "$event" | jq -r ".$1 // empty | strings"; }
sid=$(field session_id)
is_session "$sid" || exit 0
dir=$(field scratchpad_dir)
pad=${dir#"$root/s/"}
pad=${pad%/scratchpad}
if ! is_pad "$pad" || [ "$dir" != "$root/s/$pad/scratchpad" ]; then pad=; fi

case "${CLAUDE_PID:-}" in
  '' | *[!0-9]*) note= ;;
  *) note="$project/ended-by-$CLAUDE_PID" ;;
esac

case "$(field reason)" in
  clear | resume)
    [ -z "$note" ] || [ ! -d "$project" ] || printf '%s %s\n' "$sid" "$pad" >>"$note"
    exit 0
    ;;
esac

remove "$sid" "$pad"
if [ -n "$note" ] && [ -f "$note" ]; then
  while read -r sid pad; do remove "$sid" "$pad"; done <"$note"
  rm -f -- "$note"
fi
exit 0
