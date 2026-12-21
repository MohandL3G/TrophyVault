# TrophyVault

A self-hosted **multi-user Rust** gaming achievements showcase server, multi-source ingestion engine, and dynamic SVG Achievements Passport generator built with **Axum**, **Tokio**, and **SQLite**.

TrophyVault unifies **Steam Web API** libraries, **RecompLauncher** public profiles, and **CloudRedirect S3** (RustFS/MinIO/S3-compatible) offline/Family-shared stats into a minimal dark showcase with live Server-Sent Events (SSE) updates and embeddable GitHub SVG passport cards featuring an overall rating (**OVR**).

---

## Key Features

- **Multi-User Accounts & First-Time Setup**:
  - Fresh empty databases automatically boot into a **First-Time Setup** screen (`/api/auth/setup`) where the first account becomes **Admin** — no `ADMIN_PASSWORD` env var required on fresh installs.
  - Existing single-user TrophyVault databases auto-migrate into the initial Admin account (`DEFAULT_ADMIN_USERNAME`, default `MohandL3G`) using `ADMIN_PASSWORD` once.
  - Per-user isolated SQLite tables, avatars, preferences, sync integrations, personal Bearer API keys (sync/purge only), and public showcase URLs (`/u/<username>`).
  - Admin controls registration mode (`closed` | `invite` | `open`), single-use/multi-use invite codes, default showcase user, user management, and non-admin LAN S3 policy (`allow_user_lan_s3`).
- **Multi-Source Library Sync**:
  - **Steam Web API**: Owned games, cumulative playtime, last played timestamps, player summary, achievement schemas, and unlock timestamps.
  - **RecompLauncher**: Public profile showcase/played games ingestion.
  - **CloudRedirect S3**: SigV4 S3 sync for offline and Family-shared Steam playtime/unlocks.
  - Non-blocking background sync with cooldown protection and monotonic high-watermark retention (`MAX(stored, incoming)` playtime & union of unlocked achievements).
- **Minimal Web UI & Control Center**:
  - Clean header with Hunter Switcher, `Sign In` / `My Vault`, Settings gear, and `Share & Embed`.
  - Tabbed Settings modal (`Profile`, `Sync & Refresh`, `Account`, `Server Admin`, and `About` with version badge & repository links).
  - Real-time search, platform/100% filters, Last Played & completion sorting, Table view, and a responsive 6-column desktop game grid.
- **Dynamic GitHub SVG Embeds** (5 themes: **Blue**, **Gold**, **Green**, **Purple**, **Red**):
  - `GET /api/passport.svg` & `GET /api/u/{username}/passport.svg` — Full Achievements Passport card.
  - `GET /api/badge.svg` & `GET /api/u/{username}/badge.svg` — Compact 400 × 100 GitHub Profile HUD Badge.
- **Security Hardening**:
  - Argon2id password hashing, 30-day SHA-256 SQLite `HttpOnly; SameSite=Lax` session cookies, constant-time secret comparison, and sliding-window auth rate limiting (HTTP `429`).
  - SSRF validation (cloud metadata/link-local blocked; LAN/private S3 restricted to Admins unless `allow_user_lan_s3` is enabled), redirect-disabled outbound sync clients, URL secret scrubbing, and redacted unauthenticated `/api/settings`.
  - PNG/JPEG/WebP magic-byte avatar validation (5 MB limit), read-only public CORS, CSP & security headers, `Cache-Control: no-cache` on app shell/JS/CSS assets, and non-root container (`10001:10001`, `cap_drop: ALL`, `no-new-privileges:true`, built-in `--healthcheck`).

---

## Quick Start (Docker Compose)

1. Copy `.env.example` to `.env` (leave `ADMIN_PASSWORD` empty for a fresh install to use the First-Time Setup wizard; set it only when migrating a legacy single-user database):
   ```bash
   cp .env.example .env
   ```
2. Launch the server:
   ```bash
   docker compose up -d
   ```
3. Open `http://localhost:5050` and create the initial Admin account, then configure Steam, RecompLauncher, and CloudRedirect S3 inside **Settings**.

### Environment Variables

| Variable | Default | Purpose |
| :--- | :--- | :--- |
| `PORT` | `5050` | HTTP listening port. |
| `DATABASE_PATH` | `/data/trophyvault.db` | SQLite database file path. |
| `AVATAR_PATH` | `/data/avatar.png` | Legacy single-user avatar migration source path. |
| `ADMIN_PASSWORD` | _(empty)_ | Only required once when migrating an existing single-user DB. |
| `DEFAULT_ADMIN_USERNAME` | `MohandL3G` | Admin username used when migrating a legacy single-user DB. |
| `API_KEY` | _(empty)_ | Optional legacy Bearer sync key seeded during migration. |
| `STATIC_DIR` | `static` | Optional override for static web assets directory. |

All per-user profile, Steam Web API, RecompLauncher, and CloudRedirect S3 settings are managed inside the web UI and stored in SQLite.

---

## Development

```bash
# Check frontend JavaScript syntax
node --check crates/server/static/js/*.js

# Run all workspace unit & integration tests
cargo test --workspace

# Run server locally (fresh DB starts in First-Time Setup mode)
DATABASE_PATH=./data/trophyvault.db cargo run -p trophyvault-server
```

---

## License

MIT — see [Cargo.toml](Cargo.toml) and crate manifests.
