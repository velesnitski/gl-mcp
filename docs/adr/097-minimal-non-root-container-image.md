# ADR 097: Minimal, non-root container image

## Status

Accepted

## Context

The image was built on a general-purpose Debian base and ran as root. Most of what
that base ships is never used by one binary, yet every package in it
can carry known vulnerabilities, including ones the distribution does not plan to fix.
The builder image had also fallen behind the pinned toolchain.

## Decision

1. The runtime image is `distroless/cc-debian13:nonroot`: glibc, libgcc and CA
   certificates, with no shell or package manager, running as an unprivileged user.
2. The builder is the Rust version pinned in `rust-toolchain.toml`, on the same Debian
   release as the runtime, and builds with `--locked`.
3. Yanked crate versions in the lockfile are replaced with their published successors.
   No other dependency moves.

## Consequences

- Far fewer packages to patch, and a compromised process is not root.
- `docker exec … sh` no longer works; debug with logs or a separate debug image.
- Files mounted into the container must be readable by the unprivileged user.
- `rust-toolchain.toml` and the builder tag are bumped together.
