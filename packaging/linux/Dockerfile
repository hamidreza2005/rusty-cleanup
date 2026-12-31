# Builds the Linux downloads. Programs need at least the C library they were
# built with, so this uses the oldest Ubuntu the packages should run on.
FROM ubuntu:22.04

RUN apt-get update \
    && apt-get install -y --no-install-recommends build-essential ca-certificates curl dpkg-dev file \
    && rm -rf /var/lib/apt/lists/*

ENV RUSTUP_HOME=/opt/rustup PATH=/opt/cargo/bin:$PATH
RUN curl -fsSL https://sh.rustup.rs -o /tmp/rustup.sh \
    && CARGO_HOME=/opt/cargo sh /tmp/rustup.sh -y --no-modify-path --profile minimal --default-toolchain 1.100.1 \
    && rm /tmp/rustup.sh
RUN CARGO_HOME=/opt/cargo cargo install cargo-deb --locked --version 3.8.0 \
    && rm -rf /opt/cargo/registry

# Writable by whatever user the container runs as.
RUN mkdir /cache && chmod 1777 /cache
