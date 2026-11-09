# systemd --user units (Phase 0)

The `.service` files here are templates: `@LUMEN@`, `@LUMEN_SHELL@`, and `@YTMUSICD@` are replaced with absolute Nix store paths in the default flake output, `result/share/systemd/user/`. Link the **packaged** units with `systemctl --user link`, then enable `lumen.service lumen-shell.service` from a graphical session and optionally `ytmusicd.service` for local music. Re-link on package upgrades. Do not enable the Lumen/shell units if niri's `spawn-at-startup` is also configured. See `docs/phases/00-skeleton.md` and `modules/ytmusicd/README.md`.
