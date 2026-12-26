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

Next milestones (interfaces already shaped):
1. **M-Real-Engines** — native browser adapters. Start with a CDP client
   (`chromiumoxide` or equivalent) for the fixture/Chrome path; then the
   Donut REST adapter (OpenAPI-verified) and the Camoufox adapter with
   runtime capability inspection. Acceptance: launch/stop a real session on
   the local fixture through each adapter; out-of-allowlist navigation and
   popups blocked.
2. **M-Keychain** — move the vault master key into the OS keychain
   (`keyring` crate; Windows Credential Manager first), keeping the env-var
   and key-file fallbacks documented.
3. **M-Egress** — profile-scope proxy attach + probe (exit IP/ASN/geo/DNS/
   WebRTC/IPv6/latency) with fail-closed enforcement; then WireGuard/Proton/
   Express adapters per PROVIDER_MATRIX.
4. **M-Fingerprints** — engine-native identity specs, persistence,
   egress-aligned locale/timezone, canary validation with critical/warning
   classification and a per-profile quality report.
5. **M-Captcha-Auto** — 2Captcha / Anti-Captcha / CapSolver adapters with
   health/balance checks, budgets, circuit breaker; unknown challenges always
   fall back to human handoff.
6. **M-RemoteRunner** — optional server-side execution boundary so sealed
   packages never decrypt on the operator's machine (the only true way to
   hide scripts; see SECURITY.md).
