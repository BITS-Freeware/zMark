#!/bin/sh
# Prepares the iOS simulator the Swift tests run on, the newest available
# iPhone, and prints its identifier (decision 0062):
#
#   sh scripts/ios-simulator.sh boot     starts it and returns at once
#   sh scripts/ios-simulator.sh settle   starts it if needed and waits until
#                                        it is quiet
#
# A simulator that starts for the first time, as every one on a CI runner
# does, reports that it has booted and then goes on for about ten minutes:
# it renders every widget, indexes, and fills its caches, with hundreds of
# processes waiting for the same few cores. WebKit's helper processes wait
# among them, so a test that starts then can time out before its page
# loads. check.sh boots the simulator before it builds the XCFramework, so
# some of this work passes meanwhile, and then waits for what is left.
set -eu

simulator=$(xcrun simctl list devices available --json | "${PYTHON:-python3}" -c '
import json, re, sys
runtimes = json.load(sys.stdin)["devices"]
def version(runtime):
    # com.apple.CoreSimulator.SimRuntime.iOS-26-5 -> (26, 5)
    found = re.search(r"iOS-([0-9-]+)$", runtime)
    return tuple(int(part) for part in found.group(1).split("-")) if found else ()
phones = [
    (version(runtime), device["udid"])
    for runtime, devices in runtimes.items()
    if "iOS" in runtime
    for device in devices
    if device["name"].startswith("iPhone")
]
print(max(phones)[1] if phones else "")
')
[ -n "$simulator" ] || {
    echo 'no iOS simulator with an iPhone is available; add an iOS runtime in Xcode' >&2
    exit 1
}

case "${1:-}" in
boot)
    # Booting one that is already booted is an error to simctl.
    xcrun simctl boot "$simulator" 2>/dev/null || true
    ;;
settle)
    xcrun simctl bootstatus "$simulator" -b >/dev/null
    # Quiet is at most four waiting processes for each core over the last
    # minute; the first start keeps over a hundred waiting. A machine that
    # never gets there still runs the tests.
    cores=$(sysctl -n hw.ncpu)
    waited=0
    while load=$(sysctl -n vm.loadavg | awk '{ print int($2) }') &&
        [ "$load" -gt $((4 * cores)) ]; do
        if [ "$waited" -ge 900 ]; then
            echo "the simulator is still busy after fifteen minutes (load $load)" >&2
            break
        fi
        sleep 10
        waited=$((waited + 10))
    done
    echo "waited $waited seconds for the simulator to settle" >&2
    ;;
*)
    echo 'usage: sh scripts/ios-simulator.sh boot|settle' >&2
    exit 2
    ;;
esac
echo "$simulator"
