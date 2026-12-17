# ADR 084: Formatting, lints and advisories are CI gates

**Status:** Accepted
**Date:** 2026-11-30

## Context

CI ran `cargo check` and `cargo test` only. The code had never been through
rustfmt, clippy reported warnings that nobody saw, the toolchain floated on
`stable` (so local and CI lint output disagreed), and dependency advisories were
checked by hand.

## Decision

- One mechanical `cargo fmt` commit, listed in `.git-blame-ignore-revs` so blame
  skips it. Default rustfmt style: no configuration to maintain.
- Clippy warnings fixed. Where a lint is a judgment call (an orchestration
  function's argument count), the exception is a local `#[expect(...)]` with a
  reason, never a crate-wide allow — it then fails if the reason goes away.
- `rust-toolchain.toml` pins the toolchain (with rustfmt and clippy) so local
  and CI agree; `rust-version` in Cargo.toml declares the MSRV. Bumped on purpose.
- CI gates on every push: `cargo fmt --check`, `cargo clippy --all-targets --
  -D warnings`, tests. `cargo deny check` runs when dependencies change and weekly,
  so a new advisory against an unchanged lockfile is still caught.

## Consequences

- A formatting or lint regression fails CI instead of accumulating.
- New advisories surface without a manual check.
- Toolchain bumps are a deliberate one-line change, with lint fixes in the same
  commit.

## Addendum

The first audit run found RUSTSEC-2026-0592 (url); fixed in the same release.
`chrono`'s "unmaintained" notice is a warning, not a failure: no maintained
replacement is required for the date handling used here.

## Addendum: cargo-deny replaces cargo audit

One supply-chain check instead of two: `cargo deny check` covers RustSec
advisories (as `cargo audit` did) plus licences, duplicate versions and sources.
Policy in `deny.toml`: permissive licences compatible with MIT only; duplicate
versions warn (mostly transitive, outside our control); wildcard requirements,
unknown registries and git sources are refused; the chrono unmaintained notice
is ignored with a stated reason.

## Addendum (2026-12-17)

New RustSec advisories against the JSON parser failed `cargo deny check` on dev; the
lockfile moves to the patched release. This is the gate working as designed: no
release ships while an advisory is open.
