#!/usr/bin/env python3
"""Emit a fixed gamepad-only sequence for a dedicated headless Linux worker.

Requires evdev, write access to /dev/uinput and access to the new event
device. Run the application as a normal user. Never run on an active desktop
since other applications could receive gamepad events.
"""
import os
import time

from evdev import AbsInfo, UInput, ecodes as ec


def run():
    # Web standard order, including hat directions and both analog triggers.
    sticks = [ec.ABS_X, ec.ABS_Y, ec.ABS_RX, ec.ABS_RY]
    triggers = [ec.ABS_Z, ec.ABS_RZ]
    hats = [ec.ABS_HAT0X, ec.ABS_HAT0Y]
    buttons = [ec.BTN_SOUTH, ec.BTN_EAST, ec.BTN_WEST, ec.BTN_NORTH,
               ec.BTN_TL, ec.BTN_TR, ec.BTN_SELECT, ec.BTN_START, ec.BTN_THUMBL,
               ec.BTN_THUMBR, ec.BTN_MODE]
    axes = [(code, AbsInfo(0, -32768, 32767, 0, 512, 0)) for code in sticks]
    axes += [(code, AbsInfo(0, 0, 255, 0, 0, 0)) for code in triggers]
    axes += [(code, AbsInfo(0, -1, 1, 0, 0, 0)) for code in hats]
    name = "Ink virtual QA gamepad"
    with UInput({ec.EV_KEY: buttons, ec.EV_ABS: axes}, name=name,
                vendor=0x1209, product=0x3415, version=1) as pad:
        time.sleep(.5)
        # A privileged lab helper can hand only its new pad to the original
        # tester. No device path or child process is supplied by the caller.
        if os.geteuid() == 0 and "SUDO_UID" in os.environ:
            if pad.device.name != name:
                raise RuntimeError("unexpected virtual input device")
            os.fchown(pad.device.fd, int(os.environ["SUDO_UID"]), -1)

        def sequence(kind, code, *values):
            for value in values:
                pad.write(kind, code, value)
                pad.syn()
                time.sleep(.11)

        print("ready", flush=True)
        time.sleep(1)
        for axis in sticks:
            sequence(ec.EV_ABS, axis, 32767, 0, -32768, 0)
        for code in buttons[:6]:
            sequence(ec.EV_KEY, code, 1, 0)
        for axis in triggers:
            sequence(ec.EV_ABS, axis, 128, 255, 0)
        for code in buttons[6:10]:
            sequence(ec.EV_KEY, code, 1, 0)
        for axis in reversed(hats):
            sequence(ec.EV_ABS, axis, -1, 0, 1, 0)
        sequence(ec.EV_KEY, ec.BTN_MODE, 1, 0)
        time.sleep(3)


if __name__ == "__main__":
    run()
