# Contributing to RustNVR

Thank you for wanting to help! Bug reports, camera tests, ideas,
translations and code are all welcome, in English or French.

*Français : les contributions en français sont bienvenues, de la même façon.*

## Asking, reporting, suggesting

- **A question, a camera that does not connect, help with the setup**:
  [Discord](https://discord.gg/6aDKTM6pXY) (forum « aide ») is usually the
  fastest.
- **A bug**: open an [issue](https://github.com/Guiyomee/RustNVR/issues/new/choose)
  with the « Bug » form: version, installation, camera and the log lines
  around the problem help a lot. Remove passwords and addresses first.
- **An idea**: the « Idea » form, or the « idées » forum on Discord. Ideas go
  into the project's to-do list; the answer says whether and when.
- **A security problem**: never in public, see [SECURITY.md](SECURITY.md).

## How development works

RustNVR is developed by its maintainer on their own server; this GitHub
repository receives each release (code, Docker image, archives). So the
history here moves by one commit per release, and `main` is always the
latest release.

Pull requests are welcome all the same:

1. Say what you plan in an issue or on Discord first, for anything bigger
   than a small fix: someone may already be on it, and the design can be
   agreed before you spend time on it.
2. Open the pull request against `main`. GitHub's checks (fmt, clippy,
   tests, web build) must pass.
3. The maintainer reviews it, then brings it into the development repository
   **with your name as author** (or co-author when it had to be adapted).
   It appears here with the next release, and the pull request is merged or
   closed with a note saying so. You are credited in the changelog.

By submitting a contribution, you agree that it is distributed under the
[PolyForm Noncommercial License 1.0.0](LICENSE) and that the author may also
offer it under other terms (see the License section of the
[README](README.md#license)).

## Building and testing

[docs/DEVELOPPEMENT.md](docs/DEVELOPPEMENT.md) (French) explains how to build
the program and the interface, run the tests and the mock cameras. In short,
on Linux:

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cd web && npm ci && npm run build
```

[ARCHITECTURE.md](ARCHITECTURE.md) describes the crates and the data path;
[FRONTEND.md](FRONTEND.md) the rules of the interface.

## A few rules of the code

- **Recording never depends on detection or AI**, and never decodes the
  video: keep it that way.
- Clippy warnings fail the build; every public item has a doc comment;
  no `unwrap()` outside tests; no `unsafe`.
- Code, comments and log messages in English; the project documents
  (ARCHITECTURE, API_CONTRACT, `docs/`) in French.
- Every text of the interface is a key, `t('area.name')`, with its text in
  both `web/src/locales/en.json` and `fr.json`; `npm run i18n` sorts them
  (see [web/src/locales/README.md](web/src/locales/README.md)).
- `web/src/types/api.ts` mirrors `crates/rustnvr-api/src/dto.rs`: change both
  together, and API_CONTRACT.md.
- **The MCP server follows the API.** A route added or changed in
  `crates/rustnvr-api` needs a look at `crates/rustnvr-api/src/mcp/tools.rs`:
  the tool to add or adapt, with its level (`read`, `act` or `admin`) and
  the same camera checks as the route. What must never reach an assistant
  (accounts, tokens, restore, updates, shutdown, cameras and storage,
  secrets) gets no tool, and its name goes to the blacklist in
  `mcp/authz.rs`. Tools call the shared `pub(crate)` functions or
  `NvrControl`, never the router. Update the tool table of API_CONTRACT.md
  and `crates/rustnvr-app/tests/mcp.rs` with it (see
  [ADR 0002](docs/adr/0002-mcp.md)).
- Never a password, a camera address or a token in a log line, a test or a
  commit.
- A change users will notice gets a line in [CHANGELOG.md](CHANGELOG.md).

## Code of conduct

Everyone taking part follows the [code of conduct](CODE_OF_CONDUCT.md): be
kind, patient and helpful.
