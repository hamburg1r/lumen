# ytmusicd (Phase 4)

Per-user mpv playback service on the session bus: `org.mpris.MediaPlayer2.ytmusicd`.
Audio goes to this user's PipeWire; neither Quickshell nor `lumen` plays audio.

Install `.#default` (includes mpv and `ytmusicd`) or `.#ytmusicd`. Enable the
packaged `ytmusicd.service` with `systemctl --user link /path/to/result/share/systemd/user/ytmusicd.service`
and `systemctl --user enable --now ytmusicd.service`. Do not run a second copy.

```sh
ytmusicd open /path/to/local-audio.mp3    # replace current file and queue
ytmusicd enqueue /path/to/next-audio.mp3  # queue a local file
playerctl -p ytmusicd play-pause
playerctl -p ytmusicd position 30
playerctl -p ytmusicd next
playerctl -p ytmusicd metadata
```

The CLI sends paths over the session bus; `org.lumen.Music.Open` and `Enqueue`
are also available at `/org/mpris/MediaPlayer2`. Files must exist locally.
Bookmarks (current file, position in microseconds, queued files) are written
atomically to `$XDG_STATE_HOME/lumen/music-bookmark.json` (or
`~/.local/state/lumen/`). Restart loads the last file **paused** at its last
position. `Stop` retains the bookmark; `Play` resumes it. `Previous` has no
history yet. No credentials are used or stored in this phase: YouTube login,
resolution, caching and artwork are Phase 5.

To repeat the isolated D-Bus queue, seek, stop and restart check, build with
`cargo build --manifest-path modules/ytmusicd/Cargo.toml` and run
`bash modules/ytmusicd/tests/smoke.sh` from the repository root. This does
not prove live audio output or isolation across two OS users.
