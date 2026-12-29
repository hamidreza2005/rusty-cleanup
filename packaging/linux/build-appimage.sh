#!/bin/sh
# Builds dist/rusty-cleanup-x86_64.AppImage. Meant to run in the container:
#   docker compose run --rm appimage
set -eu

tool=/cache/appimagetool
if [ ! -x "$tool" ]; then
    curl -fL -o "$tool.partial" \
        https://github.com/AppImage/appimagetool/releases/download/continuous/appimagetool-x86_64.AppImage
    chmod +x "$tool.partial"
    mv "$tool.partial" "$tool"
fi

cargo build --release --locked -p rusty-cleanup

app=$(mktemp -d)/AppDir
install -D "$CARGO_TARGET_DIR/release/rusty-cleanup" "$app/usr/bin/rusty-cleanup"
cp /src/packaging/linux/rusty-cleanup.desktop /src/packaging/linux/rusty-cleanup.svg "$app/"
ln -s usr/bin/rusty-cleanup "$app/AppRun"

# The container has no FUSE, so the tool has to unpack itself to run.
ARCH=x86_64 "$tool" --appimage-extract-and-run "$app" /dist/rusty-cleanup-x86_64.AppImage
