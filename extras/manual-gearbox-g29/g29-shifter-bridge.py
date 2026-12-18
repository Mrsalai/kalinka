"""
Logitech G29 H-pattern shifter, paddle shifts and clutch pedal -> Numpad key bridge for VODKA.

Reads the G29 directly in shared HID mode (does not interfere with G HUB or x360ce)
and holds/releases the exact keys configured in manual-gearbox.ini:
  - Shifter gates 1..6 (HID buttons 13..18) -> Numpad 1..6 (0x61..0x66)
  - Reverse gate (HID button 19)            -> Numpad 0    (0x60)
  - Right paddle / Shift Up (HID button 5)  -> Numpad 7    (0x67)
  - Left paddle / Shift Down (HID button 6) -> Numpad 8    (0x68)
  - Clutch pedal (HID Y axis 0x31, inv.)    -> Numpad .    (0x6e)

Keep Num Lock ON while driving.
"""
import ctypes
import ctypes.wintypes as wt
import os
import time

VENDOR_ID = 0x046D
PRODUCT_ID = 0xC24F

# Standard G29 Driving Force Shifter HID button numbers (1-based UsagePage 0x09).
GEAR_KEY_MAP = {
    13: 0x61,  # Gear 1 -> Numpad 1
    14: 0x62,  # Gear 2 -> Numpad 2
    15: 0x63,  # Gear 3 -> Numpad 3
    16: 0x64,  # Gear 4 -> Numpad 4
    17: 0x65,  # Gear 5 -> Numpad 5
    18: 0x66,  # Gear 6 -> Numpad 6
    19: 0x60,  # Reverse -> Numpad 0
}

# G29 steering wheel paddle shift buttons (verified from x360ce.PadSettings.xml).
PADDLE_KEY_MAP = {
    5: 0x67,   # Right paddle (Shift Up)   -> Numpad 7
    6: 0x68,   # Left paddle  (Shift Down) -> Numpad 8
}

# G29 Big Red Dial Enter button toggles Sequential <-> H-pattern live in vodka.exe.
MODE_TOGGLE_BTN = 24
MODE_TOGGLE_VK = 0x69  # Numpad 9

# G29 Share button toggles First-Person view (F7 / menu::FIRST_PERSON) in vodka.exe.
SHARE_TOGGLE_BTN = 9
SHARE_TOGGLE_VK = 0x76  # F7

# Verified G29 pedal axes: Y (0x31) = Clutch, Z (0x32) = Gas, Rz (0x35) = Brake.
CLUTCH_USAGE: int | None = 0x31
CLUTCH_VK = 0x6E        # Numpad . (Decimal)
CLUTCH_PRESS_AT = 170   # Press clutch key when raw axis <= 170 (~33% travel)
CLUTCH_RELEASE_AT = 195 # Release clutch key when raw axis >= 195 (hysteresis)

PEDAL_USAGES = [("Y", 0x31), ("Z", 0x32), ("Rz", 0x35)]

GENERIC_READ = 0x80000000
FILE_SHARE_READ = 1
FILE_SHARE_WRITE = 2
OPEN_EXISTING = 3
FILE_FLAG_OVERLAPPED = 0x40000000
INVALID_HANDLE = ctypes.c_void_p(-1).value
ERROR_IO_PENDING = 997

INPUT_KEYBOARD = 1
KEYEVENTF_KEYUP = 0x0002

k32 = ctypes.WinDLL("kernel32", use_last_error=True)
hid = ctypes.WinDLL("hid", use_last_error=True)
setupapi = ctypes.WinDLL("setupapi", use_last_error=True)
user32 = ctypes.WinDLL("user32", use_last_error=True)

k32.CreateFileW.restype = ctypes.c_void_p
k32.CreateEventW.restype = ctypes.c_void_p
setupapi.SetupDiGetClassDevsW.restype = ctypes.c_void_p


class GUID(ctypes.Structure):
    _fields_ = [
        ("Data1", wt.ULONG),
        ("Data2", wt.USHORT),
        ("Data3", wt.USHORT),
        ("Data4", ctypes.c_ubyte * 8),
    ]


class SP_DEVICE_INTERFACE_DATA(ctypes.Structure):
    _fields_ = [
        ("cbSize", wt.DWORD),
        ("InterfaceClassGuid", GUID),
        ("Flags", wt.DWORD),
        ("Reserved", ctypes.c_size_t),
    ]


class OVERLAPPED(ctypes.Structure):
    _fields_ = [
        ("Internal", ctypes.c_size_t),
        ("InternalHigh", ctypes.c_size_t),
        ("Offset", wt.DWORD),
        ("OffsetHigh", wt.DWORD),
        ("hEvent", ctypes.c_void_p),
    ]


class HIDP_CAPS(ctypes.Structure):
    _fields_ = [
        ("Usage", wt.USHORT),
        ("UsagePage", wt.USHORT),
        ("InputReportByteLength", wt.USHORT),
        ("OutputReportByteLength", wt.USHORT),
        ("FeatureReportByteLength", wt.USHORT),
        ("Reserved", wt.USHORT * 17),
        ("NumberLinkCollectionNodes", wt.USHORT),
        ("NumberInputButtonCaps", wt.USHORT),
        ("NumberInputValueCaps", wt.USHORT),
        ("NumberInputDataIndices", wt.USHORT),
        ("NumberOutputButtonCaps", wt.USHORT),
        ("NumberOutputValueCaps", wt.USHORT),
        ("NumberOutputDataIndices", wt.USHORT),
        ("NumberFeatureButtonCaps", wt.USHORT),
        ("NumberFeatureValueCaps", wt.USHORT),
        ("NumberFeatureDataIndices", wt.USHORT),
    ]


class KEYBDINPUT(ctypes.Structure):
    _fields_ = [
        ("wVk", wt.WORD),
        ("wScan", wt.WORD),
        ("dwFlags", wt.DWORD),
        ("time", wt.DWORD),
        ("dwExtraInfo", ctypes.c_size_t),
    ]


class MOUSEINPUT(ctypes.Structure):
    _fields_ = [
        ("dx", wt.LONG),
        ("dy", wt.LONG),
        ("mouseData", wt.DWORD),
        ("dwFlags", wt.DWORD),
        ("time", wt.DWORD),
        ("dwExtraInfo", ctypes.c_size_t),
    ]


class HARDWAREINPUT(ctypes.Structure):
    _fields_ = [
        ("uMsg", wt.DWORD),
        ("wParamL", wt.WORD),
        ("wParamH", wt.WORD),
    ]


class _INPUT_UNION(ctypes.Union):
    _fields_ = [
        ("mi", MOUSEINPUT),
        ("ki", KEYBDINPUT),
        ("hi", HARDWAREINPUT),
    ]


class INPUT(ctypes.Structure):
    _fields_ = [("type", wt.DWORD), ("u", _INPUT_UNION)]


def send_key(vk: int, down: bool) -> None:
    scan = user32.MapVirtualKeyW(vk, 0)
    inp = INPUT()
    inp.type = INPUT_KEYBOARD
    inp.u.ki.wVk = vk
    inp.u.ki.wScan = scan
    inp.u.ki.dwFlags = 0 if down else KEYEVENTF_KEYUP
    user32.SendInput(1, ctypes.byref(inp), ctypes.sizeof(INPUT))


def find_g29_path() -> str | None:
    hid_guid = GUID()
    hid.HidD_GetHidGuid(ctypes.byref(hid_guid))
    DIGCF_PRESENT = 0x02
    DIGCF_DEVICEINTERFACE = 0x10
    hinfo = setupapi.SetupDiGetClassDevsW(
        ctypes.byref(hid_guid), None, None, DIGCF_PRESENT | DIGCF_DEVICEINTERFACE
    )
    if not hinfo or hinfo == INVALID_HANDLE:
        return None
    try:
        idx = 0
        target = f"vid_{VENDOR_ID:04x}&pid_{PRODUCT_ID:04x}&mi_00"
        while True:
            did = SP_DEVICE_INTERFACE_DATA()
            did.cbSize = ctypes.sizeof(did)
            if not setupapi.SetupDiEnumDeviceInterfaces(
                ctypes.c_void_p(hinfo), None, ctypes.byref(hid_guid), idx, ctypes.byref(did)
            ):
                break
            idx += 1
            needed = wt.DWORD(0)
            setupapi.SetupDiGetDeviceInterfaceDetailW(
                ctypes.c_void_p(hinfo), ctypes.byref(did), None, 0, ctypes.byref(needed), None
            )
            if needed.value == 0:
                continue
            buf = ctypes.create_string_buffer(needed.value)
            cb = 8 if ctypes.sizeof(ctypes.c_void_p) == 8 else 6
            ctypes.memmove(buf, ctypes.byref(wt.DWORD(cb)), 4)
            if setupapi.SetupDiGetDeviceInterfaceDetailW(
                ctypes.c_void_p(hinfo), ctypes.byref(did), buf, needed, None, None
            ):
                path = ctypes.wstring_at(ctypes.addressof(buf) + 4)
                if target in path.lower():
                    return path
    finally:
        setupapi.SetupDiDestroyDeviceInfoList(ctypes.c_void_p(hinfo))
    return None


def main() -> None:
    log_path = os.path.join(os.path.dirname(os.path.abspath(__file__)), "g29-shifter-bridge.log")

    def log(msg: str) -> None:
        line = f"[{time.strftime('%Y-%m-%d %H:%M:%S')}] {msg}"
        print(line, flush=True)
        try:
            with open(log_path, "a", encoding="utf-8") as f:
                f.write(line + "\n")
        except OSError:
            pass

    send_key(CLUTCH_VK, False)
    for vk in PADDLE_KEY_MAP.values():
        send_key(vk, False)
    log(f"Starting G29 shifter, paddles & clutch bridge (clutch_usage=0x{CLUTCH_USAGE:02x})...")
    held_keys: set[int] = set()
    clutch_down = False
    last_gear_btn: int | None = None
    last_axis_log = 0.0

    def release_all() -> None:
        nonlocal clutch_down, last_gear_btn
        for vk in list(held_keys):
            send_key(vk, False)
            held_keys.discard(vk)
        send_key(CLUTCH_VK, False)
        clutch_down = False
        last_gear_btn = None

    try:
        while True:
            path = find_g29_path()
            if not path:
                release_all()
                log("G29 HID device not found; retrying in 2s...")
                time.sleep(2)
                continue

            h = k32.CreateFileW(
                path,
                GENERIC_READ,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                None,
                OPEN_EXISTING,
                FILE_FLAG_OVERLAPPED,
                None,
            )
            if not h or h == INVALID_HANDLE:
                log(f"CreateFileW failed (err={ctypes.get_last_error()}); retrying in 2s...")
                time.sleep(2)
                continue

            pp = ctypes.c_void_p()
            if not hid.HidD_GetPreparsedData(ctypes.c_void_p(h), ctypes.byref(pp)):
                log("HidD_GetPreparsedData failed; retrying in 2s...")
                k32.CloseHandle(ctypes.c_void_p(h))
                time.sleep(2)
                continue

            caps = HIDP_CAPS()
            hid.HidP_GetCaps(pp, ctypes.byref(caps))
            rlen = max(int(caps.InputReportByteLength), 13)
            ev = k32.CreateEventW(None, True, False, None)
            log(f"Connected to G29 ({rlen}-byte HID reports). Ready.")

            try:
                buf = (ctypes.c_ubyte * rlen)()
                read = wt.DWORD(0)
                while True:
                    k32.ResetEvent(ctypes.c_void_p(ev))
                    ov = OVERLAPPED()
                    ov.hEvent = ev
                    ok = k32.ReadFile(
                        ctypes.c_void_p(h), buf, rlen, ctypes.byref(read), ctypes.byref(ov)
                    )
                    if not ok:
                        err = ctypes.get_last_error()
                        if err != ERROR_IO_PENDING:
                            log(f"ReadFile error={err}; reconnecting...")
                            break
                        res = k32.WaitForSingleObject(ctypes.c_void_p(ev), 500)
                        if res == 0x102:  # WAIT_TIMEOUT
                            k32.CancelIo(ctypes.c_void_p(h))
                            continue
                        if res != 0:
                            log(f"WaitForSingleObject res={res}; reconnecting...")
                            k32.CancelIo(ctypes.c_void_p(h))
                            break
                        if not k32.GetOverlappedResult(
                            ctypes.c_void_p(h), ctypes.byref(ov), ctypes.byref(read), False
                        ):
                            log(f"GetOverlappedResult err={ctypes.get_last_error()}; reconnecting...")
                            break

                    raw = bytes(buf[: read.value])
                    if len(raw) < rlen:
                        continue

                    # Parse buttons (UsagePage 0x09)
                    usages = (wt.USHORT * 32)()
                    ulen = wt.ULONG(32)
                    st = hid.HidP_GetUsages(
                        0, 9, 0, usages, ctypes.byref(ulen), pp, raw, len(raw)
                    )
                    if st == 0x00110000:  # HIDP_STATUS_SUCCESS
                        btns = set(usages[: ulen.value])

                        # H-pattern shifter gates (mutually exclusive).
                        active_gear_btn = None
                        for b in btns:
                            if b in GEAR_KEY_MAP:
                                active_gear_btn = b
                                break

                        target_vk = GEAR_KEY_MAP.get(active_gear_btn) if active_gear_btn else None
                        for btn, vk in GEAR_KEY_MAP.items():
                            should_hold = vk == target_vk
                            if should_hold and vk not in held_keys:
                                send_key(vk, True)
                                held_keys.add(vk)
                            elif not should_hold and vk in held_keys:
                                send_key(vk, False)
                                held_keys.discard(vk)

                        if active_gear_btn != last_gear_btn:
                            last_gear_btn = active_gear_btn
                            if active_gear_btn is None:
                                log("Shifter -> Neutral")
                            else:
                                gear_name = "R" if active_gear_btn == 19 else str(active_gear_btn - 12)
                                log(f"Shifter -> Gear {gear_name} (btn {active_gear_btn} -> vk 0x{target_vk:02x})")

                        # Paddle shifters (independent, allows pressing both together to toggle manual).
                        for btn, vk in PADDLE_KEY_MAP.items():
                            pressed = btn in btns
                            if pressed and vk not in held_keys:
                                send_key(vk, True)
                                held_keys.add(vk)
                                label = "Shift UP" if btn == 5 else "Shift DOWN"
                                log(f"Paddle -> {label} (btn {btn} -> vk 0x{vk:02x})")
                            elif not pressed and vk in held_keys:
                                send_key(vk, False)
                                held_keys.discard(vk)

                        # Mode toggle: Big Red Dial Enter button (24) -> Numpad 9 (0x69).
                        toggle_pressed = MODE_TOGGLE_BTN in btns
                        if toggle_pressed and MODE_TOGGLE_VK not in held_keys:
                            send_key(MODE_TOGGLE_VK, True)
                            held_keys.add(MODE_TOGGLE_VK)
                            log(f"Mode toggle pressed (btn {MODE_TOGGLE_BTN} -> vk 0x{MODE_TOGGLE_VK:02x})")
                        elif not toggle_pressed and MODE_TOGGLE_VK in held_keys:
                            send_key(MODE_TOGGLE_VK, False)
                            held_keys.discard(MODE_TOGGLE_VK)

                        # Share button (9) -> F7 (0x76, First-Person toggle).
                        share_pressed = SHARE_TOGGLE_BTN in btns
                        if share_pressed and SHARE_TOGGLE_VK not in held_keys:
                            send_key(SHARE_TOGGLE_VK, True)
                            held_keys.add(SHARE_TOGGLE_VK)
                            log(f"Share pressed (btn {SHARE_TOGGLE_BTN} -> vk 0x{SHARE_TOGGLE_VK:02x} F7)")
                        elif not share_pressed and SHARE_TOGGLE_VK in held_keys:
                            send_key(SHARE_TOGGLE_VK, False)
                            held_keys.discard(SHARE_TOGGLE_VK)

                    # Read clutch pedal axis.
                    vals = {}
                    for name, usage in PEDAL_USAGES:
                        v = wt.ULONG(255)
                        if hid.HidP_GetUsageValue(0, 1, 0, usage, ctypes.byref(v), pp, raw, len(raw)) == 0x00110000:
                            vals[name] = (usage, v.value)

                    if CLUTCH_USAGE is None:
                        now = time.monotonic()
                        if now - last_axis_log >= 0.4 and any(val < 220 for _, val in vals.values()):
                            last_axis_log = now
                            parts = " ".join(f"{n}(0x{u:02x})={v}" for n, (u, v) in vals.items())
                            log(f"AXES: {parts}")
                    else:
                        for name, (usage, val) in vals.items():
                            if usage == CLUTCH_USAGE:
                                if not clutch_down and val <= CLUTCH_PRESS_AT:
                                    clutch_down = True
                                    send_key(CLUTCH_VK, True)
                                    held_keys.add(CLUTCH_VK)
                                    log(f"Clutch IN  ({name}={val} -> vk 0x{CLUTCH_VK:02x})")
                                elif clutch_down and val >= CLUTCH_RELEASE_AT:
                                    clutch_down = False
                                    send_key(CLUTCH_VK, False)
                                    held_keys.discard(CLUTCH_VK)
                                    log(f"Clutch OUT ({name}={val})")
            finally:
                release_all()
                k32.CloseHandle(ctypes.c_void_p(ev))
                hid.HidD_FreePreparsedData(pp)
                k32.CloseHandle(ctypes.c_void_p(h))
                time.sleep(1)
    except KeyboardInterrupt:
        release_all()
        log("Bridge stopped.")


if __name__ == "__main__":
    main()
