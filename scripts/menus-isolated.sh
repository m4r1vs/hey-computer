#!/usr/bin/env bash
# Runs a command where it cannot reach the session it is started from: test/isolated.sh [--bind PATH]… CMD…
# An empty home, no session and system bus but a private one, no network but this machine's own 127.0.0.1, no
# secrets, and an environment built from nothing. Only this directory and each PATH can be written.
# Compile before: `cargo test --no-run && test/isolated.sh cargo test --offline`.
# Tests refuse to run (exit code 97) without it.
set -euo pipefail

root=$(cd "$(dirname "$(readlink -f "$0")")/.." && pwd)
binds=()
while [ "${1:-}" = --bind ]; do
  path=$(readlink -f "$2")
  binds+=(--bind "$path" "$path")
  shift 2
done
[ $# -gt 0 ] || { sed -n '2,6s/^# //p' "$0" >&2; exit 2; }
for tool in bwrap dbus-run-session; do
  command -v "$tool" >/dev/null || { echo "isolated: $tool is missing, use the devShell" >&2; exit 2; }
done

work=$root/target/isolated/$$
mkdir -p "$work"/{home,config,cache,state,data,runtime}
chmod 700 "$work/runtime"
trap 'rm -rf -- "$work"' EXIT
# Without the services that a message can start
cat >"$work/dbus.conf" <<'CONF'
<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN" "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>
  <type>session</type>
  <listen>unix:tmpdir=/tmp</listen>
  <auth>EXTERNAL</auth>
  <policy context="default"><allow send_destination="*" eavesdrop="true"/><allow eavesdrop="true"/><allow own="*"/></policy>
</busconfig>
CONF

# All of /run: the buses, systemd, resolvers, secrets of agenix. Only the programs of NixOS come back
hide=(--tmpfs "$HOME" --tmpfs /tmp --tmpfs /run --dir "/run/user/$(id -u)")
[ ! -L /run/current-system ] || hide+=(--symlink "$(readlink /run/current-system)" /run/current-system)
cargo=${CARGO_HOME:-$HOME/.cargo}
[ ! -d "$cargo" ] || hide+=(--ro-bind "$cargo" "$cargo")
# A link to sources next to this repository
[ ! -L "$root/shell" ] || hide+=(--ro-bind "$(readlink -f "$root/shell")" "$(readlink -f "$root/shell")")

# Below a short path, because that of a socket may only have 107 bytes
box=/tmp/box
hide+=(--bind "$work" "$box")
environment=(
  ISOLATED=1 "USER=$(id -un)" "LOGNAME=$(id -un)" "PATH=$root/test/fake-bin:$PATH" TERM=dumb LANG=C.UTF-8
  "HOME=$box/home" "XDG_CONFIG_HOME=$box/config" "XDG_CACHE_HOME=$box/cache" "XDG_STATE_HOME=$box/state"
  "XDG_DATA_HOME=$box/data" "XDG_RUNTIME_DIR=$box/runtime" "CARGO_HOME=$cargo"
  # Without it, bash reads /etc/bashrc if its input is a socket, and gets the environment of a login
  SHLVL=2
)
# What the compiler of a devShell needs, or cargo would build everything again
while IFS= read -r -d '' variable; do
  case $variable in
    NIX_* | PKG_CONFIG* | CARGO_TARGET_DIR=* | RUSTFLAGS=* | LOCALE_ARCHIVE=* | WAYLAND_SHELL_EMOJI=*) environment+=("$variable") ;;
  esac
done < <(env -0)

# shellcheck disable=SC2016
bwrap --ro-bind / / --dev /dev --proc /proc "${hide[@]}" --bind "$root" "$root" "${binds[@]}" \
  --unshare-net --unshare-pid --unshare-ipc --die-with-parent --new-session --chdir "$PWD" \
  "$(command -v env)" -i "${environment[@]}" \
  dbus-run-session --config-file="$work/dbus.conf" -- \
  "$BASH" -c 'export DBUS_SYSTEM_BUS_ADDRESS=$DBUS_SESSION_BUS_ADDRESS; exec "$@"' isolated "$@"
