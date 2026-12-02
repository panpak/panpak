# SPDX-License-Identifier: MIT OR Apache-2.0
"""Check of the time to the window of the app harness against a known delay. In the harness's headless Sway, `sh -c 'sleep D; exec foot'` is started with
D = 0.100, 0.120 and 0.140 s, 10 times each, and the time to its first window is taken in two ways, alternated: from Sway's window events (what the
harness uses, `display.WindowEvents`) and by the old looks at the window list (`swaymsg -t get_tree`, then 50 ms). The events must follow the delay: the
medians of two delays 20 ms apart must differ by 20 ms, within 8 ms. The looks are printed for comparison (they move in steps of about 53 ms).
Needs `sway` 1.9 or newer and `foot`; no network, no panpak. foot runs with an empty home of its own and no session bus. Exit status 0 when the events follow the delay, 1 when not (or a window came without an event), 2 when a tool or the events are missing.
Run: python3 tests/apps/check_window_timing.py [--json OUT]"""
import argparse
import json
import os
import shutil
import signal
import statistics
import subprocess
import sys
import tempfile
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import display  # noqa: E402

DELAYS = (0.100, 0.120, 0.140)
ROUNDS = 10
STEP_TOLERANCE = 0.008


def isolated_env(disp, home):
    """foot's environment: an empty home of its own (no foot.ini of the person), no session bus, the harness's Sway."""
    env = {"PATH": os.environ.get("PATH", "/usr/bin:/bin"), "HOME": home, "XDG_CONFIG_HOME": f"{home}/.config", "XDG_CACHE_HOME": f"{home}/.cache",
           "XDG_DATA_HOME": f"{home}/.local/share", "LC_ALL": "C.UTF-8", "DBUS_SESSION_BUS_ADDRESS": "unix:path=/nonexistent/panpak-test-no-bus"}
    return {**env, **disp.env()}


def one(disp, env, delay, method):
    """One start of foot after `delay`: the seconds to its window by `method` ("event" or "poll"), and whether an event of Sway gave it (always False for
    "poll"). Raises RuntimeError when Sway gives no window events."""
    base = set(disp.windows())
    ev = disp.window_events() if method == "event" else None
    t0 = time.monotonic()
    p = subprocess.Popen(["sh", "-c", f"sleep {delay}; exec foot"], env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, start_new_session=True)
    found, by_event = None, False
    try:
        while found is None and time.monotonic() - t0 < 10:
            mark = ev.mark() if ev else None
            new = [w for w in disp.windows() if w not in base]
            seen = time.monotonic()
            if new:
                at = ev.time_of(new[0], until=seen) if ev else None
                by_event = at is not None
                found = (at or seen) - t0
            elif ev:
                ev.wait(0.05, since=mark)
            else:
                time.sleep(0.05)
    finally:
        if ev:
            ev.close()
        try:
            os.killpg(p.pid, signal.SIGTERM)
        except OSError:
            pass
        p.wait(timeout=10)
        for _ in range(100):
            if not set(disp.windows()) - base:
                break
            time.sleep(0.05)
    return found, by_event


def main(argv):
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--json", help="write every time to this file")
    args = ap.parse_args(argv)
    for tool in ("sway", "swaymsg", "foot"):
        if not shutil.which(tool):
            print(f"missing: {tool}", file=sys.stderr)
            return 2
    disp = display.WaylandDisplay()
    home = tempfile.TemporaryDirectory(prefix="panpak-window-timing-")
    env = isolated_env(disp, home.name)
    times = {m: {d: [] for d in DELAYS} for m in ("event", "poll")}
    try:
        for _ in range(ROUNDS):
            for d in DELAYS:
                for m in ("event", "poll"):
                    try:
                        t, by_event = one(disp, env, d, m)
                    except RuntimeError as e:
                        print(e, file=sys.stderr)
                        return 2
                    if m == "event" and t is not None and not by_event:
                        print(f"a window of foot had no event of Sway before the look that found it ({d} s): the event times are not checked", file=sys.stderr)
                        return 1
                    if t is None:
                        print(f"no window of foot ({m}, {d} s)", file=sys.stderr)
                        return 1
                    times[m][d].append(t)
    finally:
        disp.close()
        home.cleanup()
    med = {m: {d: statistics.median(v) for d, v in times[m].items()} for m in times}
    for m in ("event", "poll"):
        for d in DELAYS:
            v = sorted(times[m][d])
            print(f"{m:5} delay {d:.3f} s: median {med[m][d]:.4f} min {v[0]:.4f} max {v[-1]:.4f}")
    steps = [med["event"][b] - med["event"][a] for a, b in zip(DELAYS, DELAYS[1:])]
    ok = all(abs(s - (b - a)) <= STEP_TOLERANCE for s, (a, b) in zip(steps, zip(DELAYS, DELAYS[1:])))
    print(f"events, the steps between the delays: {', '.join(f'{s * 1000:.1f} ms' for s in steps)} (expected 20 ms each, within {STEP_TOLERANCE * 1000:.0f}):"
          f" {'follow the delay' if ok else 'DO NOT follow the delay'}")
    if args.json:
        Path(args.json).write_text(json.dumps({m: {str(d): v for d, v in times[m].items()} for m in times}, indent=1))
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
