#!/bin/sh
set -eu

root=$(CDPATH='' cd -- "$(dirname -- "$0")/.." && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

cargo build --quiet --manifest-path "$root/Cargo.toml" -p vigil-sim

for path in "$root"/tests/fixtures/sim/*.toml; do
    printf '%s\0%s\0' "$path" first "$path" second
done | xargs -0 -n 2 -P 4 sh -euc '
    cargo run --quiet --manifest-path "$0/Cargo.toml" -p vigil-sim -- \
        scenario "$2" >"$1/$(basename "$2" .toml).$3.json"
' "$root" "$work"

expect() {
    if ! jq -e "$2" "$work/$1.first.json" >/dev/null; then
        printf 'vigil-sim scenario %s does not satisfy: %s\n' "$1" "$2" >&2
        jq . "$work/$1.first.json" >&2
        exit 1
    fi
}

for path in "$root"/tests/fixtures/sim/*.toml; do
    fixture=$(basename "$path" .toml)
    cmp "$work/$fixture.first.json" "$work/$fixture.second.json"
    expect "$fixture" '.frame_hash | length == 16'
    expect "$fixture" '[.outputs[] | select(.focused)] | length == 1'
    expect "$fixture" '[.outputs[] | select(.origin)] | length == 1'
done

expect warning-commit '.mode == "Lock" and .warning_phase == null'
expect warning-cancel '.mode == "Login"'
expect warning-hotplug '.mode == "Login"'
expect tint-only '.mode == "Warning" and .warning_phase == "prelock"'

shape='[.outputs[] | [.connector, .position, .panel_size, .scene_size, .scale, .transform]]'
expect preset-laptop-only "$shape"' == [
    ["eDP-1", [0, 0], [1280, 800], [1280, 800], 1, 0]]'
expect preset-dual-landscape "$shape"' == [
    ["DP-1", [0, 0], [1920, 1080], [1920, 1080], 1, 0],
    ["DP-2", [1920, 0], [1920, 1080], [1920, 1080], 1, 0]]'
expect preset-portrait-landscape "$shape"' == [
    ["DP-1", [0, 0], [1920, 1080], [1080, 1920], 1, 1],
    ["DP-2", [1080, 0], [1920, 1080], [1920, 1080], 1, 0]]'
expect preset-fractional "$shape"' == [
    ["eDP-1", [0, 0], [2560, 1600], [2560, 1600], 1.5, 0],
    ["DP-1", [1707, 0], [1920, 1080], [1920, 1080], 1, 0]]'
expect preset-hotplug "$shape"' == [
    ["eDP-1", [0, 0], [1280, 800], [1280, 800], 1, 0],
    ["DP-1", [1280, 0], [1920, 1080], [1920, 1080], 1, 0]]'

plugged='[.outputs[].connector] == ["DP-1", "DP-2", "HDMI-A-1"]'
unplugged='[.outputs[].connector] == ["DP-1"]'
one_panel='.warning_phase == null and [.outputs[] | select(.panel_visible)] == [.outputs[] | select(.focused)]'
changed='(.trace | map(startswith("output: ")) | index(true))'
locked='(.trace | index("state: Lock"))'

for moment in frost hold wallpaper; do
    expect "$moment-plug" ".mode == \"Login\" and $locked == null and $plugged and $one_panel"
    expect "$moment-unplug" ".mode == \"Login\" and $locked == null and $unplugged and $one_panel"
done
for moment in committing locked; do
    if [ "$moment" = committing ]; then order='<'; else order='>'; fi
    expect "$moment-plug" ".mode == \"Lock\" and $changed $order $locked and $plugged and $one_panel"
    expect "$moment-unplug" ".mode == \"Lock\" and $changed $order $locked and $unplugged and $one_panel"
done

said() {
    printf '(.trace | index("login: %s"))' "$1"
}
signed_in='([.trace[] | select(startswith("login: signed in"))] | length == 1)'
never_in='([.trace[] | select(startswith("login: signed in"))] | length == 0)'

expect login-signs-in "$signed_in and $(said 'signed in, session Hyprland, automatic false') != null"
expect login-retry "$signed_in and ([.trace[] | select(. == \"login: auth open user=alice\")] | length == 2)"
expect login-refused "$never_in and .login.error == \"Incorrect password\" and .login.user == \"alice\""
expect login-questions "$signed_in and .login.user == \"bob\""
expect login-withheld "$never_in and .login.prompt == \"Security key PIN: \" and .login.secret"
expect login-manual "$never_in and .login.error == \"Incorrect password\""
expect login-manual 'tostring | contains("mallory") | not'
expect login-switch "$never_in and .login.user == \"alice\" and $(said 'auth close user=bob unanswered') != null"
expect login-cancel "$never_in and .login.user == null and .login.prompt == \"Username\""
expect login-session "$signed_in and .login.session == \"Test session\""
expect login-session-refused "$never_in and .login.error == \"This session could not be started\""
expect login-power "$never_in and $(said 'power Reboot, simulated') < $(said 'power Poweroff, simulated')"
expect login-lost "$never_in and $(said 'failed: greetd closed the connection') != null"
expect login-name "$signed_in and $(said '[t+250ms] auth: start_session accepted') != null"
expect login-fixed "$never_in and .login.user == \"alice\""
expect login-paused "$never_in and (.login.error | startswith(\"Recent sessions ended\"))"
expect login-paused-continues "$signed_in and .login.user == \"alice\""
expect login-unasked "$signed_in and $(said 'signed in, session Hyprland, automatic true') != null"
expect login-hotplug "$never_in and .login.error == \"Incorrect password\" and ([.outputs[].connector] == [\"DP-2\", \"HDMI-A-1\"])"

echo "vigil-sim scenarios are deterministic and hold on every output"
