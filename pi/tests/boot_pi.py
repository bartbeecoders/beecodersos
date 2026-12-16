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

import hashlib
import hmac
import json
import os
import shutil
import socket
import subprocess
import sys
import tempfile
import threading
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

    def forget(self):
        """Drop what was printed so far (after output nobody typed for)."""
        time.sleep(0.4)
        while chunk := self.proc.stdout.read():
            self.seen += chunk
        if self.verbose:
            sys.stdout.write(self.seen.decode(errors="replace"))
        self.seen = b""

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


KEY = "abcde-fghij-kmnpq-rstuv"


class FakeHive(threading.Thread):
    """beehive's side of the link (tools/beehive/beehive.py), as much as the Pi
    needs: the proof, sealed lines, pongs. `connections` counts proofs that passed."""

    def __init__(self, key=KEY):
        super().__init__(daemon=True)
        self.key = key.replace("-", "").encode()
        self.server = socket.create_server(("127.0.0.1", 0))
        self.port = self.server.getsockname()[1]
        self.connections, self.refused, self.hello = 0, 0, None
        self.sock, self.lines, self.sent = None, [], 0
        self.start()

    def mac(self, key, text):
        return hmac.new(key, text.encode(), hashlib.sha256)

    def run(self):
        while True:
            sock, _ = self.server.accept()
            try:
                self.serve(sock)
            except (OSError, ValueError, KeyError, json.JSONDecodeError):
                pass
            self.sock = None
            sock.close()

    def serve(self, sock):
        reader = sock.makefile("rb")
        hello = json.loads(reader.readline())
        a, b = hello["nonce"], os.urandom(16).hex()
        sock.sendall(json.dumps({"type": "challenge", "nonce": b}).encode() + b"\n")
        auth = json.loads(reader.readline())
        if auth.get("mac") != self.mac(self.key, f"os {a} {b}").hexdigest():
            self.refused += 1
            return
        self.session = self.mac(self.key, f"session {a} {b}").digest()
        welcome = {"type": "welcome", "backend": "fake", "mac": self.mac(self.key, f"hive {b} {a}").hexdigest()}
        sock.sendall(json.dumps(welcome).encode() + b"\n")
        self.hello, self.sent, self.sock = hello, 0, sock
        self.connections += 1
        received = 0
        while line := reader.readline().decode().rstrip("\n"):
            received += 1
            mac, n, text = line.split(" ", 2)
            if int(n) != received or mac != self.mac(self.session, f"o {n} {text}").hexdigest()[:32]:
                raise ValueError("not genuine")
            message = json.loads(text)
            if message.get("type") == "ping":
                self.send({"type": "pong"})
            else:
                self.lines.append(message)

    def send(self, message, spoil=False):
        self.sent += 1
        text = json.dumps(message)
        mac = self.mac(self.session, f"h {self.sent} {text}").hexdigest()[:32]
        if spoil:
            text = text.replace("uptime", "reboot")
        self.sock.sendall(f"{mac} {self.sent} {text}\n".encode())

    def wait(self, condition, seconds=15):
        end = time.time() + seconds
        while not condition() and time.time() < end:
            time.sleep(0.05)
        return condition()

    def ask(self, rid, **request):
        """Send a request; its answers: (all text, the last message)."""
        self.send(dict(request, rid=rid))
        done = lambda: any(m.get("rid") == rid and m.get("done") for m in self.lines)
        if not self.wait(done):
            return "", {}
        mine = [m for m in self.lines if m.get("rid") == rid]
        return "".join(m.get("text", "") for m in mine), mine[-1]


def hive_tests(kernel, verbose):
    """The link to beehive: settings from the kernel command line (on the card:
    cmdline.txt, handed over in the device tree), and what the PC may do."""
    dtb = os.environ.get("PI_DTB", str(ROOT / "build/pi/firmware/bcm2710-rpi-3-b.dtb"))
    net = ("-netdev", "user,id=n", "-device", "usb-net,netdev=n", "-dtb", dtb)

    def boot(hive, more="", key=KEY):
        line = f"console=tty1 bee.hive=10.0.2.2:{hive.port} bee.name=pitest bee.key={key} {more}"
        m = Machine(kernel, verbose, net + ("-append", line))
        return m, m.read_until(PROMPT)

    hive = FakeHive()
    m, banner = boot(hive, "bee.control=on")
    try:
        check("the banner says the link is set up", 'beehive: not connected as "pitest"' in banner
              and "remote control: on" in banner, banner)
        check("the key is not shown", "abcde" not in banner and "abcde" not in m.command("beehive"), banner)
        check("the Pi connects and proves itself", hive.wait(lambda: hive.connections == 1), str(hive.refused))
        check("it says what it is", hive.hello and hive.hello.get("name") == "pitest"
              and hive.hello.get("build", "").startswith("pi"), str(hive.hello))
        text, last = hive.ask("r1", type="run", cmd="uptime\nbeehive", timeout=30)
        check("run: two commands, their output comes back", text.startswith("up 0 min ")
              and 'beehive: connected as "pitest"; connected 1 times' in text and last.get("done") is True, text)
        shown = m.read_until(PROMPT)
        check("the Pi's screen shows what the PC ran", "[from the PC] uptime" in shown
              and "[from the PC] beehive" in shown, shown)
        text, _ = hive.ask("r2", type="run", cmd="help")
        check("run: a longer answer", text.count("\n") == 11 and "  ping " in text, text)
        text, _ = hive.ask("r3", type="run", cmd="crash")
        check("crash is refused from afar", text.startswith("crash: only at the Pi itself"), text)
        text, _ = hive.ask("r4", type="run", cmd="beehive control off")
        check("the switch is refused from afar", text.strip() == "beehive control: only at the Pi itself", text)
        time.sleep(0.6)  # the status row is redrawn twice a second
        text, last = hive.ask("r5", type="screenshot", scale=0)
        check("the text on the screen", "[from the PC] crash" in text and "BeeCodersOs" in text.splitlines()[-1]
              and "beehive: yes" in text.splitlines()[-1], text)
        _, last = hive.ask("r6", type="screenshot", scale=4)
        check("a picture is refused with a reason", "text screen" in last.get("error", ""), str(last))
        _, last = hive.ask("r7", type="keys", keys="x")
        check("what the Pi cannot do is refused", "cannot do that yet" in last.get("error", ""), str(last))
        m.forget()
        check("the console still works", m.command("uptime").startswith("up 0 min"), "")
        # A line that was changed on the way: the Pi drops the connection
        # without doing what it says, and connects again.
        hive.send({"type": "run", "rid": "r8", "cmd": "uptime"}, spoil=True)
        check("a changed line ends the connection; a new one follows",
              hive.wait(lambda: hive.connections == 2), str(hive.connections))
        check("the changed line was not carried out", not any(m_.get("rid") == "r8" for m_ in hive.lines), "")
        m.forget()
        out = m.command("beehive")
        check("beehive tells it", "connected 2 times" in out and "7 requests from the PC" in out, out)
        # Switched off at the Pi: refused from then on.
        check("beehive control off at the Pi", m.command("beehive control off").startswith("remote control: off"), "")
        text, last = hive.ask("r9", type="run", cmd="uptime")
        check("then the PC is refused", "remote control is switched off" in last.get("error", "") and text == "", str(last))
        # Restart from afar: the answer comes first, then a new connection.
        m.forget()
        check("beehive control on at the Pi", m.command("beehive control on").startswith("remote control: on"), "")
        text, last = hive.ask("r10", type="run", cmd="reboot")
        check("reboot from afar answers first", text == "restarting\n" and last.get("done") is True, text)
    except AssertionError as e:
        check("beehive link", False, str(e))
    finally:
        m.close()

    # Without bee.control=on the link is there, but the PC may do nothing.
    hive = FakeHive()
    m, banner = boot(hive)
    try:
        check("control is off unless switched on", "remote control: off" in banner, banner)
        check("the Pi connects", hive.wait(lambda: hive.connections == 1), "")
        text, last = hive.ask("r1", type="run", cmd="uptime")
        check("run is refused", "remote control is switched off" in last.get("error", "") and text == "", str(last))
        _, last = hive.ask("r2", type="screenshot", scale=0)
        check("so is reading the screen", last.get("type") == "shot" and "switched off" in last.get("error", ""), str(last))
    except AssertionError as e:
        check("beehive link, control off", False, str(e))
    finally:
        m.close()

    # A wrong key: no link, and the Pi says why.
    hive = FakeHive()
    m, banner = boot(hive, "bee.control=on", key="zzzzz-zzzzz-zzzzz-zzzzz")
    try:
        check("a wrong key is refused", hive.wait(lambda: hive.refused >= 1) and hive.connections == 0, "")
        out = ""
        for _ in range(20):
            out = m.command("beehive")
            if "refused" in out:
                break
            time.sleep(0.5)
        check("the Pi says why", "not connected (refused: wrong key or name" in out, out)
    except AssertionError as e:
        check("beehive link, wrong key", False, str(e))
    finally:
        m.close()

    # Settings that are not complete: no link.
    m = Machine(kernel, verbose, net + ("-append", "console=tty1 bee.hive=10.0.2.2 bee.name=pitest"))
    try:
        banner = m.read_until(PROMPT)
        check("incomplete settings: no link", "beehive" not in banner
              and m.command("beehive").startswith("beehive: not set up. In cmdline.txt on the card:"), banner)
    except AssertionError as e:
        check("beehive link, incomplete settings", False, str(e))
    finally:
        m.close()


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
        check("self-tests pass at start", "self-tests: 17 passed, 0 failed" in banner, banner)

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
              all(c in out for c in ("help", "info", "usb", "layout", "net", "ping", "beehive", "uptime", "selftest", "crash", "reboot")), out)
        out = m.command("selftest")
        check("selftest lists every test", out.count("  ok    ") == 17 and "FAIL" not in out
              and "timer interrupts" in out and out.endswith("self-tests: 17 passed, 0 failed"), out)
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
        check("self-tests pass with devices", "self-tests: 17 passed, 0 failed" in banner, banner)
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
        # Frames of every length up to 200 bytes: also those that fill their
        # USB packets exactly (64, 128, 192 bytes) and need an ending.
        out = m.command("ping 10.0.2.2 sizes")
        check("pings of every size answer", out.endswith("187 of 187 answered"), out[-300:])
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

    hive_tests(kernel, verbose)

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
