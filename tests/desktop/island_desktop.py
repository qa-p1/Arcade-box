#!/usr/bin/env python3
"""Tier 1 (headless Hyprland, Link's desktop harness) for Arcade Box's Island.

    island_desktop.py <AppImage>

In a private profile: the Island's identity (ARCADE_APP.md ID-1), the shortcut opening and closing it with a press and
release, the Island staying open when the pointer moves into another window (fleet popup rule), and the audit's
compositor findings (docs/v1/audit/box-real.md): BR-1 a lost release wedging the shortcut and BR-2 the invisible part of
the Island taking clicks (both fixed). A check named "KNOWN BUG <id>" must find the bug
(XFAIL) until the fix lands, then it reports XPASS and fails the run until the marker is removed (docs/v1/DECISIONS.md
D3). Exit 0 when every check is as expected, 1 otherwise.
"""
import json
import os
import shutil
import sqlite3
import subprocess
import sys
import tempfile
import time
from pathlib import Path

sys.path.insert(0, ".arcade-link/tools/desktop")
from arcade_desktop import Desktop  # noqa: E402

CLASS, TITLE, SHORTCUT = "dev.arcade.Box", "Arcade Box", "arcade-box-toggle"
d = Desktop()
home = tempfile.mkdtemp(prefix="box-desktop-")
downloads = Path(home, "Downloads")
downloads.mkdir()
app = str(downloads / "Arcade-Box.AppImage")
shutil.copy2(sys.argv[1], app)
os.chmod(app, 0o755)
env = {**os.environ, "HOME": home, "XDG_CONFIG_HOME": f"{home}/.config", "XDG_DATA_HOME": f"{home}/.local/share",
       "XDG_CACHE_HOME": f"{home}/.cache", "ARCADE_HOME": f"{home}/arcade-link"}
log = open(d.artifact("box.log"), "wb")
results = []


def run(*args, timeout=60):
    return subprocess.run([app, *args], env=env, stdout=log, stderr=subprocess.STDOUT, timeout=timeout)


def stopped(timeout=30):
    """Whether Box reports itself not running within `timeout`. The launcher hands over to its unpacked copy and
    exits at once (U1, D14), so the resident is followed through --status rather than the launched process."""
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        status = subprocess.run([app, "--status"], env=env, capture_output=True, text=True, timeout=15)
        try:
            if not json.loads(status.stdout.strip().splitlines()[-1]).get("running"):
                return True
        except (IndexError, ValueError):
            pass
        time.sleep(0.2)
    return False


def dump_logs():
    """Box's own log (it reports each step from the portal's Activated to the Island's WebView) and the portal's."""
    log.flush()
    for name in ("box.log", "portal.log"):
        path = d.artifact(name)
        text = path.read_text(errors="replace") if path.exists() else "(missing)\n"
        print(f"--- {name}\n{text}", flush=True)


def fail(message):
    d.screenshot("failed")
    dump_logs()
    print(f"FAILED: {message}")
    sys.exit(1)


def registrations():
    """How many times a Box wrote that its shortcut is registered. The portal stand-in's Bound() cannot tell this
    Box from an earlier one: it keeps the session of a Box that has quit, and a press then reaches only that."""
    return d.artifact("box.log").read_bytes().count(b"Arcade Box shortcut status: state=registered")


def check(name, ok, detail=""):
    """Record one check; a KNOWN BUG check passes when it fails."""
    if name.startswith("KNOWN BUG"):
        status = "XFAIL" if not ok else "XPASS"
    else:
        status = "PASS" if ok else "FAIL"
    if status in ("FAIL", "XFAIL"):
        d.screenshot(name.split(":")[0].replace(" ", "-").lower())
    results.append((status, name, detail))
    print(f"{status} {name}{': ' + detail if detail else ''}", flush=True)
    return ok


def island():
    return d.find_window(CLASS, TITLE)


def island_shown(timeout=5):
    try:
        return d.wait(lambda: (w := island()) and w.get("mapped", True) and not w.get("hidden") and w, timeout, "Island shown")
    except AssertionError:
        return None


def island_hidden(timeout=3):
    try:
        d.wait(lambda: not ((w := island()) and w.get("mapped", True) and not w.get("hidden")), timeout, "Island hidden")
        return True
    except AssertionError:
        return False


def type_text(address, text):
    for char in text:
        d.send_shortcut(address, "", "space" if char == " " else char)
        time.sleep(0.03)


def press(hold=0.08):
    d.global_shortcut(SHORTCUT, hold=hold)


installed = run("--install", "--silent", "--no-launch", timeout=120)
if installed.returncode != 0:
    fail(f"--install --silent exited {installed.returncode}")
copies = [p for p in Path(home).rglob("Arcade-Box*.AppImage") if downloads not in p.parents]
if len(copies) != 1:
    fail(f"installed copies: {copies}")
app = str(copies[0])

# The first-run welcome replaces the search until it is finished; finish it in the profile's own database, as the
# "Skip" button would, so the checks below start from the search.
resident = subprocess.Popen([app, "--background"], env=env, stdout=log, stderr=subprocess.STDOUT)
try:
    d.wait(lambda: SHORTCUT in d.bound_shortcuts(), 30, "the Island shortcut to be bound")
except AssertionError:
    fail(f"the shortcut was never bound: {d.bound_shortcuts()}")
run("--quit")
if not stopped():
    fail("--quit did not stop the first Box")
# ARCADE_HOME is the isolated profile root: Box's data folder is arcade/box under its .local/share (Link paths).
data = Path(env["ARCADE_HOME"], ".local/share/arcade/box")
databases = [p for p in data.rglob("*") if p.suffix in (".db", ".sqlite", ".sqlite3")]
if not databases:
    found = sorted(str(p.relative_to(home)) for p in Path(home).rglob("*") if p.is_file() and "Downloads" not in p.parts)
    fail(f"no Box database in {data} after the first start; files in the profile: {found[:40]}")
with sqlite3.connect(databases[0]) as db:
    db.execute("INSERT OR REPLACE INTO settings (key, value) VALUES ('onboarding_complete', 'true')")

other = subprocess.Popen(["foot", "--app-id", "box-test-other", "--title", "Other window", "sh", "-c", "sleep 600"],
                         stdout=log, stderr=subprocess.STDOUT)
d.wait_window("box-test-other", timeout=15)
# Wait for this Box's own registration: the first Box's session is still in the stand-in, so "bound" is already
# true, and a press sent before this Box listens goes only to the session of the Box that quit.
registered_before = registrations()
resident = subprocess.Popen([app, "--background"], env=env, stdout=log, stderr=subprocess.STDOUT)
try:
    d.wait(lambda: registrations() > registered_before and SHORTCUT in d.bound_shortcuts(), 30,
           "the restarted Box to register the Island shortcut")
except AssertionError:
    other.kill()
    resident.kill()
    fail("the restarted Box never registered its shortcut")

try:
    # The shortcut opens the Island and, pressed again, closes it.
    # The first press creates the Island's WebView, which shows only once its page reports ready (show_island's
    # pending_show); with software rendering on a CI runner that first load takes seconds, so allow it 30.
    started = time.monotonic()
    press()
    shown = island_shown(30)
    check("The shortcut opens the Island", bool(shown), f"first show after {time.monotonic() - started:.1f} s")
    if not shown:
        clients = subprocess.run(["hyprctl", "clients"], capture_output=True, text=True).stdout
        webkit = subprocess.run(["pgrep", "-af", "WebKit|arcade|Arcade"], capture_output=True, text=True).stdout
        print(f"--- hyprctl clients\n{clients}--- processes\n{webkit}", flush=True)  # fail() adds box.log, portal.log
        fail("the Island never opened; nothing else can be checked")
    check("The Island is dev.arcade.Box, titled Arcade Box (ID-1)", shown.get("class") == CLASS, shown.get("class", ""))
    check("The Island floats", bool(shown.get("floating")))

    # Fleet popup rule: moving the pointer into another window does not close it.
    other_window = d.find_window("box-test-other")
    d.pointer_move(*d.center_of(other_window))
    time.sleep(1.5)
    check("The Island stays open when the pointer moves into another window", bool(island_shown(1)))

    # BR-2: the 740×740 canvas below the search card is invisible and must let clicks through. Hyprland hit-tests
    # floating windows by their box, so the window must shrink to the card (after its 360 ms shrink delay).
    time.sleep(0.8)
    shown = island()
    x, y = shown["at"]
    width, height = shown["size"]
    check("The Island's window fits its search card (BR-2)", height < 400, f"window is {width}×{height}")
    d.pointer_move(x + width // 2, y + 680)
    d.click()
    time.sleep(0.5)
    active = d.hyprctl("-j", "activewindow")
    check("A click below the search card reaches the window underneath (BR-2)", "box-test-other" in active,
          "the Island took it" if "box-test-other" not in active else "")

    # The fitted window keeps its size while open and across reopenings: the card's room comes from the full
    # canvas, never from the fitted viewport, or every fit shrank it further, down to nothing (owner, 2026-11-29).
    fitted = island()["size"][1]
    time.sleep(3)
    later = island()["size"][1]
    check("The fitted Island keeps its height while open", abs(later - fitted) <= 2, f"{fitted} px, then {later} px")
    heights = []
    for _ in range(3):
        press()
        island_hidden()
        press()
        if island_shown(10):
            time.sleep(1.2)
            heights.append(island()["size"][1])
    check("The Island has the same height each time it reopens", len(heights) == 3 and all(abs(h - fitted) <= 2 for h in heights),
          f"first {fitted} px, reopened {heights}")

    press()
    check("The shortcut closes the Island again", island_hidden())

    # BR-1: a press whose release never arrives must not wedge the shortcut.
    portal = d._portal()
    portal.Press(SHORTCUT)
    lost = island_shown()
    if lost:
        d.escape(lost["address"])
        island_hidden()
    time.sleep(1.5)
    press()
    reopened = island_shown(3)
    check("The shortcut still works after a lost release", bool(reopened))
    portal.Release(SHORTCUT)
    if not reopened:
        press()
        reopened = island_shown()
    if not reopened:
        fail("the Island would not open for the Escape checks")

    # BR-0: Escape in a tool goes back to the search; it never closes the Island.
    # Two passing locks first, so the known-bug check cannot pass for the wrong reason: typed text reaches the
    # Island (Escape clears it and the Island stays open; an empty search would close), and Return keeps it open.
    address = reopened["address"]
    d.focus(address)
    type_text(address, "calculator")
    time.sleep(0.8)
    d.escape(address)
    time.sleep(0.8)
    if not check("Escape clears the typed search and keeps the Island open", bool(island_shown(1))):
        fail("typing does not reach the Island, so BR-0 cannot be checked")
    type_text(address, "calculator")
    time.sleep(0.8)
    d.send_shortcut(address, "", "Return")
    time.sleep(0.8)
    if not check("Return opens the highlighted tool and keeps the Island open", bool(island_shown(1))):
        fail("Return closed the Island, so BR-0 cannot be checked")
    d.escape(address)
    time.sleep(0.8)
    check("Escape in a tool keeps the Island open", bool(island_shown(1)))
    if island_shown(1):
        d.escape(address)  # clears the search
        time.sleep(0.4)
        d.escape(address)  # closes the empty search
        check("Escape in the empty search closes the Island", island_hidden())

    quit_status = run("--quit")
    check("--quit stops Box", quit_status.returncode == 0 and stopped())
finally:
    other.kill()
    if resident.poll() is None:
        resident.kill()

bad = [r for r in results if r[0] in ("FAIL", "XPASS")]
print(f"{len(results) - len(bad)} of {len(results)} checks as expected")
sys.exit(1 if bad else 0)
