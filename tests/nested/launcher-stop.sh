#!/bin/sh
set -eu
REPO=$(cd "$(dirname "$0")/../.." && pwd)

skip() {
    echo "SKIP: $*"
    exit 0
}
for tool in sway flock pgrep systemd-run systemctl; do
    command -v "$tool" >/dev/null 2>&1 || skip "$tool is not installed"
done
systemctl --user show-environment >/dev/null 2>&1 ||
    skip "no systemd user manager (needs a logged-in session, not a container)"

TARGET=$(cd "$REPO" && cargo metadata --format-version 1 --no-deps 2>/dev/null |
    sed -n 's/.*"target_directory":"\([^"]*\)".*/\1/p') || true
TARGET=${TARGET:-${CARGO_TARGET_DIR:-$REPO/target}}
VLOCK=$TARGET/debug/vigil-lock
[ -x "$VLOCK" ] || {
    echo "build first: cargo build -p vigil-lock"
    exit 2
}

HOST_RUNTIME=$XDG_RUNTIME_DIR
HOST_BUS=${DBUS_SESSION_BUS_ADDRESS:-unix:path=$HOST_RUNTIME/bus}
UNIT=${VIGIL_LAUNCHER_UNIT:-vigil-launcher-stop-$$}
WORK=$(mktemp -d)
NESTED_RUNTIME=$WORK/run
CFG=$WORK/vigil.toml
: >"$CFG"

host_systemctl() { XDG_RUNTIME_DIR=$HOST_RUNTIME DBUS_SESSION_BUS_ADDRESS=$HOST_BUS systemctl --user "$@"; }
ours() {
    for pid in $(pgrep -x vigil-lock); do
        tr '\0' '\n' 2>/dev/null <"/proc/$pid/cmdline" |
            grep -qF "$WORK/" && echo "$pid"
    done 2>/dev/null
    return 0
}
SWAY_PID=
cleanup() {
    host_systemctl stop "$UNIT.service" 2>/dev/null || true
    for pid in $(ours); do kill -KILL "$pid" 2>/dev/null || true; done
    [ -n "$SWAY_PID" ] && kill "$SWAY_PID" 2>/dev/null || true
    if [ -n "${VIGIL_NESTED_KEEP:-}" ]; then
        echo "workdir kept: $WORK"
    else
        rm -rf "$WORK"
    fi
}
trap cleanup EXIT INT TERM

ulimit -c 0
export DBUS_SYSTEM_BUS_ADDRESS=unix:path=$WORK/no-system-bus
export XDG_RUNTIME_DIR=$NESTED_RUNTIME
mkdir -p "$XDG_RUNTIME_DIR"
chmod 700 "$XDG_RUNTIME_DIR"
export XDG_CONFIG_HOME=$WORK/config XDG_STATE_HOME=$WORK/state XDG_DATA_HOME=$WORK/data
export XDG_CACHE_HOME=$WORK/cache
mkdir -p "$XDG_CONFIG_HOME"
unset WALLPAPER_PATH

export WLR_BACKENDS=headless WLR_LIBINPUT_NO_DEVICES=1 WLR_RENDERER=pixman
sway -c "$REPO/tests/nested/sway.cfg" >"$WORK/sway.log" 2>&1 &
SWAY_PID=$!
i=0
while :; do
    for sock in "$XDG_RUNTIME_DIR"/wayland-*; do
        [ -S "$sock" ] && break 2
    done
    i=$((i + 1))
    [ $i -gt 100 ] && { echo "FAIL: sway socket never appeared"; cat "$WORK/sway.log"; exit 1; }
    sleep 0.1
done
WAYLAND_DISPLAY=$(basename "$sock")
export WAYLAND_DISPLAY
LOCKFILE=$XDG_RUNTIME_DIR/vigil-lock-$WAYLAND_DISPLAY.lock

[ "$XDG_RUNTIME_DIR" != "$HOST_RUNTIME" ] && [ -S "$XDG_RUNTIME_DIR/$WAYLAND_DISPLAY" ] || {
    echo "FAIL: the nested compositor is not the lock target"
    exit 1
}

FAILED=0
bad() {
    echo "FAIL: $*"
    FAILED=1
}
pass() { echo "  ok: $*"; }
locker() { ours | head -n 1; }
cgroup_of() { sed -n 's/^0:://p' "/proc/$1/cgroup"; }
holds_singleton() { ! flock -n "$LOCKFILE" true 2>/dev/null; }
gone() {
    i=0
    while kill -0 "$1" 2>/dev/null; do
        i=$((i + 1))
        [ $i -gt 50 ] && return 1
        sleep 0.1
    done
}
granted() {
    i=0
    while [ ! -e "$1" ]; do
        i=$((i + 1))
        [ $i -gt 300 ] && {
            echo "FAIL: $2: --wait never returned success"
            tail -n 15 "$WORK/lock.log" 2>/dev/null || true
            exit 1
        }
        sleep 0.1
    done
}

echo "L1: the locker outlives the unit that launched it"
cat >"$WORK/launcher" <<EOF
#!/bin/sh
"$VLOCK" --config "$CFG" --wait --no-warn --grace 300 2>"$WORK/lock.log" || exit 1
touch "$WORK/granted-l1"
exec sleep infinity
EOF
chmod +x "$WORK/launcher"
XDG_RUNTIME_DIR=$HOST_RUNTIME DBUS_SESSION_BUS_ADDRESS=$HOST_BUS \
    systemd-run --user --collect --quiet --unit="$UNIT" \
    --setenv=XDG_RUNTIME_DIR="$NESTED_RUNTIME" \
    --setenv=WAYLAND_DISPLAY="$WAYLAND_DISPLAY" \
    --setenv=DBUS_SESSION_BUS_ADDRESS="$HOST_BUS" \
    --setenv=DBUS_SYSTEM_BUS_ADDRESS="$DBUS_SYSTEM_BUS_ADDRESS" \
    --setenv=XDG_CONFIG_HOME="$XDG_CONFIG_HOME" \
    --setenv=XDG_STATE_HOME="$XDG_STATE_HOME" \
    --setenv=XDG_DATA_HOME="$XDG_DATA_HOME" \
    --setenv=XDG_CACHE_HOME="$XDG_CACHE_HOME" \
    -- "$WORK/launcher"
granted "$WORK/granted-l1" L1
L1=$(locker)
[ -n "$L1" ] || { echo "FAIL: L1: no locker is running"; exit 1; }
grep -q "stays in the launcher's cgroup" "$WORK/lock.log" &&
    bad "L1: --wait returned before the user manager moved the locker"
L1_CGROUP=$(cgroup_of "$L1")
echo "  locker cgroup: $L1_CGROUP"
case $L1_CGROUP in
*/"$UNIT.service"*) bad "L1: the locker is inside $UNIT.service" ;;
*) pass "the locker is outside $UNIT.service" ;;
esac
host_systemctl stop "$UNIT.service"
sleep 1
if kill -0 "$L1" 2>/dev/null && holds_singleton; then
    pass "the locker survived the stop of $UNIT.service and still holds the lock"
else
    bad "L1: the stop of $UNIT.service killed the locker, the session is stranded"
fi
kill -KILL "$L1" 2>/dev/null || true
gone "$L1" || { echo "FAIL: L1: the locker ignored SIGKILL"; exit 1; }

echo "L2: with no user manager the lock still comes up"
DBUS_SESSION_BUS_ADDRESS=unix:path=$WORK/no-session-bus \
    timeout 30 "$VLOCK" --config "$CFG" --wait --no-warn --grace 300 2>"$WORK/lock.log" && rc=0 || rc=$?
L2=$(locker)
if [ "$rc" = 0 ] && [ -n "$L2" ] && holds_singleton; then
    pass "--wait returned success and the locker holds the lock"
else
    bad "L2: --wait exited $rc"
    tail -n 15 "$WORK/lock.log" 2>/dev/null || true
fi
grep -q "stays in the launcher's cgroup" "$WORK/lock.log" ||
    bad "L2: the locker did not say that it stays in the launcher's cgroup"

[ "$FAILED" = 0 ] || exit 1
echo "PASS"
