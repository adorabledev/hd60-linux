#!/usr/bin/python3
"""Dev helper: choose the mode the GPU sends to the HD60 (GNOME/Mutter, Wayland).

Usage: scripts/gpu-hdmi-mode.py            list the HD60's modes (current marked *)
       scripts/gpu-hdmi-mode.py MODE       e.g. 1280x720@59.943
       scripts/gpu-hdmi-mode.py --extend   make the HD60 its own screen, right of the others
       scripts/gpu-hdmi-mode.py --mirror   mirror the primary screen onto the HD60
Only the HD60 output changes; every other monitor keeps its mode and layout. The change is
temporary (not written to monitors.xml) and Mutter reverts it at logout.
Needs the system Python (python3-gi).
"""
import sys

import gi

gi.require_version("Gio", "2.0")
from gi.repository import Gio, GLib  # noqa: E402

HD60_DISPLAY_NAME = "Elgato Systems LLC"
TEMPORARY = 1


def proxy():
    return Gio.DBusProxy.new_for_bus_sync(
        Gio.BusType.SESSION, Gio.DBusProxyFlags.NONE, None,
        "org.gnome.Mutter.DisplayConfig", "/org/gnome/Mutter/DisplayConfig",
        "org.gnome.Mutter.DisplayConfig", None)


def main():
    p = proxy()
    serial, monitors, logical, _ = p.call_sync("GetCurrentState", None, Gio.DBusCallFlags.NONE, -1, None).unpack()
    hd60 = None
    current = {}
    for (conn, _vendor, _product, _serial), modes, props in monitors:
        cur = next((m[0] for m in modes if m[6].get("is-current")), None)
        current[conn] = cur
        if props.get("display-name") == HD60_DISPLAY_NAME:
            hd60 = (conn, [m[0] for m in modes], cur)
    if not hd60:
        sys.exit("the HD60 is not connected to the GPU")
    conn, modes, cur = hd60
    if len(sys.argv) < 2:
        for m in modes:
            print(("* " if m == cur else "  ") + m)
        return
    if sys.argv[1] in ("--extend", "--mirror"):
        others = [lm for lm in logical if all(m[0] != conn for m in lm[5])]
        new_logical = []
        right = 0
        for x, y, scale, transform, primary, mons, _props in others or logical:
            entries = [(c, current[c], {}) for (c, *_rest) in mons if c != conn]
            if not entries:
                continue
            new_logical.append([x, y, scale, transform, primary, entries])
            right = max(right, x + max(int(current[c].split("x")[0]) for c, *_ in entries))
        hd60_mode = cur or modes[0]
        if sys.argv[1] == "--extend":
            new_logical.append([right, 0, 1.0, 0, False, [(conn, hd60_mode, {})]])
        else:
            primary = next(lm for lm in new_logical if lm[4])
            primary[5].append((conn, hd60_mode, {}))
        p.call_sync("ApplyMonitorsConfig",
                    GLib.Variant("(uua(iiduba(ssa{sv}))a{sv})",
                                 (serial, TEMPORARY, [tuple(lm) for lm in new_logical], {})),
                    Gio.DBusCallFlags.NONE, -1, None)
        print(f"{conn}: {sys.argv[1][2:]}")
        return
    want = sys.argv[1]
    if want not in modes:
        sys.exit(f"{want} is not offered; available: {', '.join(modes)}")
    new_logical = []
    for x, y, scale, transform, primary, mons, _props in logical:
        entries = [(c, want if c == conn else current[c], {}) for (c, *_rest) in mons]
        new_logical.append((x, y, scale, transform, primary, entries))
    p.call_sync("ApplyMonitorsConfig",
                GLib.Variant("(uua(iiduba(ssa{sv}))a{sv})", (serial, TEMPORARY, new_logical, {})),
                Gio.DBusCallFlags.NONE, -1, None)
    print(f"{conn} -> {want}")


if __name__ == "__main__":
    main()
