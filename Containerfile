# syntax=docker/dockerfile:1

# Build stage: alpine rust image targets musl, so the binary is fully static.
FROM rust:alpine AS builder
RUN apk add --no-cache build-base
WORKDIR /app
COPY Cargo.toml Cargo.lock ./
COPY src ./src
COPY web ./web
RUN cargo build --release
RUN mkdir -p /app/data && chown 1000:1000 /app/data

# Final stage: scratch, one binary and a writable /data directory.
FROM scratch
COPY --from=builder /app/target/release/lan-chatty /lan-chatty
COPY --from=builder --chown=1000:1000 /app/data /data
ENV PORT=47811
EXPOSE 47811
USER 1000:1000
ENTRYPOINT ["/lan-chatty"]
