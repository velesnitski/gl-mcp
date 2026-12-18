# ADR 088: Outbound TLS uses rustls with hybrid post-quantum key exchange

**Status:** Accepted
**Date:** 2026-12-04

## Context

Every outbound HTTP client (GitLab, OSV, endoflife.date) used reqwest's default
TLS, which is the platform library: SecureTransport on macOS (TLS 1.2 at most),
the host's OpenSSL on Linux, SChannel on Windows. Key exchange was therefore
classical everywhere, and the negotiated protocol depended on the machine. Traffic
recorded today could be decrypted later by a quantum-capable adversary; API tokens
travel in that traffic.

## Decision

- reqwest is built without default TLS and with rustls
  (`rustls-tls-native-roots-no-provider`). The aws-lc-rs crypto provider is
  installed once, process-wide, by `client::http_builder()`, which every outbound
  client now uses.
- aws-lc-rs offers the hybrid `X25519MLKEM768` group first and keeps classical
  X25519/P-256 for servers that do not support it, so nothing breaks on older
  servers.
- Trust roots still come from the operating system store, so self-hosted GitLab
  behind a private CA keeps working.
- native-tls and OpenSSL drop out of the dependency tree.
- A unit test pins the provider's first key-exchange group to `X25519MLKEM768`.

## Consequences

- Same TLS behaviour on every platform; TLS 1.3 on macOS.
- Hybrid key exchange wherever the server supports it; certificates and
  signatures remain classical (no post-quantum certificates are deployed yet).
- aws-lc-rs adds a C/assembly build step (prebuilt where available).

## Addendum (2026-12-17): glibc floor of the Linux binary

The TLS provider compiles C code, and C built against a recent glibc picks up
symbols that only exist there (C23 `strtol`/`sscanf` redirects). The release built
on the newest Ubuntu image therefore required glibc 2.38 and would not start on
Debian 12 or Ubuntu 22.04, which consumers run in CI containers. The Linux binary
is now built on Ubuntu 22.04, and the release fails if it requires anything newer
than glibc 2.35.

The first release after that change failed its link step: the build cache restored C
objects compiled on the newer image. The cache is now keyed by runner image, and the
glibc check stays as the gate that caught it.
