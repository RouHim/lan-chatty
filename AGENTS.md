# AGENTS.md

Rules for agents and contributors working on lan-chatty. Docs and UI are in English.

## Commit messages

Conventional Commits, enforced by CI (`wagoid/commitlint-github-action`, rules in
`.commitlintrc.json` = `@commitlint/config-conventional`):

- Format: `<type>(<scope>): <subject>`, e.g. `feat(polls): allow multi-vote polls`
- `feat` bumps minor, `fix`/`perf` bump patch, everything else (`docs`, `chore`, `ci`, `test`, `refactor`, `style`, `build`) does not release
- Breaking change: `!` after type/scope or a `BREAKING CHANGE:` footer, bumps major
- Subject in English, imperative, no trailing period

## Releases

Do not create tags or releases manually. After green CI on `main`, the `release` job
in `.github/workflows/ci.yml` (config: `.releaserc.json`) derives the version from the
commit messages, commits `Cargo.toml`, `Cargo.lock` and `CHANGELOG.md` as
`chore(release): <version> [skip ci]`, pushes tag `v<version>`, creates the GitHub
release, and publishes the container to `ghcr.io/rouhim/lan-chatty` with tags
`vX.Y.Z`, `X.Y.Z`, `X.Y`, `X` and `latest`.

## Code rules

- Rust only. No `unwrap()` or `expect()` outside `#[cfg(test)]` code; use `?`,
  `unwrap_or`, `unwrap_or_else`.
- Flat modules in `src/`, declared once in `src/main.rs`. Frontend lives in `web/`
  and is embedded into the binary at compile time.
- Tests are plain `#[test]` with BDD-style names; e2e tests in `e2e/` use `node:test`
  with a real Chromium (see DEVELOPMENT.md).
- Keep dependencies minimal, latest stable, pinned in `Cargo.toml`.
- Log with `tracing`; level via `LAN_CHATTY_LOG`.
- Plain HTTP over IPv4 only, no TLS. Never expose it to the public internet.
- Before finishing any change, `cargo fmt`, `cargo clippy --all-targets -- -D warnings`
  and `cargo test` must pass; CI enforces the same.
