#!/usr/bin/python3
"""Measure end-to-end latency of the HD60 camera when the PC itself is the HDMI source.

Requirements: the GPU output feeding the HD60 mirrors (or shows) this desktop, hd60d is running,
system Python with GTK 4 (python3-gi), and ffmpeg.

A fullscreen window alternates black and white every 1.5 s, recording when each change is drawn.
Meanwhile ffmpeg reads /dev/video60 like any app; the first camera frame showing the new colour
marks its arrival. Latency = arrival - draw time. It includes the compositor and display scanout
(≈1-2 frames), so it is what a viewer of the camera actually experiences.

Usage: scripts/measure-latency.py [--device /dev/video60] [--flips 12]
"""
import argparse
import statistics
import subprocess
import threading
import time

import gi

gi.require_version("Gtk", "4.0")
from gi.repository import GLib, Gtk  # noqa: E402

W, H = 64, 36
FLIP_EVERY = 1.5
DARK, BRIGHT = 60, 180  # mean-luma thresholds on the captured frame


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--device", default="/dev/video60")
    ap.add_argument("--flips", type=int, default=12)
    ap.add_argument("--monitor", help="connector to go fullscreen on, e.g. HDMI-1 (default: current)")
    args = ap.parse_args()

    frames = []  # (arrival monotonic time, mean luma)
    reader = subprocess.Popen(
        ["ffmpeg", "-v", "error", "-fflags", "nobuffer", "-flags", "low_delay",
         "-f", "v4l2", "-i", args.device, "-vf", f"scale={W}:{H}", "-pix_fmt", "gray",
         "-f", "rawvideo", "-flush_packets", "1", "-"],
        stdout=subprocess.PIPE)

    def read_frames():
        while True:
            buf = reader.stdout.read(W * H)
            if len(buf) < W * H:
                return
            frames.append((time.monotonic(), sum(buf) / len(buf)))

    threading.Thread(target=read_frames, daemon=True).start()

    flips = []  # (draw time, colour is white)
    app = Gtk.Application(application_id="dev.hd60linux.latency")

    def activate(app):
        win = Gtk.ApplicationWindow(application=app)
        area = Gtk.DrawingArea()
        state = {"white": False, "pending": None}

        def draw(_area, cr, _w, _h):
            v = 1.0 if state["white"] else 0.0
            cr.set_source_rgb(v, v, v)
            cr.paint()
            if state["pending"] is not None:
                flips.append((time.monotonic(), state["white"]))
                state["pending"] = None

        area.set_draw_func(draw)
        win.set_child(area)
        target = None
        if args.monitor:
            from gi.repository import Gdk
            mons = Gdk.Display.get_default().get_monitors()
            target = next((mons.get_item(i) for i in range(mons.get_n_items())
                           if mons.get_item(i).get_connector() == args.monitor), None)
            if target is None:
                print(f"no monitor {args.monitor}")
        if target is not None:
            win.fullscreen_on_monitor(target)
        else:
            win.fullscreen()
        win.present()

        def flip():
            if len(flips) >= args.flips:
                app.quit()
                return False
            state["white"] = not state["white"]
            state["pending"] = True
            area.queue_draw()
            return True

        def start_flipping():
            # Wait until the card delivers a steady picture (it starts on demand).
            if len(frames) < 30:
                return True
            GLib.timeout_add(int(FLIP_EVERY * 1000), flip)
            return False

        GLib.timeout_add(200, start_flipping)

    app.connect("activate", activate)
    app.run(None)
    time.sleep(1.0)
    reader.terminate()

    latencies = []
    for t_draw, white in flips:
        hit = next((t for t, luma in frames if t > t_draw and (luma > BRIGHT if white else luma < DARK)), None)
        if hit is not None and hit - t_draw < FLIP_EVERY:
            latencies.append((hit - t_draw) * 1000)
    lumas = [l for _, l in frames]
    print(f"debug: {len(frames)} frames, {len(flips)} flips, luma {min(lumas, default=0):.0f}..{max(lumas, default=0):.0f}")
    if not latencies:
        print("no transitions detected — is the HD60 fed from this screen and hd60d running?")
        return 1
    print(f"{len(latencies)}/{len(flips)} transitions: median {statistics.median(latencies):.0f} ms, "
          f"min {min(latencies):.0f} ms, max {max(latencies):.0f} ms")
    print("per flip:", " ".join(f"{x:.0f}" for x in latencies))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
