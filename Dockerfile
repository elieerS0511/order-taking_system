# Build
FROM rust:1-slim-bookworm AS builder
WORKDIR /app
COPY Cargo.toml Cargo.lock ./
RUN mkdir src && echo "fn main() {}" > src/main.rs && cargo build --release && rm -rf src
COPY migrations ./migrations
COPY templates ./templates
COPY src ./src
RUN touch src/main.rs && cargo build --release

# Runtime
FROM debian:bookworm-slim
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/*
WORKDIR /app
COPY --from=builder /app/target/release/comandera /usr/local/bin/comandera
COPY migrations ./migrations
COPY templates ./templates
COPY static ./static
ENV BIND_ADDR=0.0.0.0:8080 \
    APP_ENV=production \
    COOKIE_SECURE=true
EXPOSE 8080
CMD ["comandera"]
