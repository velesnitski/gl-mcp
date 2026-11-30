# ADR 085: No Rust file over 1000 lines

**Status:** Accepted
**Date:** 2026-11-30

## Context

Fourteen source files had grown past 1000 lines, the largest past 4500. Each
mixed API calls, pure logic, rendering and tests, so a reader had to page
through unrelated code to change one thing, and reviews touched huge files.

## Decision

- No `.rs` file over 1000 lines, enforced by a test in `tests/source_hygiene.rs`.
- A large module becomes a directory with one rule, applied mechanically:
  - `mod.rs` keeps types, impl blocks, constants and macros;
  - free functions move by role to `fetch.rs` (async API calls), `logic.rs`
    (pure) and `render.rs` (report text), numbered (`fetch2.rs`) only when a
    role itself exceeds the limit;
  - each part is re-exported from `mod.rs` with the visibility its items had,
    so every public path is unchanged; private functions become `pub(super)`;
  - test modules move to their own files (`tests.rs`, children if large).
- The server's tool methods are one `#[tool_router(router = <area>_router)]`
  impl per area (projects, issues and MRs, CI, commits, code); `tool_router()`
  combines them with `+`, so the router, the tool list and read-only pruning
  are unchanged.
- Parameter structs are grouped by area, one file per group, re-exported.

## Consequences

- Pure move: same 122 tools, same tests, golden snapshots unchanged.
- New code goes into the part that matches its role; a file nearing the limit
  is split by the same rule, not exempted.
