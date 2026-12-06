#!/usr/bin/python3
"""Measure frame cadence through the HD60: does every source frame arrive exactly once?

Draws an 8-bit binary frame counter (8 black/white bars) fullscreen on the monitor that feeds
the HD60, advancing once per display refresh, while `hd60 record` captures the card's stream.
Each captured frame's counter is then decoded: a step of 1 is perfect, 0 a duplicated frame,
2+ dropped frames. hd60d must be stopped (the recorder needs the card).

Usage: scripts/frame-cadence.py [--monitor HDMI-1] [--seconds 20] [-- extra hd60 record args]
"""
import argparse
import collections
import os
import subprocess
import sys
import tempfile
import time

import gi

gi.require_version("Gtk", "4.0")
gi.require_version("Gdk", "4.0")
from gi.repository import Gdk, GLib, Gtk  # noqa: E402

BITS = 8
W, H = 256, 16  # analysis size


def decode(ts_path):
    """Counter value per captured frame."""
    raw = subprocess.run(
        ["ffmpeg", "-v", "error", "-i", ts_path, "-map", "0:v", "-vf", f"crop=iw:ih/2:0:0,scale={W}:{H}",
         "-pix_fmt", "gray", "-f", "rawvideo", "-"], capture_output=True, check=True).stdout
    values = []
    for f in range(len(raw) // (W * H)):
        frame = raw[f * W * H:(f + 1) * W * H]
        row = frame[(H // 2) * W:(H // 2 + 1) * W]
        v = 0
        for b in range(BITS):
            x = int((b + 0.5) * W / BITS)
            if row[x] > 128:
                v |= 1 << b
        values.append(v)
    return values


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--monitor", default="HDMI-1")
    ap.add_argument("--seconds", type=float, default=20)
    ap.add_argument("--hd60", default=os.path.join(os.path.dirname(__file__), "../target/release/hd60"))
    ap.add_argument("record_args", nargs="*")
    args = ap.parse_args()

    out = tempfile.NamedTemporaryFile(suffix=".ts", delete=False).name
    rec = None
    app = Gtk.Application(application_id="dev.hd60linux.cadence")

    def activate(app):
        nonlocal rec
        win = Gtk.ApplicationWindow(application=app)
        area = Gtk.DrawingArea()
        state = {"n": 0}

        def draw(_a, cr, w, h):
            n = state["n"]
            for b in range(BITS):
                v = 1.0 if n >> b & 1 else 0.0
                cr.set_source_rgb(v, v, v)
                cr.rectangle(b * w / BITS, 0, w / BITS, h)
                cr.fill()

        def tick(_widget, clock):
            state["n"] = clock.get_frame_counter() & 0xFF
            area.queue_draw()
            return True

        area.set_draw_func(draw)
        area.add_tick_callback(tick)
        win.set_child(area)
        mons = Gdk.Display.get_default().get_monitors()
        target = next((mons.get_item(i) for i in range(mons.get_n_items())
                       if mons.get_item(i).get_connector() == args.monitor), None)
        win.fullscreen_on_monitor(target) if target else win.fullscreen()
        win.present()

        def start():
            nonlocal rec
            rec = subprocess.Popen([args.hd60, "record", "-o", out, *args.record_args],
                                   stderr=subprocess.DEVNULL)
            GLib.timeout_add(int(args.seconds * 1000), stop)
            return False

        def stop():
            rec.send_signal(2)
            rec.wait()
            app.quit()
            return False

        GLib.timeout_add(1500, start)

    app.connect("activate", activate)
    app.run(None)
    values = decode(out)
    os.unlink(out)
    # Skip the start (card boot) and compare consecutive frames.
    steps = [(b - a) & 0xFF for a, b in zip(values, values[1:])][60:]
    hist = collections.Counter(steps)
    total = len(steps)
    fine = hist.get(1, 0)
    print(f"{total + 1} frames analysed: {fine} perfect steps ({100 * fine / max(total, 1):.2f} %), "
          f"{hist.get(0, 0)} duplicates, {sum(v for k, v in hist.items() if k >= 2)} drops "
          f"(step sizes: {dict(sorted(hist.items()))})")
    return 0


if __name__ == "__main__":
    sys.exit(main())
