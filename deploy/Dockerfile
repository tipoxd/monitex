# Imagen del servidor Monitex (headless).
# NOTA: el binario `monitex-server` se crea en F3; hasta entonces este
# Dockerfile documenta la forma final y no compila.

FROM rust:1-bookworm AS builder
WORKDIR /src

# Cache de dependencias: copiar primero los manifiestos.
COPY Cargo.toml Cargo.lock* ./
COPY branding.toml ./
COPY crates ./crates
COPY apps ./apps

RUN cargo build --release -p monitex-server

FROM debian:bookworm-slim

RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates tzdata \
    && rm -rf /var/lib/apt/lists/*

RUN useradd --system --home /data --shell /usr/sbin/nologin monitex
COPY --from=builder /src/target/release/monitex-server /usr/local/bin/monitex-server

USER monitex
WORKDIR /data
EXPOSE 8787

ENV MONITEX_BIND=0.0.0.0:8787 \
    MONITEX_DB=/data/monitex.db

ENTRYPOINT ["/usr/local/bin/monitex-server", "run"]
