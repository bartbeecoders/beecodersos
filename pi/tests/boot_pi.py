#!/usr/bin/env python3
"""Boot test of BeeCodersOs for the Raspberry Pi: starts the kernel in QEMU's
Raspberry Pi 3B, types commands on the serial console, checks the answers and
the picture on the (emulated) HDMI screen.

    boot_pi.py KERNEL8_IMG [CARD_IMG] [-v]

With CARD_IMG it also checks that the card image holds exactly this kernel.
QEMU does not run the Pi's own firmware (bootcode.bin, start.elf): that part
of the start-up can only be tried on a real board.

Needs qemu-system-aarch64 (path in $QEMU_PI, else from PATH).
"""

import json
import os
import shutil
import socket
import subprocess
import sys
import tempfile
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent.parent
PROMPT = b"bee:pi$ "
TIMEOUT = 20


class Machine:
    def __init__(self, kernel: Path, verbose: bool, extra: tuple = ()):
        self.verbose = verbose
        self.dir = tempfile.mkdtemp(prefix="beepi-")
        self.qmp_path = os.path.join(self.dir, "qmp")
        qemu = os.environ.get("QEMU_PI") or shutil.which("qemu-system-aarch64")
        if not qemu or not Path(qemu).exists():
            sys.exit("boot_pi: qemu-system-aarch64 not found (see pi/README.md)")
        self.proc = subprocess.Popen(
            [qemu, "-M", "raspi3b", "-kernel", str(kernel), "-display", "none", "-monitor", "none",
             "-serial", "stdio", "-no-reboot", "-qmp", f"unix:{self.qmp_path},server=on,wait=off",
             *extra],
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, bufsize=0)
        os.set_blocking(self.proc.stdout.fileno(), False)
        self.seen = b""

    def read_until(self, marker: bytes) -> str:
        """Everything printed up to and including `marker`."""
        end = time.time() + TIMEOUT
        while marker not in self.seen:
            if time.time() > end:
                raise AssertionError(f"timeout waiting for {marker!r}; got:\n{self.seen.decode(errors='replace')}")
            chunk = self.proc.stdout.read()
            if chunk:
                self.seen += chunk
                if self.verbose:
                    sys.stdout.write(chunk.decode(errors="replace"))
                    sys.stdout.flush()
            elif self.proc.poll() is not None:
                raise AssertionError(f"QEMU ended; got:\n{self.seen.decode(errors='replace')}")
            else:
                time.sleep(0.02)
        at = self.seen.index(marker) + len(marker)
        out, self.seen = self.seen[:at], self.seen[at:]
        return out.decode(errors="replace").replace("\r", "")

    def command(self, text: str) -> str:
        """Type a command; its output, without the echo and the next prompt."""
        self.proc.stdin.write(text.encode() + b"\r")
        out = self.read_until(PROMPT)
        return out[len(text):].removesuffix(PROMPT.decode()).strip("\n")

    def qmp(self, *commands):
        s = socket.socket(socket.AF_UNIX)
        s.settimeout(TIMEOUT)
        s.connect(self.qmp_path)
        f = s.makefile("rw")
        f.readline()  # greeting
        for cmd in ({"execute": "qmp_capabilities"}, *commands):
            f.write(json.dumps(cmd) + "\n")
            f.flush()
            while True:
                answer = json.loads(f.readline())
                if "error" in answer:
                    raise AssertionError(f"QMP: {answer}")
                if "return" in answer:
                    break
        s.close()

    def screenshot(self, path: Path):
        self.qmp({"execute": "screendump", "arguments": {"filename": str(path), "format": "ppm"}})

    def press(self, *keys: str):
        """Press keys of the emulated USB keyboard, one after the other
        (QEMU key names: by position on a US keyboard). A key with "shift-"
        in front is pressed with Shift held."""
        for key in keys:
            names = key.split("-")
            self.qmp({"execute": "send-key", "arguments": {
                "keys": [{"type": "qcode", "data": n} for n in names], "hold-time": 40}})
            time.sleep(0.12)

    def close(self):
        if self.proc.poll() is None:
            self.proc.kill()
        self.proc.wait()
        shutil.rmtree(self.dir, ignore_errors=True)


def read_ppm(path: Path):
    data = path.read_bytes()
    fields, pos = [], 0
    while len(fields) < 4:
        end = pos
        while not data[end:end + 1].isspace():
            end += 1
        fields.append(data[pos:end])
        pos = end + 1
    assert fields[0] == b"P6", fields
    return int(fields[1]), int(fields[2]), data[pos:]


def check(name: str, ok: bool, detail: str = ""):
    print(f"  {'ok  ' if ok else 'FAIL'} {name}" + (f": {detail}" if detail and not ok else ""))
    if not ok:
        check.failed += 1


check.failed = 0


def main():
    args = [a for a in sys.argv[1:] if a != "-v"]
    verbose = "-v" in sys.argv
    if not args:
        sys.exit(__doc__)
    kernel = Path(args[0])
    m = Machine(kernel, verbose)
    try:
        banner = m.read_until(PROMPT)
        check("banner names the OS", "BeeCodersOs" in banner and "for Raspberry Pi" in banner, banner)
        check("board recognised", "board:  Raspberry Pi 3 Model B (revision a02082)" in banner, banner)
        check("memory and heap reported", "memory: 9" in banner and "MiB for the OS; heap" in banner
              and "of 63 MiB" in banner, banner)
        check("EL2 to EL1, MMU on", "Cortex-A53, started at EL2, running at EL1, MMU and caches on" in banner, banner)
        check("screen found", "screen: 1280x720, 80 columns x 21 rows" in banner, banner)
        check("USB controller found, nothing on it",
              "usb:    DWC2 controller 2.94a, 8 channels\n  nothing plugged in\n" in banner, banner)
        check("self-tests pass at start", "self-tests: 15 passed, 0 failed" in banner, banner)

        # The HDMI picture, before more lines scroll the banner away: the size
        # we asked for, the background colour, and text in the banner's two colours.
        shot = ROOT / "build" / "pi" / "screen.ppm"
        m.screenshot(shot)
        w, h, pixels = read_ppm(shot)
        check("screen is 1280x720", (w, h) == (1280, 720), f"{w}x{h}")
        colours = {}
        for i in range(0, len(pixels), 3):
            c = pixels[i:i + 3]
            colours[c] = colours.get(c, 0) + 1
        background, text, honey = bytes((0x15, 0x14, 0x0F)), bytes((0xEC, 0xE8, 0xDE)), bytes((0xE9, 0xB0, 0x4F))
        check("background fills most of the screen", colours.get(background, 0) > w * h * 0.8, str(len(colours)))
        check("text is drawn", colours.get(text, 0) > 5000, str(colours.get(text, 0)))
        check("the banner line is honey coloured", colours.get(honey, 0) > 1000, str(colours.get(honey, 0)))
        check("no other colours", set(colours) <= {background, text, honey}, str(len(colours)))
        # The status row (the last 32 lines above the 8 at the bottom): a
        # clock in honey, driven by the timer interrupt.
        status = lambda px: px[(8 + 21 * 32) * w * 3:(8 + 22 * 32) * w * 3]
        first = status(pixels)
        check("status row is drawn in honey", honey in {first[i:i + 3] for i in range(0, len(first), 3)})
        time.sleep(1.2)
        m.screenshot(shot)
        check("the status row's clock runs", status(read_ppm(shot)[2]) != first)

        out = m.command("help")
        check("help lists the commands",
              all(c in out for c in ("help", "info", "usb", "layout", "net", "ping", "uptime", "selftest", "crash", "reboot")), out)
        out = m.command("selftest")
        check("selftest lists every test", out.count("  ok    ") == 15 and "FAIL" not in out
              and "timer interrupts" in out and out.endswith("self-tests: 15 passed, 0 failed"), out)
        out = m.command("info")
        check("info repeats the board", "Raspberry Pi 3 Model B" in out and "screen:" in out, out)
        out = m.command("uptime")
        check("uptime answers", out.startswith("up 0 min "), out)
        out = m.command("nonsense arg")
        check("unknown command is reported", out == "nonsense: no such command (try help)", out)
        out = m.command("")
        check("empty line gives a new prompt", out == "", out)
        # Backspace: "infx", erase the x, add "o".
        m.proc.stdin.write(b"infx\x7fo\r")
        out = m.read_until(PROMPT)
        check("backspace edits the line", "board:" in out, out)

        # By now the 22 rows are full and the screen has scrolled.
        for _ in range(12):
            m.command("uptime")
        scrolled = ROOT / "build" / "pi" / "screen-scrolled.ppm"
        m.screenshot(scrolled)
        _w, _h, pixels = read_ppm(scrolled)
        after = {pixels[i:i + 3] for i in range(0, len(pixels), 3)}
        check("still only our colours after scrolling", after == {background, text, honey}, str(len(after)))
        top_row = pixels[8 * w * 3:(8 + 32) * w * 3]
        check("scrolling moved the honey banner off the top row",
              honey not in {top_row[i:i + 3] for i in range(0, len(top_row), 3)})
        last_row = pixels[(8 + 20 * 32) * w * 3:(8 + 21 * 32) * w * 3]
        check("the prompt is on the last text row", text in {last_row[i:i + 3] for i in range(0, len(last_row), 3)})
        check("the status row stayed", honey in {p[i:i + 3] for p in [status(pixels)] for i in range(0, len(p), 3)})

        # Many bytes at once (more than the UART's FIFO holds at a time)
        # arrive whole through the interrupt's buffer.
        long_line = "nonsense " + "x" * 100
        out = m.command(long_line)
        check("a long line typed at once arrives whole", out == "nonsense: no such command (try help)", out)

        # `reboot` resets the board; QEMU runs with -no-reboot, so it ends.
        m.proc.stdin.write(b"reboot\r")
        m.read_until(b"restarting")
        try:
            m.proc.wait(timeout=TIMEOUT)
            check("reboot resets the board", True)
        except subprocess.TimeoutExpired:
            check("reboot resets the board", False, "QEMU still runs")
    except AssertionError as e:
        check("boot", False, str(e))
    finally:
        m.close()

    # With USB devices: a hub on the root port, a keyboard and a mouse on
    # its ports 1 and 3 (QEMU's hub is full speed, the Pi's own is high speed).
    m = Machine(kernel, verbose, ("-nic", "none", "-device", "usb-hub,bus=usb-bus.0,port=1",
                                  "-device", "usb-kbd,bus=usb-bus.0,port=1.1",
                                  "-device", "usb-mouse,bus=usb-bus.0,port=1.3"))
    try:
        banner = m.read_until(PROMPT)
        tree = ("usb:    DWC2 controller 2.94a, 8 channels\n"
                "  port 1: 0409:55aa hub, full speed, 8 ports\n"
                "    port 1: 0627:0001 keyboard, full speed: in use\n"
                "    port 3: 0627:0001 mouse, full speed\n"
                "  keyboard: 0 reports, 0 errors\n")
        check("hub, keyboard and mouse are listed at start", tree in banner, banner)
        check("the start-up screen says how to type", "Type help: on a USB keyboard (layout be)" in banner, banner)
        # Typing on the USB keyboard, behind the hub. The layout is Belgian:
        # the key that is Q on a US keyboard types a.
        m.press("q", "ret")
        out = m.read_until(PROMPT)
        check("a key typed on the USB keyboard arrives (Belgian layout)", "a: no such command" in out, out)
        out = m.command("layout us")
        check("layout us", out == "keyboard layout: us (English (US))", out)
        m.press("h", "e", "l", "x", "backspace", "p", "ret")
        out = m.read_until(PROMPT)
        check("help typed on the USB keyboard, with a correction", "  reboot   restart the board" in out, out)
        m.press("shift-n", "o", "ret")
        out = m.read_until(PROMPT)
        check("Shift gives a capital", "No: no such command" in out, out)
        check("layout xx lists the layouts", m.command("layout xx").startswith("layouts: us, be"), "")
        out = m.command("usb")
        check("usb counts the keyboard's reports", "keyboard: " in out and "0 reports" not in out
              and ", 0 errors" in out, out)
        check("self-tests pass with devices", "self-tests: 15 passed, 0 failed" in banner, banner)
    except AssertionError as e:
        check("usb devices", False, str(e))
    finally:
        m.close()

    # A device straight on the root port (QEMU's keyboard talks high speed
    # there, and full speed behind the full-speed hub).
    m = Machine(kernel, verbose, ("-nic", "none", "-device", "usb-kbd,bus=usb-bus.0,port=1"))
    try:
        banner = m.read_until(PROMPT)
        check("a keyboard on the root port is listed",
              "  port 1: 0627:0001 keyboard, high speed: in use\n" in banner, banner)
        m.command("layout us")
        m.press("u", "p", "t", "i", "m", "e", "ret")
        out = m.read_until(PROMPT)
        check("typing works on the root port too", "up 0 min" in out, out)
    except AssertionError as e:
        check("usb root device", False, str(e))
    finally:
        m.close()

    # The network: QEMU's USB network adapter (CDC Ethernet; the Pi's own
    # chip is not emulated) on QEMU's built-in network, which gives
    # 10.0.2.15 by DHCP and answers pings at 10.0.2.2.
    m = Machine(kernel, verbose, ("-netdev", "user,id=n", "-device", "usb-net,netdev=n"))
    try:
        banner = m.read_until(PROMPT)
        check("the network adapter is listed and in use", "0525:a4a2 network adapter, full speed: in use\n" in banner, banner)
        out = ""
        for _ in range(20):
            out = m.command("net")
            if "address: 10." in out:
                break
            time.sleep(0.5)
        check("an address by DHCP", "address: 10.0.2.15/24 (address from DHCP)" in out
              and "gateway: 10.0.2.2" in out and "cable:   connected" in out, out)
        check("net names the card and counts frames", "card:    USB Ethernet adapter (CDC)\nframes:  " in out
              and " 0 errors" in out, out)
        out = m.command("ping 10.0.2.2")
        check("ping the gateway: 4 of 4", out.count("reply from 10.0.2.2: ") == 4 and out.endswith("4 of 4 answered"), out)
        out = m.command("ping 10.0.2.99")
        check("ping an address nobody has", out == "ping: unreachable", out)
        check("ping without an address explains itself", m.command("ping").startswith("ping ADDRESS"), "")
        check("ping with nonsense explains itself", m.command("ping 1.2.3").startswith("ping ADDRESS"), "")
        shot = ROOT / "build" / "pi" / "screen-net.ppm"
        m.command("")
        time.sleep(0.6)
        m.screenshot(shot)
        check("a screenshot with the network up", read_ppm(shot)[0] == 1280)
    except AssertionError as e:
        check("network", False, str(e))
    finally:
        m.close()

    # Without a card: net and ping say so.
    m = Machine(kernel, verbose, ("-nic", "none"))
    try:
        m.read_until(PROMPT)
        check("net without a card", m.command("net") == "card:    none", "")
        check("ping without a card", m.command("ping 10.0.2.2") == "ping: no network card", "")
    except AssertionError as e:
        check("no network card", False, str(e))
    finally:
        m.close()

    # A second start: a null pointer read is reported, with registers, and
    # the OS stops (no prompt follows).
    m = Machine(kernel, verbose)
    try:
        m.read_until(PROMPT)
        m.proc.stdin.write(b"crash\r")
        out = m.read_until(b"sp  ")
        check("reading address 0 is a data abort", "CPU exception: data abort" in out and "The OS stopped." in out, out)
        check("the report names the fault address", "fault address 0x0" in out and "Vector 4," in out, out)
        check("the report shows the registers", all(f"x{i:<2} " in out for i in range(31)), out)
        time.sleep(0.5)
        rest = m.proc.stdout.read() or b""
        check("no prompt after the report", PROMPT not in rest, rest.decode(errors="replace"))
    except AssertionError as e:
        check("crash report", False, str(e))
    finally:
        m.close()

    if len(args) > 1:
        sys.path.insert(0, str(ROOT / "tools"))
        import piimage
        tree = piimage.read_tree(Path(args[1]))
        check("card image holds this kernel", tree.get("kernel8.img") == kernel.read_bytes())
        check("card image holds the firmware and config.txt",
              all(tree.get(n) for n in ("bootcode.bin", "start.elf", "fixup.dat", "config.txt")), str(list(tree)))

    print("pi boot test:", "FAILED" if check.failed else "passed")
    sys.exit(1 if check.failed else 0)


if __name__ == "__main__":
    main()
