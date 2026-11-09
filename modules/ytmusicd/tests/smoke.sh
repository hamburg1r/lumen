#!/usr/bin/env bash
# Run from the repository root after `cargo build --manifest-path modules/ytmusicd/Cargo.toml`.
set -euo pipefail
bin="$(realpath modules/ytmusicd/target/debug/ytmusicd)"
tmp="$(mktemp -d "${TMPDIR:-/tmp/opencode}/ytmusicd-smoke.XXXXXX")"
trap 'rm -rf "$tmp"' EXIT
python3 - "$tmp" <<'PY'
import sys, wave
for name in ('first', 'second'):
    with wave.open(f'{sys.argv[1]}/{name}.wav', 'w') as f:
        f.setparams((1, 2, 8000, 0, 'NONE', 'not compressed'))
        f.writeframes(b'\0\0' * 8000 * 60)
PY
export bin tmp
dbus-run-session -- bash -c '
set -euo pipefail
export XDG_STATE_HOME="$tmp/state"
pid=""
cleanup() {
    if [[ -n "$pid" ]]; then
        pkill -P "$pid" 2>/dev/null || true
        kill "$pid" 2>/dev/null || true
        wait "$pid" 2>/dev/null || true
    fi
}
trap cleanup EXIT
"$bin" & pid=$!
sleep 2
"$bin" open "$tmp/first.wav"
"$bin" enqueue "$tmp/second.wav"
playerctl -p ytmusicd next
sleep 2
[[ "$(playerctl -p ytmusicd metadata --format "{{title}}")" == second ]]
playerctl -p ytmusicd position 18
playerctl -p ytmusicd stop
[[ "$(playerctl -p ytmusicd status)" == Stopped ]]
[[ "$(stat -c %a "$XDG_STATE_HOME/lumen")" == 700 ]]
[[ "$(stat -c %a "$XDG_STATE_HOME/lumen/music-bookmark.json")" == 600 ]]
cleanup
pid=""
"$bin" & pid=$!
sleep 2
[[ "$(playerctl -p ytmusicd status)" == Paused ]]
position="$(playerctl -p ytmusicd position)"
awk -v p="$position" "BEGIN { exit !(p > 16 && p < 20) }"
echo "ytmusicd: isolated bus, queue, stop and bookmark resume OK"
'
