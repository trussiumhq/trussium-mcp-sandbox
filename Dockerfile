FROM rust:1.88-slim AS builder

WORKDIR /build

RUN apt-get update && apt-get install -y --no-install-recommends \
    build-essential \
    cmake \
    pkg-config \
    && rm -rf /var/lib/apt/lists/*

COPY rust/Cargo.toml rust/Cargo.lock ./rust/
COPY rust/src ./rust/src

ARG TRUSSIUM_BUILD_VERSION=""
ENV TRUSSIUM_BUILD_VERSION=${TRUSSIUM_BUILD_VERSION}
RUN cargo build --manifest-path rust/Cargo.toml --release --locked

FROM debian:bookworm-slim

RUN apt-get update && apt-get install -y --no-install-recommends \
    ca-certificates \
    git \
    && rm -rf /var/lib/apt/lists/*

COPY --from=builder /build/rust/target/release/trussium-mcp-sandbox-rs /usr/local/bin/trussium-mcp-sandbox-rs

ENV WORKSPACE_ROOT=/workspace \
    HOST=0.0.0.0 \
    PORT=8080

RUN useradd --create-home --uid 10001 sandbox \
    && mkdir -p /workspace /var/lib/trussium-mcp-sandbox \
    && chown -R sandbox:sandbox /workspace /var/lib/trussium-mcp-sandbox

USER sandbox
WORKDIR /workspace

EXPOSE 8080

CMD ["trussium-mcp-sandbox-rs"]
