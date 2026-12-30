# syntax=docker/dockerfile:1

# Build stage: alpine rust image targets musl, so the binary is fully static.
FROM rust:alpine AS builder
RUN apk add --no-cache build-base
WORKDIR /app
COPY Cargo.toml Cargo.lock ./
COPY src ./src
COPY web ./web
RUN cargo build --release

# Final stage: scratch, exactly one file in the image.
FROM scratch
COPY --from=builder /app/target/release/lan-chatty /lan-chatty
ENV PORT=47811
EXPOSE 47811
ENTRYPOINT ["/lan-chatty"]
