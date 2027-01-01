# AGENTS.md

Guidance for AI coding agents (and people) working on RustNVR. Read
[CONTRIBUTING.md](CONTRIBUTING.md) too: how pull requests are handled. The
method, from the idea to the pull request, is in
.claude/skills/rustnvr-contribute/SKILL.md (in the GitHub repository).

RustNVR is a low-CPU network video recorder in Rust. RTSP H.264/H.265 (+ AAC)
streams are written to fragmented MP4 **without decoding or re-encoding** the
video (G.711 sound is converted to Opus with libopus). A React interface
(`web/`) is built to static files served by the Axum server. Target platform:
Linux x86_64 and aarch64 only (`/proc/self`, file mode 0600, SIGTERM).

## Commands

```sh
cargo build --release                                  # binary: target/release/rustnvr
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings  # must be clean: warnings fail CI
cargo test --workspace
cargo test -p rustnvr-recorder <test_name>             # one test in one crate
cargo test -p rustnvr-app --test e2e                   # one integration test file
cargo build --release -p rustnvr-app --no-default-features  # without the built-in ONNX AI

cd web && npm ci && npm run build                      # tsc --noEmit + vite build → web/dist
cd web && npm run typecheck
cd web && RUSTNVR_URL=http://127.0.0.1:8080 npm run dev  # hot reload, API proxied to a running rustnvr

./target/release/rustnvr check-config -c config.toml
./target/release/rustnvr run -c config.toml            # from the repo root: web.static_dir = "web/dist"
```

FFmpeg/ffprobe are optional at runtime and in tests (checks needing them
are skipped). Tests use `crates/rustnvr-testkit`, a scriptable mock RTSP
server serving real H.264/H.265 fixtures (`scripts/gen-fixtures.sh`
regenerates them). More in [docs/DEVELOPPEMENT.md](docs/DEVELOPPEMENT.md)
(French).

## Rules of the code

- **Recording never depends on detection or AI**, and never decodes the
  video. Keep it that way.
- Workspace lints: `unsafe_code = "forbid"`, `missing_docs = "warn"`,
  clippy `unwrap_used`/`todo`/`dbg_macro` warn: every public item has a doc
  comment, no `unwrap()` outside tests, no `unsafe`.
- Code, comments and log messages in English. Project documents
  (ARCHITECTURE, API_CONTRACT, FRONTEND, `docs/`) in French. The README
  exists in English (`README.md`) and French (`README.fr.md`): change both.
- **Secrets**: never a password, token, camera address or RTSP path in a log
  line, a test, a fixture or a commit. Credentials stay separate from RTSP
  URLs; the `Secret` type masks `Debug`/`Display`; URLs are logged as
  `rtsp://host:port` only; the API never returns RTSP paths or credentials.
  Camera ids are `[a-z0-9_-]` (used in paths and MQTT topics).
- Blocking work (disk scans, fsync) stays off the Tokio runtime
  (`spawn_blocking`, or the recorder's own threads).
- SQL migrations (`crates/rustnvr-storage/migrations`) keep LF line endings
  (`.gitattributes`): their checksums depend on it.
- Versions are shown through `rustnvr_core::release_version()`, never
  `env!("CARGO_PKG_VERSION")` directly.

## Architecture

A modular monolith: one binary (`rustnvr`, in `crates/rustnvr-app`) built
from crates that depend on `rustnvr-core`; domain crates do not depend on
each other, and `rustnvr-app` wires them together (`src/nvr.rs`). See
[ARCHITECTURE.md](ARCHITECTURE.md).

- `rustnvr-stream`: one Tokio task per stream (Retina RTSP client, timeouts,
  backoff). Frames go to subscribers through bounded channels with
  `try_send`: a slow subscriber drops frames for itself only.
  `crates/retina` is a patched copy of the Retina library (see its
  `PATCH.md`).
- `rustnvr-recorder`: one OS thread per camera; `.mp4.part` → fsync →
  rename to `.mp4`; a new segment on any discontinuity, always starting at a
  keyframe. Also storage destinations, motion-gated recording, retention.
- `rustnvr-motion` (FFmpeg on the sub-stream) and `rustnvr-ai` (optional
  object recognition) feed events; they never block recording.
- Events go on the `EventBus` to SQLite (`rustnvr-storage`), MQTT
  (`rustnvr-mqtt`), the WebSocket, webhooks and remote upload
  (`rustnvr-remote`).
- `rustnvr-api`: Axum REST `/api/v1`, WebSocket, MP4/HLS playback, exports,
  authentication (accounts, sessions, API tokens). `rustnvr-restream`:
  RTSP republication. `rustnvr-discovery`: ONVIF and network search.
- **Files are the source of truth**:
  `<recordings_dir>/<camera>/<YYYY-MM-DD>/<YYYYMMDDTHHMMSS.mmmZ>.mp4` (UTC);
  the SQLite segment index is rebuilt from them.

Configuration: `Config::load` (`crates/rustnvr-core/src/config.rs`) reads
`config.toml`, rejects unknown keys and validates everything at once, then
merges the files written by the interface next to it (`*.ui.toml`, written
atomically with mode 0600 by the `*_store.rs` modules of `rustnvr-app`).
`config.toml` and `*.ui.toml` hold passwords: never commit them.

## Interface (`web/`, see [FRONTEND.md](FRONTEND.md))

- `web/src/types/api.ts` mirrors `crates/rustnvr-api/src/dto.rs`: change
  both together, and API_CONTRACT.md.
- No `fetch` outside `src/api/`; pages use the `DataSource` from the context
  (`data/liveSource.ts`; `data/demo/` is the demo, which never calls the
  API).
- Never call a route that does not exist: capabilities come from
  `GET /api/v1/capabilities`; a missing feature shows `Unavailable`.
- Every disabled button gets a `disabledReason`.
- **i18n — the code holds no words.** Every text is a key:
  `t('area.name')`, values as `{name}` in a second argument
  (`t('events.selectedCount', { count })`). Add each new key to
  `web/src/locales/en.json` (reference) **and** `fr.json` (must be
  complete); other languages (`da.json`…) may be partial and fall back to
  English. `npm run build` fails on an unknown key, a missing value or an
  incomplete `fr.json`; `npm run i18n` removes unused keys. See
  [web/src/locales/README.md](web/src/locales/README.md).
- No router, chart or component libraries; the palette is fixed in
  `src/index.css`.

## Before opening a pull request

- fmt, clippy `-D warnings`, the tests of the crates you touched, and
  `npm run build` if `web/` changed.
- A change users will notice gets a line in [CHANGELOG.md](CHANGELOG.md),
  under « Non publiée » (French).
- An API change updates [API_CONTRACT.md](API_CONTRACT.md) (French).
- Say what was tested and what was not.
