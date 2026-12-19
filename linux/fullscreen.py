#!/usr/bin/env python3
"""Ask the compositor for real EWMH fullscreen on the title window.

The runtime presents a borderless window sized to the Windows work area, which
excludes any desktop panel. On GNOME with a bottom panel that leaves the 16:9
image fitted into a shorter area, so the player sees borders at the sides and a
strip for the panel. Requesting _NET_WM_STATE_FULLSCREEN makes the compositor
use the whole monitor and hide its panel.

This helper watches the process tree started by the launcher and asks each of
its normal top-level windows for fullscreen, then repeats the request whenever a
window is recreated (display mode change, upscaler switch, ...). It exits when
the process given in --parent is gone, so nothing is left behind.

Started automatically by run.sh during play. Disable with VODKA_FULLSCREEN=0.

Adapted from sherex-fullscreen.py in the Sherex-AMD Linux port
(https://github.com/lyrio4148-code/Sherex-AMD), GPL-3.0.
"""
import argparse
import ctypes as ct
import ctypes.util
import os
import sys
import time


# A window can be destroyed between listing it and reading its properties. The
# matching Xlib error is asynchronous and its default handler exits the process,
# which would stop fullscreen requests for the remaining windows.
ERROR_HANDLER = ct.CFUNCTYPE(ct.c_int, ct.c_void_p, ct.c_void_p)


def _ignore_x_error(display, event):
    return 0


def load_x11():
    x = ct.CDLL(ctypes.util.find_library("X11") or "libX11.so.6")
    P, U, I = ct.c_void_p, ct.c_ulong, ct.c_int
    x.XOpenDisplay.restype = P
    x.XOpenDisplay.argtypes = [ct.c_char_p]
    x.XDefaultRootWindow.restype = U
    x.XDefaultRootWindow.argtypes = [P]
    x.XInternAtom.restype = U
    x.XInternAtom.argtypes = [P, ct.c_char_p, I]
    x.XGetWindowProperty.restype = I
    x.XGetWindowProperty.argtypes = [
        P, U, U, ct.c_long, ct.c_long, I, U,
        ct.POINTER(U), ct.POINTER(I), ct.POINTER(ct.c_ulong),
        ct.POINTER(ct.c_ulong), ct.POINTER(ct.POINTER(ct.c_ubyte)),
    ]
    x.XFree.restype = I
    x.XFree.argtypes = [P]
    x.XSendEvent.restype = I
    x.XSendEvent.argtypes = [P, U, I, ct.c_long, P]
    x.XSync.restype = I
    x.XSync.argtypes = [P, I]
    x.XSetErrorHandler.restype = P
    x.XSetErrorHandler.argtypes = [ERROR_HANDLER]
    x.XCloseDisplay.restype = I
    x.XCloseDisplay.argtypes = [P]
    return x


class ClientMessage(ct.Structure):
    _fields_ = [
        ("type", ct.c_int),
        ("serial", ct.c_ulong),
        ("send_event", ct.c_int),
        ("display", ct.c_void_p),
        ("window", ct.c_ulong),
        ("message_type", ct.c_ulong),
        ("format", ct.c_int),
        ("data", ct.c_long * 5),
    ]


class XEvent(ct.Union):
    _fields_ = [("xclient", ClientMessage), ("pad", ct.c_long * 24)]


def ppid_of(pid):
    try:
        with open("/proc/%d/status" % pid, "rb") as handle:
            for line in handle:
                if line.startswith(b"PPid:"):
                    return int(line.split()[1])
    except (OSError, ValueError):
        return None
    return None


def in_tree(pid, root):
    seen = set()
    while pid and pid not in seen:
        if pid == root:
            return True
        seen.add(pid)
        pid = ppid_of(pid)
    return False


class Session:
    def __init__(self, display):
        self.x = load_x11()
        name = (display or os.environ.get("DISPLAY") or ":0").encode()
        self.d = self.x.XOpenDisplay(name)
        if not self.d:
            raise RuntimeError("cannot open display %s" % name.decode())
        self.on_error = ERROR_HANDLER(_ignore_x_error)
        self.x.XSetErrorHandler(self.on_error)
        self.root = self.x.XDefaultRootWindow(self.d)
        self.client_list = self._atom("_NET_CLIENT_LIST")
        self.wm_class = self._atom("WM_CLASS")
        self.wm_pid = self._atom("_NET_WM_PID")
        self.wm_state = self._atom("_NET_WM_STATE")
        self.wm_type = self._atom("_NET_WM_WINDOW_TYPE")
        self.fullscreen = self._atom("_NET_WM_STATE_FULLSCREEN")
        self.normal = self._atom("_NET_WM_WINDOW_TYPE_NORMAL")

    def _atom(self, name):
        return self.x.XInternAtom(self.d, name.encode(), 0)

    def _property(self, window, atom):
        """Return (list of ints or bytes, format), or (None, 0)."""
        kind, fmt, count, after = ct.c_ulong(), ct.c_int(), ct.c_ulong(), ct.c_ulong()
        data = ct.POINTER(ct.c_ubyte)()
        status = self.x.XGetWindowProperty(
            self.d, ct.c_ulong(window), atom, 0, 1 << 20, 0, 0,
            ct.byref(kind), ct.byref(fmt), ct.byref(count), ct.byref(after),
            ct.byref(data),
        )
        if status != 0 or not data:
            return None, 0
        try:
            if fmt.value == 32:
                values = ct.cast(data, ct.POINTER(ct.c_ulong))
                return [values[i] for i in range(count.value)], 32
            return ct.string_at(data, count.value), fmt.value
        finally:
            self.x.XFree(data)

    def windows(self):
        values, fmt = self._property(self.root, self.client_list)
        return list(values) if values and fmt == 32 else []

    def class_name(self, window):
        values, _ = self._property(window, self.wm_class)
        if isinstance(values, bytes):
            return values.replace(b"\0", b" ").decode("latin-1", "replace").lower()
        return ""

    def pid(self, window):
        values, fmt = self._property(window, self.wm_pid)
        return int(values[0]) if values and fmt == 32 else None

    def is_dialog(self, window):
        """Only normal top-level windows are made fullscreen, never dialogs."""
        values, fmt = self._property(window, self.wm_type)
        return bool(values) and fmt == 32 and self.normal not in values

    def is_fullscreen(self, window):
        values, fmt = self._property(window, self.wm_state)
        return bool(values) and fmt == 32 and self.fullscreen in values

    def request_fullscreen(self, window):
        event = XEvent()
        message = event.xclient
        message.type = 33  # ClientMessage
        message.send_event = 1
        message.display = self.d
        message.window = ct.c_ulong(window)
        message.message_type = self.wm_state
        message.format = 32
        message.data[0] = 1  # _NET_WM_STATE_ADD
        message.data[1] = self.fullscreen
        message.data[2] = 0
        message.data[3] = 1  # normal source application
        # SubstructureRedirectMask | SubstructureNotifyMask
        self.x.XSendEvent(self.d, self.root, 0, 0x180000, ct.byref(event))
        # XSync flushes and waits, so an error for this request is reported to
        # the handler above instead of at some later call.
        self.x.XSync(self.d, 0)

    def close(self):
        try:
            self.x.XCloseDisplay(self.d)
        except Exception:
            pass


def process_alive(pid):
    if not pid:
        return True
    try:
        os.kill(pid, 0)
    except ProcessLookupError:
        return False
    except PermissionError:
        return True
    return True


def qualifies(session, window, args, patterns, excludes, state):
    """Decide whether this window should be asked for fullscreen."""
    if session.is_dialog(window):
        return False
    class_name = session.class_name(window)
    if any(pattern in class_name for pattern in excludes):
        return False
    pid = session.pid(window)
    owned = bool(args.launch_pid and pid and in_tree(pid, args.launch_pid))
    if owned:
        state["tree"] = True
        return True
    if not args.launch_pid:
        return any(pattern in class_name for pattern in patterns)
    # A window outside the launched tree is another application, usually the
    # launcher itself. Fall back to name matching only when no window of the
    # title was ever found, so a PID namespace cannot leave the game bordered.
    if state["tree"] or time.time() - state["start"] < args.grace:
        return False
    return any(pattern in class_name for pattern in patterns)


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--parent", type=int, default=0,
                        help="pid whose lifetime bounds this helper (the runner)")
    parser.add_argument("--launch-pid", type=int, default=0,
                        help="prefer windows owned by this process tree")
    parser.add_argument("--class", dest="klass", default="vodka|scarlett|larp",
                        help="'|' separated WM_CLASS substrings for the fallback match")
    parser.add_argument("--exclude", default="launcher",
                        help="'|' separated WM_CLASS substrings never touched")
    parser.add_argument("--grace", type=float, default=20.0,
                        help="seconds before the fallback match may run (0 = never)")
    parser.add_argument("--display", default="", help="X display (default: $DISPLAY)")
    parser.add_argument("--interval", type=float, default=1.0,
                        help="seconds between checks")
    parser.add_argument("--quiet", action="store_true")
    args = parser.parse_args()

    patterns = [p.strip().lower() for p in args.klass.split("|") if p.strip()]
    excludes = [p.strip().lower() for p in args.exclude.split("|") if p.strip()]
    try:
        session = Session(args.display)
    except Exception as exc:
        if not args.quiet:
            print("vodka-fullscreen: %s" % exc, file=sys.stderr)
        return 1

    announced, state = set(), {"tree": False, "start": time.time()}
    try:
        while process_alive(args.parent):
            for window in session.windows():
                if not qualifies(session, window, args, patterns, excludes, state):
                    continue
                if session.is_fullscreen(window):
                    continue
                session.request_fullscreen(window)
                if window not in announced:
                    announced.add(window)
                    if not args.quiet:
                        print("fullscreen requested for 0x%x (%s)"
                              % (window, session.class_name(window).strip()),
                              file=sys.stderr)
            time.sleep(args.interval)
    except KeyboardInterrupt:
        pass
    finally:
        session.close()
    return 0


if __name__ == "__main__":
    sys.exit(main())
