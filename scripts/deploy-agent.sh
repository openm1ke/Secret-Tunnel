#!/usr/bin/env sh
# Build the Linux x86_64 server agent on this machine and install it on a
# server over SSH, without waiting for the release workflow.
#
#   scripts/deploy-agent.sh user@host -i key [-p port] [--pin SHA256:...]
#   scripts/deploy-agent.sh admin@example.org -p 2222 -i ~/.ssh/id_ed25519
#
# The agent has no C dependencies, so Rust's own linker produces a static
# musl binary on macOS or Linux (`rustup target add x86_64-unknown-linux-musl`).
# The archive is laid out like the release one and installed with
# install-server-agent.sh: SHA256 check, self-test, backup and `--rollback`.
# Running sessions keep their agent until they reconnect.
set -eu
[ "$#" -ge 1 ] || { echo "Usage: $0 user@host -i key [-p port] [--pin SHA256:...]" >&2; exit 2; }
target=$1
shift
case "$target" in
    ?*@?*) user=${target%%@*}; host=${target#*@} ;;
    *) echo "Specify user@host" >&2; exit 2 ;;
esac
key=
port=22
pin=known_hosts
while [ "$#" -gt 0 ]; do
    case "$1" in
        -i) key=${2:?missing key path} ;;
        -p) port=${2:?missing port} ;;
        --pin) pin=${2:?missing host pin} ;;
        *) echo "Unsupported option. Use -i, -p or --pin." >&2; exit 2 ;;
    esac
    shift 2
done
[ -f "$key" ] || { echo "Specify a private key with -i" >&2; exit 2; }
root=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
triple=x86_64-unknown-linux-musl

CARGO_TARGET_X86_64_UNKNOWN_LINUX_MUSL_LINKER=${CARGO_TARGET_X86_64_UNKNOWN_LINUX_MUSL_LINKER:-rust-lld} \
    cargo build --manifest-path "$root/udp-agent/Cargo.toml" --features download --release --target "$triple" --locked
binary="$root/udp-agent/target/$triple/release/secret-tunnel-agent"

stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
cp "$binary" "$stage/secret-tunnel-agent-linux-x86_64"
cp "$root/scripts/install-server-agent.sh" "$root/scripts/setup-file-services.py" "$root/udp-agent/test_echo.py" "$stage/"
shasum -a 256 "$stage/secret-tunnel-agent-linux-x86_64" | cut -d ' ' -f 1 > "$stage/secret-tunnel-agent.sha256"
# macOS tar would add extended attributes that GNU tar warns about.
if tar --version 2>/dev/null | grep -q bsdtar; then
    COPYFILE_DISABLE=1 tar --no-xattrs -czf "$stage.tar.gz" -C "$stage" .
else
    tar -czf "$stage.tar.gz" -C "$stage" .
fi
trap 'rm -rf "$stage" "$stage.tar.gz"' EXIT

# No interactive trust prompt or fallback to another client.
cargo run --quiet --locked --manifest-path "$root/tunnel-core/Cargo.toml" --example core_ssh -- pipe "$host" "$port" "$user" "$key" "$pin" 'set -e
dir=$(mktemp -d /tmp/st-agent.XXXXXX)
trap "rm -rf \"$dir\"" EXIT
tar -xzf - -C "$dir"
sh "$dir/install-server-agent.sh"
"$HOME/.local/bin/secret-tunnel-agent" --version' < "$stage.tar.gz"
