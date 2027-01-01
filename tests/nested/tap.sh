focus_is_on() {
    surface=$(grep -a 'wl_keyboard[#@][0-9]*\.\(enter\|leave\)[,(]' "$2" | tail -n 1 |
        sed -n 's/.*\.enter[,( ]*[0-9]*, \(wl_surface[#@][0-9]*\),.*/\1/p')
    [ -n "$surface" ] && grep -aq -- "-> .*\.$1(.*$surface," "$2"
}

await_focus() {
    i=0
    while ! focus_is_on "$1" "$2"; do
        i=$((i + 1))
        [ $i -gt 300 ] && return 1
        sleep 0.1
    done
}

tap_when_focused() {
    { await_focus "$1" "$2" && printf x; } | WAYLAND_DEBUG=1 wtype - 2>"$3"
    grep -aq 'zwp_virtual_keyboard_v1.*\.key(' "$3"
}
