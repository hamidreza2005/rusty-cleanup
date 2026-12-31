#!/bin/sh
# Builds the AppImage and the .deb into dist/. Meant to run in the container:
#   docker compose run --rm packages
set -eu

# Downloads a tool once, and refuses it if it isn't exactly the expected file.
fetch() { # url sha256 file
    if ! echo "$2  $3" | sha256sum --check --status 2>/dev/null; then
        curl -fsSL -o "$3.partial" "$1"
        echo "$2  $3.partial" | sha256sum --check
        chmod +x "$3.partial"
        mv "$3.partial" "$3"
    fi
}
github=https://github.com/AppImage
fetch $github/appimagetool/releases/download/1.9.1/appimagetool-x86_64.AppImage \
    ed4ce84f0d9caff66f50bcca6ff6f35aae54ce8135408b3fa33abfc3cb384eb0 /cache/appimagetool-1.9.1
fetch $github/type2-runtime/releases/download/20251108/runtime-x86_64 \
    2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d /cache/runtime-20251108

cargo build --release --locked -p rusty-cleanup
version=$(cargo pkgid --locked -p rusty-cleanup | sed 's/.*[@#]//')

app=$(mktemp -d)/AppDir
install -D "$CARGO_TARGET_DIR/release/rusty-cleanup" "$app/usr/bin/rusty-cleanup"
cp /src/packaging/linux/rusty-cleanup.desktop /src/packaging/linux/rusty-cleanup.svg "$app/"
ln -s usr/bin/rusty-cleanup "$app/AppRun"
# The container has no FUSE, so the tool has to unpack itself to run.
ARCH=x86_64 /cache/appimagetool-1.9.1 --appimage-extract-and-run --runtime-file /cache/runtime-20251108 \
    "$app" "/dist/rusty-cleanup-$version-x86_64.AppImage"

# Already built and stripped above.
cargo deb --locked --no-build --no-strip -p rusty-cleanup -o "/dist/rusty-cleanup_${version}_amd64.deb"
