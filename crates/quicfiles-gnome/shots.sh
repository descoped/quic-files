#!/usr/bin/env bash
# Draws the GNOME app's pages to PNGs, light and dark, wide and narrow, against real services with sample
# data only: `just gnome-shots`. Runs in the image of crates/quicfiles-gnome/Containerfile, under a virtual
# display, with every folder in a throwaway one (never the real home). A second service plays the other
# person: it joins an invite and receives with a transfer key, so the code cards show.
#
#   shots.sh OUT_DIR     (the programs are taken from $CARGO_TARGET_DIR/debug, else target/debug)
set -euo pipefail
[[ -n "${DBUS_SESSION_BUS_ADDRESS:-}" ]] || exec dbus-run-session -- "$0" "$@"

out=$(realpath -m "${1:-shots}")
bin=$(realpath "${CARGO_TARGET_DIR:-target}/debug")
mkdir -p "$out"
work=$(mktemp -d)
export HOME=$work/home XDG_RUNTIME_DIR=$work/run
export XDG_DATA_HOME=$HOME/.local/share XDG_CONFIG_HOME=$HOME/.config XDG_CACHE_HOME=$HOME/.cache
mkdir -p "$HOME/Documents" "$HOME/Downloads" "$work/received" "$XDG_RUNTIME_DIR" && chmod 700 "$XDG_RUNTIME_DIR"
unset QUICFILES_HOME
a=$XDG_DATA_HOME/quicfiles  # the app's service
b=$work/other               # the other person's

# A free display: Xvfb writes its number once it is ready.
Xvfb -displayfd 3 -screen 0 1400x2000x24 -nolisten tcp 3>"$work/display" >/dev/null 2>&1 &
until [[ -s "$work/display" ]]; do sleep 0.2; done
export DISPLAY=:$(cat "$work/display") GSK_RENDERER=cairo GDK_BACKEND=x11 GTK_A11Y=none

api() { # HOME METHOD PATH [JSON]
    local port token
    port=$(jq -r .port "$1/control.json") token=$(jq -r .token "$1/control.json")
    curl -sS --fail-with-body -X "$2" -H "Authorization: Bearer $token" -H 'Content-Type: application/json' \
        ${4:+-d "$4"} "http://127.0.0.1:$port$3"
}
wait_for() { # SECONDS COMMAND...
    local n=$(($1 * 5)); shift
    until "$@" >/dev/null 2>&1; do
        n=$((n - 1)); [[ $n -gt 0 ]] || { echo "timed out: $*" >&2; return 1; }
        sleep 0.2
    done
}
state_of() { # HOME KIND ID -> the state of a transfer or pairing
    api "$1" GET "/v1/$2" | jq -r --arg id "$3" '.[] | select(.id == $id) | .state'
}
is() { # HOME KIND ID STATE: whether it is in that state now
    [[ "$(state_of "$1" "$2" "$3")" = "$4" ]]
}
finished() { # HOME KIND ID: done, or no longer listed (the service lists only what runs)
    local now; now=$(state_of "$1" "$2" "$3"); [[ -z "$now" ]] || [[ "$now" = done ]]
}
contacts() { [[ "$(api "$a" GET /v1/contacts | jq length)" = "$1" ]]; }
window() { xdotool search --sync --name '^QuicFiles$' | head -1; }
app() { # ARGS...: start the app, wait for its window
    env "$@" "$bin/quicfiles-gnome" >>"$work/app.log" 2>&1 &
    wid=$(window)
    xdotool windowsize "$wid" 1000 720
    sleep 2
}
click() { xdotool mousemove --window "$wid" "$1" "$2" click 1; sleep 0.8; } # X Y in the window
page() { gapplication action io.descoped.QuicFiles show-page "'$1'"; sleep 0.8; }
shot() { # NAME
    local geometry
    sleep 0.6
    geometry=$(xdotool getwindowgeometry --shell "$wid" | awk -F= '/WIDTH|HEIGHT/ {print $2}' | paste -sd x)
    import -window root -crop "$geometry+0+0" "$out/$1.png"
    echo "  $out/$1.png"
}
# A dialog is closed, and its animation over before the window is resized: libadwaita 1.8.8 crashed when
# the window was resized within the closing animation (in adw_breakpoint_bin_size_allocate).
close_dialog() { xdotool key Escape; sleep 1; }
back() { xdotool windowfocus --sync "$wid" key alt+Left; sleep 0.8; }
pages() { # SUFFIX
    for p in send receive transfers contacts links; do page $p; shot "$p-$1"; done
    page contacts; window_action contact-rename "('$(api "$a" GET /v1/contacts | jq -r '.[0].id')', 'Laptop')"
    shot "contacts-rename-$1"; close_dialog
    xdotool windowfocus --sync "$wid" key ctrl+comma; shot "preferences-$1"; close_dialog
    gapplication action io.descoped.QuicFiles about; shot "about-$1"; close_dialog
}
window_action() { # ACTION TARGET (a GVariant): runs win.ACTION, as a button in the window does
    gdbus call --session --dest io.descoped.QuicFiles --object-path /io/descoped/QuicFiles/window/1 \
        --method org.gtk.Actions.Activate "$1" "[<$2>]" '{}' >/dev/null
}
tall() { # SUFFIX WIDTH ONLY_PEOPLE_Y ENDED_Y ACTIVITY_Y: the window high enough for a whole page
    local name=$1 right=$(($2 - ($2 > 600 ? 140 : 40)))
    xdotool windowsize "$wid" "$2" 1900
    sleep 1
    # A folder to choose files of: the one of the link that ended.
    window_action share-again "'$(jq -r .id <<<"$ended")'"
    sleep 0.8
    # Its first folder opened, the second file left out.
    click $(($2 > 600 ? 361 : 35)) 383; click $right 479
    click $right "$3"; xdotool key ctrl+a type 'name@example.com, example.org'
    shot "send-tall-$name"
    click $right "$3" # off again, for the next time
    # The link that ended and the activity of the last one running, opened from the bottom up.
    page links; click $right "$4"; click $right "$5"
    shot "links-tall-$name"
}
narrow() { # SUFFIX PAGE...: the window 400 wide, these pages and the sidebar
    local suffix=$1; shift
    xdotool windowsize "$wid" 400 760
    sleep 1
    for p in "$@"; do page "$p"; shot "$p-narrow-$suffix"; done
    back; shot "sidebar-narrow-$suffix"
}

# Sample files.
head -c 2400000 /dev/urandom >"$HOME/Documents/report.pdf"
mkdir -p "$HOME/Documents/Holiday"
for i in 1 2 3; do head -c $((900000 * i)) /dev/urandom >"$HOME/Documents/Holiday/photo-$i.jpg"; done
mkdir "$HOME/Documents/Holiday/Beach" && mv "$HOME/Documents/Holiday/photo-1.jpg" "$HOME/Documents/Holiday/Beach/"
echo "Meeting notes" >"$HOME/Documents/notes.txt"

echo "Light, wide:"
app
wait_for 15 api "$a" GET /v1/health
QUICFILES_HOME=$b "$bin/quicfilesd" >>"$work/other.log" 2>&1 &
wait_for 15 api "$b" GET /v1/health
me=$(api "$a" GET /v1/me | jq -c '.name = "Workstation"')
api "$a" PUT /v1/me "$me" >/dev/null
me=$(api "$b" GET /v1/me | jq -c --arg d "$work/received" '.name = "Laptop" | .receive_dir = $d')
api "$b" PUT /v1/me "$me" >/dev/null

# Links: one for curl on this network, one on this computer only.
api "$a" POST /v1/shares "{\"path\":\"$HOME/Documents/report.pdf\",\"expires_secs\":86400,\"max_downloads\":3,\"network\":true}" >/dev/null
sleep 1.1 # links are listed by the second they were made in
api "$a" POST /v1/shares "{\"path\":\"$HOME/Documents/notes.txt\",\"expires_secs\":3600,\"max_downloads\":1,\"local\":true}" >/dev/null

# What happens to a link: a download with its curl command, and one more allowed. One that ended.
link=$(api "$a" GET /v1/shares | jq -c '.[] | select(.curl != null)')
(cd "$work/received" && bash -c "$(jq -r .curl <<<"$link")" >/dev/null 2>&1) || echo "  the curl command failed" >&2
api "$a" PATCH "/v1/shares/$(jq -r .id <<<"$link")" '{"add_downloads":1,"extend_secs":0}' >/dev/null
ended=$(api "$a" POST /v1/shares "{\"path\":\"$HOME/Documents/Holiday\",\"expires_secs\":3600,\"max_downloads\":1,\"local\":true}")
sleep 1
api "$a" DELETE "/v1/shares/$(jq -r .id <<<"$ended")"

# A contact: the other person joins an invite, and the code waits to be compared.
pairing=$(api "$a" POST /v1/pairings/invite '{}')
invite=$(jq -r .invite <<<"$pairing") pid=$(jq -r .id <<<"$pairing")
api "$b" POST /v1/pairings/join "{\"invite\":\"$invite\"}" >/dev/null
wait_for 30 is "$a" pairings "$pid" confirm_code
page contacts; shot contacts-code-light
api "$a" POST "/v1/pairings/$pid/answer" '{"accept":true}'
wait_for 30 contacts 1

# A transfer that finished, then one waiting for its transfer key, then one with the code to compare.
send_one() { api "$a" POST /v1/transfers/send "{\"path\":\"$1\"}"; }
receive_one() { # TRANSFER_KEY -> the other side's transfer id
    api "$b" POST /v1/transfers/receive "{\"transfer_key\":\"$1\",\"dest\":\"$work/received\"}" | jq -r .id
}
t=$(send_one "$HOME/Documents/Holiday")
r=$(receive_one "$(jq -r .transfer_key <<<"$t")")
wait_for 30 is "$a" transfers "$(jq -r .id <<<"$t")" confirm_code
api "$a" POST "/v1/transfers/$(jq -r .id <<<"$t")/answer" '{"accept":true}'
wait_for 30 is "$b" transfers "$r" offered
api "$b" POST "/v1/transfers/$r/answer" '{"accept":true}'
wait_for 60 finished "$a" transfers "$(jq -r .id <<<"$t")"
send_one "$HOME/Documents/report.pdf" >/dev/null
page transfers; shot transfers-key-light
t=$(send_one "$HOME/Documents/notes.txt")
receive_one "$(jq -r .transfer_key <<<"$t")" >/dev/null
wait_for 30 is "$a" transfers "$(jq -r .id <<<"$t")" confirm_code
pages light
tall light 1000 1031 1182 1058

echo "Narrow (400 wide), light:"
narrow light send receive transfers contacts links
tall narrow-light 400 1071 1330 1207

echo "Closing with links running leaves the service running:"
xdotool windowfocus --sync "$wid" key ctrl+q
sleep 2
api "$a" GET /v1/health >/dev/null && echo "  the service runs on"

echo "Dark, wide:"
app ADW_DEBUG_COLOR_SCHEME=prefer-dark
pages dark
tall dark 1000 1031 1182 1058
echo "Narrow, dark:"
narrow dark send transfers links

echo "Closing with nothing running stops the service:"
for id in $(api "$a" GET /v1/shares | jq -r '.[].id'); do api "$a" DELETE "/v1/shares/$id"; done
for id in $(api "$a" GET /v1/transfers | jq -r '.[] | select(.state != "done" and .state != "failed" and .state != "cancelled") | .id'); do
    api "$a" DELETE "/v1/transfers/$id"
done
sleep 1
xdotool windowfocus --sync "$wid" key ctrl+q
sleep 4
if api "$a" GET /v1/health >/dev/null 2>&1; then echo "  the service still runs" >&2; exit 1; fi
echo "  the service stopped"
api "$b" POST /v1/shutdown >/dev/null || true
