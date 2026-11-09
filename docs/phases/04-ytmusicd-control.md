# Phase 4 — ytmusicd control plane

**Status:** implemented; user-session and second-UID checks pending
**Depends on:** Phase 0  
**Goal:** Frontend controls playback; daemon runs local player + MPRIS.

## In scope

- [x] `modules/ytmusicd` user service
- [x] Local player backend (mpv — D4)
- [x] MPRIS2 Play/Pause/Seek/Next + Metadata (Next advances local-file queue)
- [x] Bookmark persistence for resume (current file, position, queue)
- [ ] Credentials loaded by daemon — no YT integration until Phase 5; do not pass secrets through shell

## Out of scope

- Streaming audio into Quickshell
- Cross-user pipes
- Picking a specific unofficial YT crate/lib version (A16 — do in Phase 5)

## Acceptance tests

- [x] `playerctl` can play-pause the player (isolated session bus smoke test)
- [x] Pause/stop mid-track; restart service; resume near same position (isolated bus smoke test, 18s → 18s)
- [ ] Audio only on that user’s PipeWire (mpv configured `--ao=pipewire`; live output verification pending)
- [ ] Second OS user does not see first user’s queue/credentials (needs second user session)

## Notes / blockers

Local-file sources are deliberate until Phase 5 picks an unofficial YT library.
The service owns no credentials yet. `systemd --user` owns the mpv child via
the unit's default control group; manual runs should terminate the child too.
Live audio and multi-user checks need a suitable host/session and are not
claimed as verified. Re-run `bash modules/ytmusicd/tests/smoke.sh` after a
local Cargo build. See `modules/ytmusicd/README.md` for usage.
