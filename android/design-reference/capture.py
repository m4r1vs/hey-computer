#!/usr/bin/env python3
"""Screenshots of every view in light and dark, with the positions of the elements in them.

Needs ImageMagick and an emulator of its own with the debug app and its icon on the home screen: this
changes the emulator's screen, font size and colors, and needs `adb root`.

    ANDROID_SERIAL=emulator-5554 python3 android/design-reference/capture.py [view ...]
    python3 android/design-reference/build.py

The images go to android/captures/design-reference, which is not in git. A `palette.txt` there, with
lines such as `system_primary_light #ff715d1b`, gives the emulator the colors of a phone. On the phone,
`cmd overlay lookup android android:color/system_primary_light` prints one.
"""

from __future__ import annotations

import json
import os
import re
import subprocess
import sys
import time
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from xml.etree import ElementTree

OUT = Path(__file__).parent.parent / "captures" / "design-reference" / "shots"
APP = "io.github.m4r1vs.heycomputer"
WIDTH, HEIGHT, DENSITY = 1440, 3120, 3.5
# Android caps the height at three times the real one, here 7200 pixels, and does not say so. What is
# taller than the screen is therefore taken with fewer pixels per dp.
TALL_WIDTH = 900
SAVED_WIDTH = 1080
FONT_SCALE = 0.9

# Options: tap, type and settle as in ReferenceElements.kt; pull for a pull to refresh; tall for a view
# that scrolls: the height in dp that shows all of it.
MAIN = {
    "conversations": {},
    "conversations-refreshing": {"pull": True, "settle": 1500},
    "conversations-loading": {},
    "conversations-empty": {},
    "conversations-error": {"settle": 1200},
    "conversations-stale": {"pull": True, "settle": 1500},
    "conversations-revoked": {},
    "thread": {},
    "thread-steps": {"view": "thread", "tap": "Show steps"},
    "thread-draft": {
        "view": "thread",
        "type": "When does the next train to the office leave?\nAnd is there one after that,\nif I have to stay longer?",
    },
    "thread-loading": {},
    "thread-error": {},
    "thread-older": {},
    "thread-older-failed": {},
    "thread-running": {},
    "thread-running-draft": {"view": "thread-running", "type": "Does the garage take the cargo bike too?"},
    "thread-waiting": {},
    "thread-thinking": {},
    "thread-question": {},
    "thread-question-open": {},
    "thread-question-draft": {"view": "thread-question-open", "type": "From the office, please"},
    "thread-stopped": {},
    "thread-revoked": {},
    "thread-failed": {},
    "thread-dictation": {"tap": "Dictate"},
    "thread-mic-error": {"tap": "Dictate"},
    "thread-brief": {"tall": 2700, "settle": 1500},
    "thread-brief-activated": {"tall": 2700, "settle": 1500},
    "thread-markdown": {"tall": 1760, "settle": 1500},
    "setup": {"tall": 3400, "tap": "Test Connection|Renew Cert Now"},
    "setup-connecting": {},
    "setup-new": {"tall": 3260, "tap": "Enter manually|Download Missing Models"},
    "setup-revoked": {},
    "setup-unenroll": {"view": "setup", "tap": "Unenroll"},
    "pairing-enroll": {},
    "pairing-enrolling": {},
    "pairing-replace": {},
    "pairing-invalid": {},
}
OVERLAYS = {
    "overlay-listening": {},
    "overlay-hearing": {},
    "overlay-typing": {"settle": 1200},
    "overlay-streaming": {},
    "overlay-steps": {"view": "overlay-streaming", "tap": "Show steps"},
    "overlay-question": {},
    "overlay-question-open": {},
    "overlay-answer": {},
    "overlay-brief": {"settle": 1200},
    "overlay-brief-activated": {"settle": 1200},
    "overlay-album": {"settle": 1200},
    "overlay-plan": {"settle": 1200},
    "overlay-plan-running": {"settle": 1200},
    "overlay-done": {},
    "overlay-done-failed": {},
    "overlay-error": {},
    "overlay-revoked": {},
    "overlay-not-enrolled": {},
    "overlay-permission": {},
    "overlay-download": {},
    "overlay-download-waiting": {},
}
# Cards of tests/fixtures/widgets. Extra options: flags for the extras of CardReferenceActivity.kt, width in dp
# for a tablet, font for a font scale.
CARDS = {
    "card-lights": {"view": "hue_rooms", "tall": 1500},
    "card-lights-tablet": {"view": "hue_rooms", "tall": 1000, "width": 840},
    "card-lights-landscape": {"view": "hue_rooms", "tall": 411, "width": 891},
    "card-lights-later": {"view": "hue_rooms", "tall": 1500, "flags": {"actions": False}},
    "card-day-plan": {"view": "day_plan", "tall": 1900},
    "card-day-plan-activated": {"view": "day_plan_activated", "tall": 1900},
    "card-day-plan-large": {"view": "day_plan", "tall": 3600, "font": 2.0},
    "card-day-plan-replaced": {"view": "day_plan", "tall": 1700, "flags": {"replaced": True}},
    "card-day-plan-tablet": {"view": "day_plan", "tall": 1700, "width": 840},
    "card-tasks": {"view": "tasks_journal", "tall": 900},
    "card-tasks-large": {"view": "tasks_journal", "tall": 1500, "font": 2.0},
    "card-triage": {"view": "dev_triage", "tall": 1200},
    "card-triage-busy": {"view": "dev_triage", "tall": 1200, "flags": {"answering": True}},
    "card-memory": {"view": "distill_diff", "tall": 1300},
    "card-memory-done": {"view": "distill_diff_done", "tall": 1300},
    "card-agenda": {"view": "calendar_agenda", "tall": 1000},
    "card-agenda-large": {"view": "calendar_agenda", "tall": 1900, "font": 2.0},
    "card-transit": {"view": "transit_board", "tall": 900},
    "card-album": {"view": "album_of_the_day", "tall": 900},
    "card-every": {"view": "every_element", "tall": 2300},
    "card-every-large": {"view": "every_element", "tall": 3900, "font": 2.0},
    "card-every-tablet": {"view": "every_element", "tall": 2100, "width": 840},
    "card-done": {"view": "done", "tall": 420},
}
NOTIFICATIONS = [
    "notification-live",
    "notification-live-question",
    "notification-answer",
    "notification-question",
    "notification-failed",
]
# Those that are no state of a single activity.
OTHERS = ["thread-back", "status-chip", "launcher-icon", *NOTIFICATIONS]


def adb(*args: str, **kwargs) -> bytes:
    return subprocess.run(["adb", *args], check=True, capture_output=True, **kwargs).stdout


def shell(script: str) -> str:
    return adb("shell", script).decode()


def set_screen(width: int, height: int, density: float) -> None:
    shell(f"wm size {width}x{height}; wm density {round(density * 160)}")
    time.sleep(2)


def prepare_emulator() -> None:
    if not os.environ["ANDROID_SERIAL"].startswith("emulator-"):
        raise SystemExit("Only for an emulator: this changes the settings of the device")
    adb("root")
    adb("wait-for-device")
    shell(
        f"settings put system font_scale {FONT_SCALE}; "
        "cmd overlay enable-exclusive --category com.android.internal.systemui.navbar.gestural; "
        f"pm grant {APP} android.permission.POST_NOTIFICATIONS"
    )
    palette = OUT.parent / "palette.txt"
    if palette.exists():
        colors = [line.split() for line in palette.read_text().splitlines()]
        found = shell("".join(f"cmd overlay lookup android android:color/{name}\n" for name, _ in colors)).split()
        colors = [wanted for wanted, color in zip(colors, found) if wanted[1] != color]
        script = "".join(
            f"cmd overlay fabricate --target android --name hc_{name} android:color/{name} 0x1c 0x{color[1:]}\n"
            f"cmd overlay enable --user 0 com.android.shell:hc_{name}\n"
            for name, color in colors
        )
        if colors:
            adb("shell", input=script.encode())
            # New colors make Android restart what is on the screen, some seconds later.
            time.sleep(15)
    set_screen(WIDTH, HEIGHT, DENSITY)


def screen_of(options: dict) -> tuple[int, int, float]:
    if "tall" not in options:
        return WIDTH, HEIGHT, DENSITY
    density = TALL_WIDTH / options["width"] if "width" in options else DENSITY * TALL_WIDTH / WIDTH
    return TALL_WIDTH, round(options["tall"] * density), density


def screenshot(name: str, mode: str, pool: ThreadPoolExecutor, crop: tuple[int, int] | None = None) -> None:
    """With [crop], only the rows from the first to the second."""
    raw = adb("exec-out", "screencap")
    width, height = (int.from_bytes(raw[at : at + 4], "little") for at in (0, 4))
    pixels = raw[len(raw) - width * height * 4 :]
    if crop:
        pixels = pixels[crop[0] * width * 4 : crop[1] * width * 4]
        height = crop[1] - crop[0]
    pool.submit(save, pixels, width, height, OUT / f"{name}.{mode}.webp").add_done_callback(
        lambda done: done.result()
    )


def save(pixels: bytes, width: int, height: int, path: Path) -> None:
    subprocess.run(
        ["magick", "-size", f"{width}x{height}", "-depth", "8", "rgba:-", "-alpha", "off"]
        + ["-resize", f"{SAVED_WIDTH}x", "-quality", "92", str(path)],
        input=pixels,
        check=True,
    )


def capture(activity: str, name: str, options: dict, mode: str, pool: ThreadPoolExecutor) -> None:
    extras = ""
    for key in ("tap", "type"):
        if key in options:
            extras += f" --es {key} '{options[key]}'"
    if "settle" in options:
        extras += f" --ei settle {options['settle']}"
    for flag, value in options.get("flags", {}).items():
        extras += f" --ez {flag} {str(value).lower()}"
    pull = "sleep 1; input swipe 700 1000 700 2000 300; " if "pull" in options else ""
    state = shell(
        f"F=/data/data/{APP}/files/reference.json; rm -f $F; "
        f"{start(options.get('view', name), activity, extras)}; {pull}"
        "for i in $(seq 100); do [ -f $F ] && break; sleep 0.1; done; cat $F"
    )
    if not state.strip():
        raise SystemExit(f"{name} did not get ready: adb logcat -s AndroidRuntime")
    screenshot(name, mode, pool)
    if f"{APP}/.ui.reference.{activity}" not in shell("dumpsys activity activities | grep topResumedActivity"):
        raise SystemExit(f"{name} was not on the screen: take it again")
    if mode == "light":
        nodes = json.loads(state)
        density = screen_of(options)[2]
        for node in nodes:
            node["dp"] = [value / density for value in node.pop("rect")]
        (OUT / f"{name}.json").write_text(json.dumps(nodes))


def start(view: str, activity: str = "ReferenceActivity", extras: str = "") -> str:
    # NEW_TASK and CLEAR_TASK: a new activity in the same process, which is faster than a cold start.
    return f"am start -f 0x10008000 -n {APP}/.ui.reference.{activity} --es view {view} {extras} >/dev/null"


def capture_back_swipe(mode: str, pool: ThreadPoolExecutor) -> None:
    moves = "; ".join(f"input motionevent MOVE {x} 1600" for x in range(60, 700, 60))
    shell(f"{start('thread')}; sleep 1.5; input motionevent DOWN 3 1600; {moves}; sleep 0.4")
    screenshot("thread-back", mode, pool)
    shell("input motionevent CANCEL 660 1600")


def dump() -> list[tuple[str, str, list[int]]]:
    """The class or ID, the text and the rectangle of all that is on the screen, the system's as well."""
    xml = shell("uiautomator dump /sdcard/reference.xml >/dev/null; cat /sdcard/reference.xml")
    found = []
    for node in ElementTree.fromstring(xml).iter("node"):
        left, top, right, bottom = map(int, re.findall(r"\d+", node.get("bounds")))
        name = node.get("resource-id").split("/")[-1]
        found.append((name, node.get("text") or node.get("content-desc"), [left, top, right - left, bottom - top]))
    return found


def save_boxes(name: str, boxes: dict, crop: tuple[int, int], texts: list) -> None:
    def in_dp(rect: list[int]) -> list[float]:
        return [value / DENSITY for value in (rect[0], rect[1] - crop[0], rect[2], rect[3])]

    data = {
        "boxes": {key: in_dp(rect) for key, rect in boxes.items()},
        "drawn": [in_dp(rect) for rect in texts],
        "height": (crop[1] - crop[0]) / DENSITY,
    }
    (OUT / f"{name}.boxes.json").write_text(json.dumps(data))


def union(rects: list[list[int]]) -> list[int]:
    left, top = min(x for x, *_ in rects), min(rect[1] for rect in rects)
    return [left, top, max(x + w for x, _, w, _ in rects) - left, max(y + h for _, y, _, h in rects) - top]


def capture_notification(name: str, mode: str, pool: ThreadPoolExecutor) -> None:
    shell(f"am force-stop {APP}; {start(name)}; sleep 1.2; input keyevent HOME")
    shell("cmd statusbar expand-notifications; sleep 1")
    # The shade takes its time to open. The app's is the first one, the system's own are silent.
    for _ in range(5):
        nodes = dump()
        if rows := [rect for key, _, rect in nodes if key == "expandableNotificationRow"]:
            break
    else:
        raise SystemExit(f"{name} is not in the notification shade")
    row = rows[0]
    crop = (row[1] - 40, row[1] + row[3] + 40)
    screenshot(name, mode, pool, crop)
    parts = [(key, rect) for key, _, rect in nodes if row[1] <= rect[1] < row[1] + row[3]]

    def of(*keys: str) -> list[list[int]]:
        return [rect for key, rect in parts if key in keys]

    boxes = {
        "N1": of("icon")[:1],
        "N2": of("title", "alt_title")[:1],
        "N3": of("big_text", "text")[:1],
        "N4": of("action0"),
        "N5": of("progress"),
    }
    texts = of("title", "alt_title", "big_text", "text", "action0", "app_name_text", "time")
    save_boxes(name, {key: union(rects) for key, rects in boxes.items() if rects}, crop, texts)
    shell(f"cmd statusbar collapse; am force-stop {APP}")


def capture_status_chip(mode: str, pool: ThreadPoolExecutor) -> None:
    shell(f"{start('notification-live')}; sleep 1.2; input keyevent HOME; sleep 0.6")
    crop = (0, 240)
    screenshot("status-chip", mode, pool, crop)
    # The status bar is in no dump, so this is where the chip is on this screen.
    save_boxes("status-chip", {"N6": [189, 49, 199, 77]}, crop, [[56, 65, 112, 42]])
    shell(f"am force-stop {APP}")


def capture_launcher_icon(mode: str, pool: ThreadPoolExecutor) -> None:
    shell("input keyevent HOME; sleep 0.6")
    icon = next((rect for _, text, rect in dump() if text == "Hey Computer"), None)
    if icon is None:
        raise SystemExit("Put the app on the emulator's home screen first")
    crop = (icon[1] - 60, icon[1] + icon[3] + 60)
    screenshot("launcher-icon", mode, pool, crop)
    save_boxes("launcher-icon", {"N7": icon}, crop, [])


def main() -> None:
    wanted = sys.argv[1:]
    OUT.mkdir(parents=True, exist_ok=True)
    views = [("ReferenceActivity", *view) for view in MAIN.items()]
    views += [("OverlayReferenceActivity", *view) for view in OVERLAYS.items()]
    views += [("CardReferenceActivity", *view) for view in CARDS.items()]
    views = [view for view in views if not wanted or view[1] in wanted]
    # Changing the size takes seconds, so the tall ones come together.
    views.sort(key=lambda view: (view[2].get("font", FONT_SCALE), view[2].get("tall", 0), view[2].get("width", 0)))
    others = [name for name in OTHERS if not wanted or name in wanted]
    prepare_emulator()
    with ThreadPoolExecutor(max_workers=4) as pool:
        for mode in ("light", "dark"):
            shell(f"input keyevent HOME; cmd uimode night {'yes' if mode == 'dark' else 'no'}")
            time.sleep(1.5)
            for name in others:
                if name == "thread-back":
                    capture_back_swipe(mode, pool)
                elif name == "status-chip":
                    capture_status_chip(mode, pool)
                elif name == "launcher-icon":
                    capture_launcher_icon(mode, pool)
                else:
                    capture_notification(name, mode, pool)
            screen, font = screen_of({}), FONT_SCALE
            for activity, name, options in views:
                if screen_of(options) != screen:
                    screen = screen_of(options)
                    set_screen(*screen)
                if options.get("font", FONT_SCALE) != font:
                    font = options["font"]
                    shell(f"settings put system font_scale {font}")
                    time.sleep(2)
                capture(activity, name, options, mode, pool)
            set_screen(WIDTH, HEIGHT, DENSITY)
            shell(f"settings put system font_scale {FONT_SCALE}")
    print(f"{len(views) + len(others)} views in {OUT}")


if __name__ == "__main__":
    os.environ.setdefault("ANDROID_SERIAL", "emulator-5554")
    main()
