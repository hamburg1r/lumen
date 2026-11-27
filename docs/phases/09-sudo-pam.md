# Phase 9 — sudo PAM module

**Status:** planned; no PAM module exists yet  
**Depends on:** Phase 1 auth broker (as a possible UI/backend, subject to security review)  
**Goal:** Provide a native PAM service module usable by sudo, rather than relying on `SUDO_ASKPASS`.

## Scope and safety

The existing `lumen-askpass` executable is only a sudo askpass helper. It is not a shared library implementing the PAM module ABI and cannot be placed in a PAM stack. This phase must produce and validate a real PAM module (for example, a platform-appropriate `pam_lumen.so`) before any PAM configuration is suggested.

PAM modules run in a security-sensitive authentication path, commonly with elevated privileges. A future implementation must not trust a caller-controlled session-bus address or environment, must not expose or log password material, and must define behavior when the user's session daemon or graphical UI is absent. The broker runs in the user session, so a privileged PAM process cannot simply connect to it as though it were a same-UID askpass client; the transport and privilege boundary require an explicit security design.

Do not replace or weaken the system's existing sudo PAM stack during development. Keep a known-good root/session available and provide a tested recovery procedure before any live configuration instructions.

## Planned acceptance criteria

- [ ] Native module builds against supported PAM headers and exports the correct PAM entry points.
- [ ] PAM conversation works with sudo prompts and handles success, denial, cancellation, timeout, and unavailable broker safely.
- [ ] Correct account and authentication semantics are preserved; sudo/PAM remains responsible for validating credentials.
- [ ] No secrets appear in argv, environment variables, logs, or persistent files.
- [ ] Unit/integration tests run in an isolated environment and cover malformed requests, wrong UID, disconnects, and concurrent requests.
- [ ] Distro-specific installation and PAM-stack guidance is reviewed, with backup and recovery steps.
- [ ] Live sudo integration is verified without making the host unrecoverable.

Until these checks pass, use the existing documented `SUDO_ASKPASS` flow if appropriate; do not configure Lumen as a PAM module.
