# BeeCodersOs for the Raspberry Pi 3 Model B

A small 64-bit ARM kernel for the Pi that will run the microduck robot. The
plan, phase by phase: `Docs/raspberry-pi-plan.html`. This is phase R0: it
starts, prints on the serial console and on HDMI, blinks the activity LED and
takes the commands `help`, `info`, `uptime` and `reboot`.

It works on a real Pi 3B (flashed and started on 15 December 2026) and in
QEMU's Raspberry Pi 3B, where the tests run.

```sh
make -C pi           # build the kernel -> build/pi/kernel8.img
make -C pi image     # the SD card image -> build/pi/beecoders-pi.img (64 MiB)
make -C pi sdfiles   # the same files in build/pi/sdcard/, for a card that is already FAT32
make -C pi run       # boot in QEMU, serial console in this terminal (quit: Ctrl-A then X)
make -C pi check     # the Pi's tests: image tool + boot in QEMU (serial and HDMI picture)
```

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
  src/boot.s        entry from the firmware: one core, EL2 -> EL1, stack, .bss, exception vectors
  src/main.rs       kmain, panic and exception reports
  src/mmio.rs       device registers (BCM2837 at 0x3F000000)
  src/uart.rs       serial console (PL011, header pins 8 and 10, 115200 baud)
  src/mailbox.rs    messages to the firmware: clocks, board facts, picture, LED
  src/fb.rs         text on HDMI (1280x720, the PC kernel's font, twice as large)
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
