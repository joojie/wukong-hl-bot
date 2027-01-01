#!/usr/bin/env python3
"""Stream KDE Wayland ScreenCast frames via PipeWire -> 320x180 raw BGRA on stdout.

Uses only Bazzite's built-in dbus + PyGObject + GStreamer (pipewiresrc).
Caches KDE portal restore_token in /tmp/wukong_pw_token so you only pick the
screen/window once per session (pass --pick to force re-picking).
All status logs go to stderr so stdout stays 100% pure raw BGRA frames.
"""
import os
import re
import signal
import sys
import dbus
from dbus.mainloop.glib import DBusGMainLoop
import gi

gi.require_version("Gst", "1.0")
from gi.repository import GLib, Gst

PORTAL_BUS = "org.freedesktop.portal.Desktop"
PORTAL_PATH = "/org/freedesktop/portal/desktop"
CAST_IFACE = "org.freedesktop.portal.ScreenCast"
REQ_IFACE = "org.freedesktop.portal.Request"
TOKEN_PATH = "/tmp/wukong_pw_token"


def log(msg: str) -> None:
    print(f"[pw_capture] {msg}", file=sys.stderr, flush=True)


def load_token() -> str:
    if "--pick" in sys.argv:
        return ""
    try:
        with open(TOKEN_PATH, "r", encoding="utf-8") as f:
            return f.read().strip()
    except OSError:
        return ""


def save_token(tok: str) -> None:
    try:
        with open(TOKEN_PATH, "w", encoding="utf-8") as f:
            f.write(tok)
    except OSError:
        pass


def clear_token() -> None:
    try:
        os.remove(TOKEN_PATH)
    except OSError:
        pass


def run_once(fps: int, restore_tok: str, width: int, height: int) -> tuple[int, bool]:
    """Returns (exit_code, retry_without_token)."""
    bus = dbus.SessionBus()
    portal = bus.get_object(PORTAL_BUS, PORTAL_PATH)
    cast = dbus.Interface(portal, CAST_IFACE)
    sender = re.sub(r"\.", "_", bus.get_unique_name()[1:])
    loop = GLib.MainLoop()
    state = {"session": None, "pipeline": None, "seq": 0, "rc": 0, "retry": False}

    def next_token(prefix: str) -> str:
        state["seq"] += 1
        return f"{prefix}_{os.getpid()}_{state['seq']}"

    def on_response(expected_path: str, cb):
        def handler(code, results, path=None):
            if path != expected_path:
                return
            if code != 0:
                if restore_tok:
                    log("saved restore_token expired; re-opening KDE share picker...")
                    clear_token()
                    state["retry"] = True
                else:
                    log(f"portal cancelled or failed (code={code})")
                    state["rc"] = 1
                loop.quit()
                return
            cb(results)

        bus.add_signal_receiver(
            handler,
            signal_name="Response",
            dbus_interface=REQ_IFACE,
            path=expected_path,
            path_keyword="path",
        )

    def start_gst(pw_fd: int, node_id: int) -> None:
        desc = (
            f"pipewiresrc fd={pw_fd} path={node_id} do-timestamp=true ! "
            f"queue max-size-buffers=1 leaky=downstream ! "
            f"videoconvert ! videoscale ! "
            f"video/x-raw,format=BGRA,width={width},height={height} ! "
            f"fdsink fd=1 sync=false"
        )
        log(f"starting PipeWire stream node={node_id} @ target {fps} fps -> {width}x{height} BGRA")
        pipeline = Gst.parse_launch(desc)
        state["pipeline"] = pipeline
        gb = pipeline.get_bus()
        gb.add_signal_watch()

        def on_gst_msg(_bus, msg):
            if msg.type in (Gst.MessageType.EOS, Gst.MessageType.ERROR):
                if msg.type == Gst.MessageType.ERROR:
                    err, dbg = msg.parse_error()
                    if "Broken pipe" not in str(dbg):
                        log(f"gst error: {err} ({dbg})")
                pipeline.set_state(Gst.State.NULL)
                loop.quit()

        gb.connect("message", on_gst_msg)
        pipeline.set_state(Gst.State.PLAYING)

    def on_started(results) -> None:
        streams = results.get("streams", [])
        if not streams:
            if restore_tok:
                log("saved restore_token returned no streams; re-opening KDE picker...")
                clear_token()
                state["retry"] = True
            else:
                log("no stream selected — click a window/screen tile before clicking Share")
                state["rc"] = 1
            loop.quit()
            return
        new_tok = str(results.get("restore_token", "")).strip()
        if new_tok:
            save_token(new_tok)
        node_id = int(streams[0][0])
        pw_fd_obj = cast.OpenPipeWireRemote(state["session"], dbus.Dictionary({}, signature="sv"))
        pw_fd = pw_fd_obj.take()
        start_gst(pw_fd, node_id)

    def on_selected(_results) -> None:
        tok = next_token("start")
        req_path = f"/org/freedesktop/portal/desktop/request/{sender}/{tok}"
        on_response(req_path, on_started)
        cast.Start(state["session"], "", dbus.Dictionary({"handle_token": tok}, signature="sv"))

    def on_created(results) -> None:
        state["session"] = str(results["session_handle"])
        tok = next_token("sel")
        req_path = f"/org/freedesktop/portal/desktop/request/{sender}/{tok}"
        on_response(req_path, on_selected)
        opts = {
            "handle_token": tok,
            "types": dbus.UInt32(3),         # monitor OR window
            "multiple": dbus.Boolean(False),
            "cursor_mode": dbus.UInt32(1),   # hidden cursor
            "persist_mode": dbus.UInt32(2),  # persist until explicitly revoked
        }
        if restore_tok:
            opts["restore_token"] = dbus.String(restore_tok)
            log("restoring previous KDE ScreenCast target automatically...")
        else:
            log("pick Black Myth: Wukong (or your monitor) in the KDE share popup...")
        cast.SelectSources(state["session"], dbus.Dictionary(opts, signature="sv"))

    signal.signal(signal.SIGINT, lambda *_: loop.quit())
    signal.signal(signal.SIGTERM, lambda *_: loop.quit())

    tok = next_token("create")
    req_path = f"/org/freedesktop/portal/desktop/request/{sender}/{tok}"
    on_response(req_path, on_created)
    cast.CreateSession(
        dbus.Dictionary(
            {"handle_token": tok, "session_handle_token": next_token("sess")},
            signature="sv",
        )
    )
    loop.run()
    return state["rc"], state["retry"]


def parse_int_flag(argv: list[str], flag: str, default: int) -> int:
    for i, a in enumerate(argv):
        if a == flag and i + 1 < len(argv):
            return int(argv[i + 1])
    return default


def main() -> None:
    raw = sys.argv[1:]
    width = parse_int_flag(raw, "--width", 640)
    height = parse_int_flag(raw, "--height", 360)
    skip = set()
    for i, a in enumerate(raw):
        if a in ("--width", "--height"):
            skip.add(i)
            skip.add(i + 1)
    args = [a for i, a in enumerate(raw) if i not in skip and not a.startswith("-")]
    fps = int(args[0]) if args else 60
    DBusGMainLoop(set_as_default=True)
    Gst.init(None)

    tok = load_token()
    rc, retry = run_once(fps, tok, width, height)
    if retry:
        rc, _ = run_once(fps, "", width, height)
    sys.exit(rc)


if __name__ == "__main__":
    main()
