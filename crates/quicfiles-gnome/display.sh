#!/usr/bin/env bash
# Runs a command with a virtual display and a D-Bus session of its own, for the GNOME app's window tests
# (GTK draws nothing without a display): `crates/quicfiles-gnome/display.sh cargo test -p quicfiles-gnome`.
# The session bus is a private one, so on a desktop the tests never reach the real one: no notification
# shows, no name is taken. Used by `just gnome-build` and by .github/workflows/sonar.yml; needs Xvfb and
# dbus-run-session (Fedora: xorg-x11-server-Xvfb, dbus-daemon; Ubuntu: xvfb, dbus).
set -euo pipefail
[[ $# -gt 0 ]] || { echo "usage: $0 COMMAND [ARGS...]" >&2; exit 2; }
[[ -n "${QUICFILES_TEST_BUS:-}" ]] || QUICFILES_TEST_BUS=1 exec dbus-run-session -- "$0" "$@"

work=$(mktemp -d)
# A free display: Xvfb writes its number once it is ready.
Xvfb -displayfd 3 -screen 0 1400x1000x24 -nolisten tcp 3>"$work/display" >/dev/null 2>&1 &
xvfb=$!
trap 'kill "$xvfb" 2>/dev/null || true; rm -rf "$work"' EXIT
for _ in $(seq 100); do
    [[ -s "$work/display" ]] && break
    kill -0 "$xvfb" 2>/dev/null || { echo "Xvfb did not start" >&2; exit 1; }
    sleep 0.1
done
[[ -s "$work/display" ]] || { echo "Xvfb did not give a display in time" >&2; exit 1; }

# X11 and Cairo: no GPU needed. No accessibility bus: there is none to talk to.
display=$(cat "$work/display")
export DISPLAY=:$display GDK_BACKEND=x11 GSK_RENDERER=cairo GTK_A11Y=none
"$@"
