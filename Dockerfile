# For testing. Nothing of the project is copied in. The downloads are built with
# packaging/linux/Dockerfile.
ARG RUST_IMAGE=rust:slim-trixie
FROM ${RUST_IMAGE}

# mingw is only here to check the Windows code from Linux.
RUN apt-get update \
    && apt-get install -y --no-install-recommends gcc-mingw-w64-x86-64 ca-certificates \
    && rm -rf /var/lib/apt/lists/*
RUN rustup component add clippy && rustup target add x86_64-pc-windows-gnu

# Writable by whatever user the container runs as.
RUN mkdir /cache && chmod 1777 /cache
