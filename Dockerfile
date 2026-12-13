FROM rust:1-slim-bookworm AS build
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY src ./src
COPY assets ./assets
RUN cargo build --release --locked

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates && rm -rf /var/lib/apt/lists/*
# The host runs this image as user id 61000 and a read-only root: write only to $DATA_DIR.
WORKDIR /app
COPY --from=build /src/target/release/server /app/server
# Listens on $HOST:$PORT (the host sets both).
CMD ["/app/server"]
