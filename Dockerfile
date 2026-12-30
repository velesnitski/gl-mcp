# Same version as rust-toolchain.toml; bump both together. The Debian release
# matches the runtime image, so the glibc versions agree.
FROM rust:1.99.1-slim-trixie AS builder
WORKDIR /app
COPY . .
RUN cargo build --release --locked

# No shell or package manager, CA certificates included, runs as non-root (ADR 097).
FROM gcr.io/distroless/cc-debian13:nonroot
COPY --from=builder /app/target/release/gl-mcp /usr/local/bin/gl-mcp
EXPOSE 8000
ENTRYPOINT ["gl-mcp"]
# Inside a container the listener must leave loopback, so GL_MCP_HTTP_TOKEN is
# required: without it the server refuses to start.
CMD ["--transport", "http", "--host", "0.0.0.0", "--port", "8000"]
