# Runs in `docker compose run --rm safety`: the tests that need several disks.
set -eu

# These tests delete things. Never run them on a real machine.
for disk in /fake /fake/victim/nas /fake/data /fake/linked /fake/usb /fake/shared /fake2/pool /fake2/pool/victim/bound; do
    mountpoint -q "$disk" || { echo "Only for the safety container: $disk is not a made-up disk." >&2; exit 1; }
done
[ -f /.dockerenv ] || { echo "Only for the safety container." >&2; exit 1; }

as_user() { setpriv --reuid="$TEST_UID" --regid="$TEST_GID" --clear-groups "$@"; }

mkdir -p /fake/home /fake/victim /fake/data/mine /fake2/pool/victim
chown "$TEST_UID:$TEST_GID" /fake/home /fake/victim /fake/data/mine /fake2/pool/victim
chmod 1777 /fake2/pool /fake2/pool/victim/bound
# A shared Trash, as an administrator would set one up.
mkdir -m 1777 /fake/shared/.Trash

build() { as_user cargo test --locked -p rusty-cleanup-core --features test-deletes --lib "$@"; }
build -- --ignored --test-threads=1 disks_
# Built as a release is, without the switch that lets tests delete for good.
as_user cargo test --locked -p rusty-cleanup-core --test linux_normal_build -- --ignored

# Cargo must not run as root, or the cache ends up with files you can't change.
program=$(build --no-run --message-format=json | sed -n 's/.*"executable":"\([^"]*\)".*/\1/p' | tail -n 1)
"$program" --ignored root_
