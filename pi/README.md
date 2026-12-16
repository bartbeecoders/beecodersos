# BeeCodersOs for the Raspberry Pi 3 Model B

A small 64-bit ARM kernel for the Pi that will run the microduck robot. The
plan, phase by phase: `Docs/raspberry-pi-plan.html`. Phases R0 and R1 are
built: it starts, switches memory management (MMU, caches) and interrupts on,
runs its self-tests, prints on the serial console and on HDMI (with a clock in
the bottom row), blinks the activity LED and takes the commands `help`,
`info`, `usb`, `layout`, `net`, `ping`, `beehive`, `uptime`, `selftest`, `crash`
and `reboot`, typed on a USB keyboard (plugged in before power on; Belgian layout
unless `layout us`) or on the serial console. With a network cable it asks
for an address (DHCP) and answers pings.

All of this works on a real Pi 3B (16 December 2026, build 28), and in QEMU's
Raspberry Pi 3B, where the tests run. Two parts only the real board tests, and
both work there: a keyboard behind the Pi's own hub is reached through split
transactions, which QEMU's hub does not use; and the Pi's Ethernet chip, which
QEMU does not have (its tests use a CDC Ethernet adapter). On the board the PC
ran commands through beehive, and `ping GATEWAY sizes` answered 187 of 187.

```sh
make -C pi           # build the kernel -> build/pi/kernel8.img
make -C pi image     # the SD card image -> build/pi/beecoders-pi.img (64 MiB)
make -C pi sdfiles   # the same files in build/pi/sdcard/, for a card that is already FAT32
make -C pi run       # boot in QEMU, serial console in this terminal (quit: Ctrl-A then X)
make -C pi check     # the Pi's tests: image tool + boot in QEMU (serial and HDMI picture)
```

## The PC reaches the Pi (beehive)

With settings on the card the Pi connects to beehive on the PC, and
`tools/beectl.py run pi "COMMAND"` runs a command on it, `tools/beectl.py text pi`
shows the text on its screen. On the PC, once:

```sh
uv run tools/beehive/beehive.py pair pi      # prints a key
echo "bee.hive=PC-ADDRESS bee.name=pi bee.key=KEY bee.control=on" > pi/cmdline.local.txt
make -C pi image                             # the card gets it as cmdline.txt
uv run tools/beehive/beehive.py --backend fake --listen PC-ADDRESS:4560
```

`pi/cmdline.local.txt` is not in git (it holds the key). The firmware hands
the line to the kernel in the device tree. Without `bee.control=on` the link
is there but the PC may do nothing; `beehive control on|off`, typed at the Pi
itself, changes that until the next start. `crash` and that switch are
refused from afar. The link is not encrypted (every line is signed): for
your own network.

## On the card

```sh
lsblk                # find the card by its size, e.g. sdc; everything on it is erased
sudo dd if=build/pi/beecoders-pi.img of=/dev/sdX bs=4M conv=fsync status=progress
```

Power on with an HDMI monitor: a coloured square (the firmware), then the
screen in `expected-screen.png`, and the green LED blinks once a second.

To type commands: a USB-to-serial adapter at **3.3 V** (never 5 V), GND to
pin 6, the adapter's RX to pin 8, its TX to pin 10, then
`picocom -b 115200 /dev/ttyUSB0`.

## What is needed on the PC

- Rust with the target `aarch64-unknown-none` (`rust-toolchain.toml` asks for it),
  `llvm-objcopy`, Python 3.11+
- `curl`, once: `make -C pi firmware` downloads `bootcode.bin`, `start.elf` and
  `fixup.dat` (closed firmware from Raspberry Pi Ltd, release 1.20260915) and
  checks them against `firmware.sha256`. They are not in this repository.
- For `run` and `check`: `qemu-system-aarch64`, from the system
  (`sudo pacman -S qemu-system-aarch64`) or unpacked from that package into
  `~/.cache/beecoders-pi/qemu/` (the Makefile looks in both places).

## Files

```
pi/
  src/boot.s        entry from the firmware: one core, EL2 -> EL1, stack, .bss; exception
                    vectors that save a frame (interrupts return, faults report)
  src/main.rs       kmain, panic and exception reports
  src/mmu.rs        page tables: cached OS memory, uncached screen, device registers, no page 0
  src/irq.rs        interrupts: the 100 Hz timer tick, the UART
  src/heap.rs       the kernel heap (end of the kernel to 64 MiB)
  src/selftest.rs   self-tests, run at every start and by `selftest`
  src/dwc2.rs       the USB controller (DWC2, host side): start, root port, control and
                    interrupt and bulk transfers, split transactions
  src/ethernet.rs   the network card on USB: the Pi's chip (LAN9514) and CDC Ethernet
  src/net.rs        card <-> the PC's network stack (beenet): DHCP, ping
  src/hive.rs       the link to beehive on the PC: the PC runs commands here
  src/dtb.rs        the kernel command line (cmdline.txt) out of the device tree
  src/keys.rs       the USB keyboard: reports -> scancodes -> characters (with
                    kernel/src/layouts.rs, the PC kernel's layouts)
  src/usbhost.rs    USB: addresses, descriptors, hubs, the list `usb` shows
                    (with kernel/src/usb.rs, the PC kernel's controller-independent part)
  src/mmio.rs       device registers (BCM2837 at 0x3F000000)
  src/uart.rs       serial console (PL011, header pins 8 and 10, 115200 baud; receives by interrupt)
  src/mailbox.rs    messages to the firmware: clocks, board facts, picture, LED
  src/fb.rs         text on HDMI (1280x720, the PC kernel's font, twice as large; 21 rows + status row)
  src/console.rs    print!/println! to serial and screen
  src/gpio.rs       pin functions and pull resistors
  src/timer.rs      time from the CPU's counter
  src/board.rs      board name, memory, CPU, activity LED, reboot
  src/shell.rs      banner and the command line
  linker.ld         loaded at 0x80000
  config.txt        the firmware's settings: 64-bit, kernel8.img
  firmware.sha256   the firmware files that go on the card
  tests/            test_piimage.py (card image), boot_pi.py (boot in QEMU)
tools/piimage.py    builds and reads the card image
```
