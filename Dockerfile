# For building and testing. Nothing of the project is copied in.
ARG RUST_IMAGE=rust:slim-trixie
FROM ${RUST_IMAGE}

# mingw is only here to check the Windows code from Linux. curl and file are
# for building the AppImage.
RUN apt-get update \
    && apt-get install -y --no-install-recommends gcc-mingw-w64-x86-64 ca-certificates curl file \
    && rm -rf /var/lib/apt/lists/*
RUN rustup component add clippy && rustup target add x86_64-pc-windows-gnu

# Writable by whatever user the container runs as.
RUN mkdir /cache && chmod 1777 /cache
