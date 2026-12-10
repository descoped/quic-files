#!/usr/bin/env bash
# Checks when the GNOME app lives and ends: `just gnome-lifecycle`. Runs in the image of
# crates/quicfiles-gnome/Containerfile, under a virtual display and a session bus of its own, with every folder
# in a throwaway one (never the real home), and only in a container: it makes /.flatpak-info, which is how the
# app knows it is a Flatpak. That checks the app's own part (the window hides, QuicFiles stays until its links
# are done, then ends and stops the service), not the sandbox's: that bubblewrap ends the service with the app is
# checked by hand, in the Flatpak.
#
#   lifecycle.sh     (the programs are taken from $CARGO_TARGET_DIR/debug, else target/debug)
# shellcheck disable=SC2329  # the checks below are called through expect and wait_for
set -uo pipefail
[[ -e /.dockerenv || -e /run/.containerenv ]] || { echo "lifecycle.sh runs only in a container" >&2; exit 2; }
bin=$(realpath "${CARGO_TARGET_DIR:-target}/debug")
if [[ -z "${DBUS_SESSION_BUS_ADDRESS:-}" ]]; then
    work=$(mktemp -d)
    export WORK=$work HOME=$work/home XDG_RUNTIME_DIR=$work/run
    export XDG_DATA_HOME=$HOME/.local/share XDG_CONFIG_HOME=$HOME/.config XDG_CACHE_HOME=$HOME/.cache
    mkdir -p "$HOME/Documents" "$XDG_DATA_HOME/dbus-1/services" "$XDG_RUNTIME_DIR" && chmod 700 "$XDG_RUNTIME_DIR"
    # D-Bus starts QuicFiles as the .deb and the Flatpak install it (packaging/linux), this build.
    printf '[D-BUS Service]\nName=io.descoped.QuicFiles\nExec=%s/quicfiles-gnome --gapplication-service\n' "$bin" \
        >"$XDG_DATA_HOME/dbus-1/services/io.descoped.QuicFiles.service"
    exec dbus-run-session -- "$0" "$@"
fi
work=$WORK
unset QUICFILES_HOME
a=$XDG_DATA_HOME/quicfiles
echo "A file to share." >"$HOME/Documents/report.txt"
rm -f /.flatpak-info
trap 'rm -f /.flatpak-info' EXIT

Xvfb -displayfd 3 -screen 0 1200x900x24 -nolisten tcp 3>"$work/display" >/dev/null 2>&1 &
until [[ -s "$work/display" ]]; do sleep 0.2; done
display=$(cat "$work/display")
export DISPLAY=:$display GSK_RENDERER=cairo GDK_BACKEND=x11 GTK_A11Y=none
# What D-Bus starts has the same display and folders.
dbus-update-activation-environment DISPLAY GSK_RENDERER GDK_BACKEND GTK_A11Y HOME XDG_RUNTIME_DIR XDG_DATA_HOME \
    XDG_CONFIG_HOME XDG_CACHE_HOME

api() { # METHOD PATH [JSON]
    local port token
    port=$(jq -r .port "$a/control.json") token=$(jq -r .token "$a/control.json")
    curl -sS --fail-with-body -X "$1" -H "Authorization: Bearer $token" -H 'Content-Type: application/json' \
        ${3:+-d "$3"} "http://127.0.0.1:$port$2"
}
wait_for() { # SECONDS COMMAND...
    local n=$(($1 * 5)); shift
    until "$@" >/dev/null 2>&1; do
        n=$((n - 1)); [[ $n -gt 0 ]] || return 1
        sleep 0.2
    done
}
visible() { xdotool search --onlyvisible --name '^QuicFiles$' | grep -q .; }
hidden() { ! visible; }
app_runs() { # the image has no pgrep
    local c
    for c in /proc/[0-9]*/cmdline; do
        tr '\0' ' ' <"$c" 2>/dev/null | grep -q "^$bin/quicfiles-gnome" && return 0
    done
    return 1
}
app_ended() { ! app_runs; }
service_runs() { [[ -f $a/control.json ]] && api GET /v1/health; }
service_stopped() { ! service_runs; }
failed=0
expect() { # WHAT COMMAND...: true within 10 seconds
    if wait_for 10 "${@:2}"; then echo "  ok: $1"; else echo "  FAILED: $1"; failed=1; fi
}
start() {
    "$bin/quicfiles-gnome" >>"$work/app.log" 2>&1 &
    expect "the window opens" visible
    wait_for 15 service_runs
    sleep 2 # connected to the service
}
share() {
    api POST /v1/shares "{\"path\":\"$HOME/Documents/report.txt\",\"expires_secs\":3600,\"max_downloads\":1,\"local\":true}" |
        jq -r .id
}
quit() { gapplication action io.descoped.QuicFiles quit; }
show_page() { gapplication action io.descoped.QuicFiles show-page "'links'"; }

echo "A notification clicked after QuicFiles ended: D-Bus starts it and asks for show-page"
show_page
expect "the window opens" visible
expect "the service runs" service_runs
sleep 2
quit
expect "Quit with nothing under way ends QuicFiles" app_ended
expect "and stops the service" service_stopped

echo "The .deb: the window closes while a link runs"
start
id=$(share)
quit
expect "QuicFiles ends" app_ended
expect "the service and the link go on" service_runs
api DELETE "/v1/shares/$id" >/dev/null
api POST /v1/shutdown >/dev/null
wait_for 10 service_stopped

echo "The Flatpak: the window closes while a link runs"
touch /.flatpak-info
start
id=$(share)
quit
expect "the window hides" hidden
sleep 3
expect "QuicFiles stays" app_runs
expect "the service and the link go on" service_runs
gapplication launch io.descoped.QuicFiles
expect "opening QuicFiles shows the window again" visible
xdotool search --onlyvisible --name '^QuicFiles$' | head -1 | xargs -I{} xdotool windowfocus --sync {} key ctrl+w
expect "Ctrl+W hides it again" hidden
show_page
expect "a notification's click shows it again" visible
quit
expect "and it hides" hidden
api DELETE "/v1/shares/$id" >/dev/null
expect "the link ends: QuicFiles ends" app_ended
expect "and stops the service" service_stopped

echo "The Flatpak: Quit from GNOME's Background Apps while a link runs"
start
share >/dev/null
quit
expect "the window hides" hidden
quit
expect "Quit again ends QuicFiles" app_ended
expect "and stops the service properly, which the sandbox would kill" service_stopped

if [[ $failed -ne 0 ]]; then
    echo "--- the app's output"; cat "$work/app.log"
fi
exit $failed
