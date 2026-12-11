# Agent Working Guide: TrophyVault

This repository contains **TrophyVault**, a pure Web/Server Rust workspace powering a self-hosted gaming achievements showcase, direct Steam Web API ingestion engine, and dynamic SVG passport generator.

## Architecture & Technology Stack

The project is structured as a Cargo workspace with two crates:

- **`trophyvault-core` (`crates/core`)**: Shared data models, SQLite storage engine (`trophyvault.db` tables `games`, `trophies`, `metadata`, `preferences`, `manual_games`), SVG generator (`resvg` 0.44, `tiny-skia` 0.11), and Bloodborne/Steam helpers.
- **`trophyvault-server` (`crates/server`)**: Headless web server and REST API built with `axum` (0.7), `tokio`, and `reqwest`. Serves the cyberpunk web showcase (`static/`), ingests Steam Web API (`src/steam.rs`), RecompLauncher public profiles (`src/recomplauncher.rs`), and CloudRedirect RustFS S3 (`src/cloudredirect.rs`), manages SQLite metadata Settings, renders dynamic SVG passport cards and badges, and broadcasts live SSE updates. Packaged for production via multi-stage Docker (`Dockerfile`).

## Project Structure

```text
.
├── Cargo.toml                # Workspace definition (default-members = ["crates/server"])
├── crates/
│   ├── core/                 # Shared data models, SQLite storage, SVG generator
│   │   └── src/
│   └── server/               # Axum web server, Steam API ingestion, static assets
│       ├── src/
│       ├── static/           # Vanilla JS, CSS, HTML showcase frontend
│       └── tests/            # API & Steam ingestion integration tests
├── .env.example              # Environment configuration template (Steam + CloudRedirect)
├── Dockerfile                # Multi-stage production container build
├── docker-compose.yml        # Deployment compose manifest
└── .github/workflows/        # CI test/build and GHCR Docker release workflows
```

## Development & Agent Workflow

When developing features, bug fixes, or enhancements:

1. **Direct Commits & Pushes (`main`):**
   - Work directly on `main` using clean Conventional Commits (`feat:`, `fix:`, `docs:`, etc.) and push straight to `origin main`.
   - GitHub Actions CI (`CI TrophyVault Server`) and Docker publishing (`Publish Docker Image` -> `ghcr.io/mohandl3g/trophyvault`) run automatically on push to `main`.
   - Leave GitHub Issues and Pull Requests open for external contributors and forks — **do not** create Issues or PRs unless Mohand explicitly requests them.
2. **Targeted Implementation & Local Tests:**
   - Keep changes scoped strictly to the task. Maintain clean code and formatting.
   - Verify with `cargo test --workspace` and `node --check crates/server/static/js/*.js` before pushing.
3. **Deployment & Visual Verification:**
   - Wait for `Publish Docker Image` on `main` to succeed, back up `/root/appdata/trophyvault/trophyvault.db`, deploy on CT 100 via Docker Compose, and verify `/api/health` and live UI with local Playwright MCP on CT 103 (`https://trophyvault.mohandl3g.ly`).
