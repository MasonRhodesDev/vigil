#!/bin/sh
set -eu

cd -- "$(dirname -- "$0")/../.."

card=
for dir in /sys/class/drm/card[0-9]*; do
    if { readlink -f "$dir/device"; readlink "$dir/device/driver"; } 2>/dev/null | grep -q vkms; then
        card=/dev/dri/$(basename "$dir")
        break
    fi
done
[ -n "$card" ] || { echo "no vkms card: run modprobe vkms first" >&2; exit 1; }

failed=
for example in gl_smoke gl_scanout gl_modeset gl_large_text gl_frames gl_shared_scene; do
    echo "=== $example on $card"
    if VIGIL_GL_NODE=$card VIGIL_GL_HOLD_MS=0 timeout 60 "./target/debug/examples/$example"; then
        echo "=== $example: ok"
    else
        echo "=== $example: FAILED"
        failed="$failed $example"
    fi
done
[ -z "$failed" ] || { echo "failed:$failed" >&2; exit 1; }
