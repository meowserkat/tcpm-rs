FROM rust:1-slim AS build
WORKDIR /src
COPY . .
RUN cargo build --release

FROM debian:stable-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates && rm -rf /var/lib/apt/lists/*
COPY --from=build /src/target/release/tcpm /usr/local/bin/tcpm
WORKDIR /data
EXPOSE 5000
ENTRYPOINT ["tcpm", "-c", "/data/config.toml"]
