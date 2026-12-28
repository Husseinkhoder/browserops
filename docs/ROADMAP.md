# Roadmap

Implemented and verified in this build:
- [x] First-run setup → first admin; admin-only user management with roles
- [x] Admin panel: users, workspaces + allowlist, profiles, egress registry,
      recipes, runs, CAPTCHA policy, settings
- [x] Allowlist guard enforced at run start and re-checked in preflight
- [x] Recipe policy checker + AES-256-GCM sealed versioning
- [x] Run state machine with human checkpoint, concurrency caps, per-profile
      mutex, orphan recovery
- [x] Hash-chained audit log with live chain verification
- [x] Embedded high-quality dark UI (no build step) + local fixture page
- [x] CI: linux fmt/clippy/test + Windows exe artifact & release

Implemented in v0.2 (2026-12-28):
- [x] Provider layer: local Chromium (auto-detect + CDP), Donut REST adapter
      (402/401/409/429 mapped to explicit errors), Camoufox launcher probe
- [x] Allowlist accepts hostnames, IPv4/IPv6 and wildcards; DNS pin at launch
- [x] Element Explorer (page surface extraction with robust selectors)
- [x] In-page recorder with ON/OFF switch + Stop & convert to recipe steps
- [x] Baseline fingerprint masking + live fingerprint check
- [x] Windows installer (Inno Setup) + `--version`/`--no-open`/auto-open
- [x] AI assistant (OpenAI-compatible endpoint, tool-using agent, guarded
      deletes via confirmation cards, per-user daily caps, full audit trail)

Next milestones (interfaces already shaped):
1. **M-Keychain** — move the vault master key into the OS keychain
   (`keyring` crate; Windows Credential Manager first), keeping the env-var
   and key-file fallbacks documented.
2. **M-Egress** — profile-scope proxy attach + probe (exit IP/ASN/geo/DNS/
   WebRTC/IPv6/latency) with fail-closed enforcement; then WireGuard/Proton/
   Express adapters per PROVIDER_MATRIX.
3. **M-Fingerprints** — engine-native identity specs, persistence,
   egress-aligned locale/timezone, canary validation with critical/warning
   classification and a per-profile quality report.
4. **M-Captcha-Auto** — 2Captcha / Anti-Captcha / CapSolver adapters with
   health/balance checks, budgets, circuit breaker; unknown challenges always
   fall back to human handoff.
5. **M-RemoteRunner** — optional server-side execution boundary so sealed
   packages never decrypt on the operator's machine (the only true way to
   hide scripts; see SECURITY.md).
