# Agent Working Guide: TrophyVault

This repository contains **TrophyVault** (`v0.4.0`), a pure Web/Server Rust workspace powering a self-hosted **multi-user** gaming achievements showcase, direct Steam / RecompLauncher / CloudRedirect S3 ingestion engine, and dynamic SVG passport generator.

## Architecture & Technology Stack

The project is structured as a Cargo workspace with two crates:

- **`trophyvault-core` (`crates/core`)**: Shared data models (`data.rs`), SQLite storage engine (`db.rs`, bundled `rusqlite` 0.44), SVG passport generator (`generator.rs`, `resvg` 0.51), icons (`icons.rs`), Steam helpers (`steam.rs`), and storage client (`storage.rs`).
  - Multi-user SQLite tables in `trophyvault.db`: `users`, `sessions`, `invite_codes`, `server_settings`, `user_games`, `user_trophies`, `user_preferences`, `user_manual_games`, and `user_metadata`.
  - Legacy single-user tables (`games`, `trophies`, `metadata`, `preferences`, `manual_games`) are migrated automatically into the initial Admin user via `migrate_legacy_data_to_admin` when present.
- **`trophyvault-server` (`crates/server`)**: Headless web server and REST API built with `axum` (0.8), `tokio` (1), `tower-http` (0.7), `reqwest` (0.12, rustls-tls), and `argon2` (0.5).
  - `src/auth.rs`: Multi-user auth (`/api/auth/*`), public user listing (`/api/users`), and Admin panel APIs (`/api/admin/*`) for registration mode (`closed` | `invite` | `open`), default showcase user, invite codes, user CRUD, and `allow_user_lan_s3`.
  - `src/security.rs`: Argon2id password hashing, SHA-256 opaque tokens/sessions (`HttpOnly; SameSite=Lax` cookie), constant-time comparisons, sliding-window failed-auth rate limiting, URL/S3/bucket/magic-byte image validation, SSRF protection (blocking link-local/metadata IPs; gating RFC 1918 LAN S3 endpoints for non-admins behind `allow_user_lan_s3`), and outbound URL secret scrubbing.
  - `src/steam.rs`, `src/recomplauncher.rs`, `src/cloudredirect.rs`: Per-user ingestion runners with monotonic playtime/unlock merging and redirect-disabled, secret-scrubbed HTTP clients.
  - `src/state.rs`, `src/handlers.rs`, `src/badge.rs`, `src/lib.rs`, `src/main.rs`: Per-user `UserVault` state, public showcase + scoped `/u/{username}` and `/api/u/{username}/*` routes, security headers middleware (CSP, `nosniff`, `X-Frame-Options: DENY`, `Referrer-Policy`, `Permissions-Policy`, `Cache-Control: no-cache` on app shell/JS/CSS), read-only public CORS, 5 MB avatar upload limit, SSE broadcasts, and `--healthcheck` CLI mode.
  - `static/`: Minimal vanilla HTML/CSS/JS frontend featuring the First-Time Admin Setup screen, Sign In/Register modal, Hunter Switcher, tabbed Settings modal (`Profile`, `Sync & Refresh`, `Account`, `Server Admin`, `About`), and a 6-column desktop game grid.

## Project Structure

```text
.
├── Cargo.toml                # Workspace definition (default-members = ["crates/server"])
├── crates/
│   ├── core/                 # Shared data models, SQLite storage, SVG generator
│   │   └── src/
│   └── server/               # Axum web server, auth, sync engines, static assets
│       ├── src/
│       ├── static/           # Vanilla JS, CSS, HTML showcase frontend
│       └── tests/            # API, multi-user, security & sync integration tests
├── .env.example              # Server environment configuration template
├── Dockerfile                # Multi-stage non-root (10001:10001) container build + HEALTHCHECK
├── docker-compose.yml        # Hardened deployment compose manifest (cap_drop: ALL, no-new-privileges)
└── .github/workflows/        # CI test/build and GHCR Docker release workflows
```

## Development & Agent Workflow

When developing features, bug fixes, or enhancements:

1. **Direct Commits & Pushes (`main`):**
   - Work directly on `main` using clean Conventional Commits (`feat:`, `fix:`, `docs:`, etc.) and push straight to `origin main`.
   - GitHub Actions CI (`CI TrophyVault Server`) and Docker publishing (`Publish Docker Image` -> `ghcr.io/mohandl3g/trophyvault`) run automatically on push to `main`.
   - Leave GitHub Issues and Pull Requests open for external contributors and forks — **do not** create Issues or PRs unless Mohand explicitly requests them.
2. **Auth, Security & Static Asset Hygiene:**
   - Keep `require_session_user` (cookie-only) strictly separate from `require_authenticated_user` (cookie or personal Bearer sync key) so sync keys cannot modify settings, avatars, passwords, or Admin policy.
   - Never hardcode secrets, personal Steam IDs, or credentials in code, tests, docs, or compose defaults.
   - Fresh empty databases must boot into `setup_required: true` without requiring `ADMIN_PASSWORD`.
   - Bump the `?v=<version>` cache-buster on `/css/styles.css`, `/js/app.js`, and `./api.js` whenever updating frontend assets so browsers and CDNs do not mix cached modules across deploys.
3. **Targeted Implementation & Local Tests:**
   - Keep changes scoped strictly to the task. Maintain clean code and formatting.
   - Verify with `node --check crates/server/static/js/*.js` and `cargo test --workspace` before pushing.
4. **Deployment & Visual Verification:**
   - Wait for `Publish Docker Image` on `main` to succeed, back up `/root/appdata/trophyvault/trophyvault.db*` and `avatar.png`, deploy on CT 100 (`ghcr.io/mohandl3g/trophyvault:latest`, `/root/compose/trophyvault`, bind-mounted `/root/appdata/trophyvault` owned by `10001:10001`), and verify `/api/health`, login/redaction, and live UI with local Playwright MCP on CT 103 (`https://trophyvault.mohandl3g.ly`).
