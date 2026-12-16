#!/usr/bin/env python3
"""piimage: the SD card image of BeeCodersOs for the Raspberry Pi 3.

Card layout (MBR): one FAT16 partition (type 0x0C, bootable) from sector 2048,
with the Raspberry Pi firmware (bootcode.bin, start.elf, fixup.dat and its
license), config.txt and the kernel as kernel8.img. The firmware in the Pi's
ROM reads bootcode.bin from the first FAT partition; that loads start.elf,
which reads config.txt and starts kernel8.img.

Commands:
    piimage.py create IMG --kernel K --config C --firmware DIR [--cmdline FILE] [--size-mb 64]
    piimage.py list IMG                 the files on the card and their sizes
    piimage.py get IMG NAME OUT         copy a file out of the image

The FAT16 file system is written by tools/bootdisk.py's code, so no mtools
and no root rights are needed. The image is written to a file, never to a
device: put it on a card yourself (see pi/README.md).
"""

import argparse
import struct
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from bootdisk import SECTOR, Fat16Builder, Fat16Reader  # noqa: E402

START = 2048                # first sector of the partition (1 MiB aligned)
PART_TYPE = 0x0C            # what Raspberry Pi OS uses for its boot partition
# The device tree is there for one thing: with it the firmware hands the
# kernel the command line (cmdline.txt), which holds the Pi's settings.
FIRMWARE = ("bootcode.bin", "start.elf", "fixup.dat", "LICENCE.broadcom", "bcm2710-rpi-3-b.dtb")


def build(kernel: bytes, config: bytes, firmware: dict, size_mb: int = 64, cmdline: bytes = b"") -> bytes:
    """The whole card image. `firmware` is {file name: bytes}; `cmdline` is one
    line of settings for the kernel (see pi/README.md)."""
    cmdline = cmdline.strip()
    if b"\n" in cmdline or len(cmdline) > 1000:
        raise SystemExit("cmdline.txt is one line of at most 1000 characters")
    missing = [name for name in FIRMWARE if name not in firmware]
    if missing:
        raise SystemExit(f"firmware files missing: {', '.join(missing)}")
    sectors = size_mb * 2048 - START
    tree = {name: firmware[name] for name in FIRMWARE}
    tree["config.txt"] = config
    tree["cmdline.txt"] = cmdline + b"\n"
    tree["kernel8.img"] = kernel
    part = Fat16Builder(sectors, START).image(tree)
    mbr = bytearray(SECTOR)
    # status, CHS start (unused: LBA), type, CHS end, first sector, sectors
    struct.pack_into("<B3sB3sII", mbr, 446, 0x80, b"\xFE\xFF\xFF", PART_TYPE, b"\xFE\xFF\xFF", START, sectors)
    mbr[510:512] = b"\x55\xAA"
    return bytes(mbr) + bytes((START - 1) * SECTOR) + part


def read_tree(img: Path) -> dict:
    data = img.read_bytes()
    if data[510:512] != b"\x55\xAA":
        raise SystemExit(f"{img}: no partition table")
    _status, _chs, kind, _chs_end, start, sectors = struct.unpack_from("<B3sB3sII", data, 446)
    if kind != PART_TYPE:
        raise SystemExit(f"{img}: the first partition is not the Pi's boot partition")
    return Fat16Reader(data[start * SECTOR:(start + sectors) * SECTOR]).tree()


def cmd_create(args):
    firmware = {}
    for name in FIRMWARE:
        path = Path(args.firmware) / name
        if not path.is_file():
            raise SystemExit(f"{path}: missing (run: make -C pi firmware)")
        firmware[name] = path.read_bytes()
    out = Path(args.image)
    if out.is_block_device() or str(out).startswith("/dev/"):
        raise SystemExit("piimage writes image files only, never a device")
    image = build(Path(args.kernel).read_bytes(), Path(args.config).read_bytes(), firmware, args.size_mb,
                  Path(args.cmdline).read_bytes() if args.cmdline else b"")
    out.write_bytes(image)
    print(f"{out}: {len(image) >> 20} MiB card image, kernel {Path(args.kernel).stat().st_size} bytes"
          + (f", settings from {args.cmdline}" if args.cmdline else ", no settings (cmdline.txt is empty)"))


def cmd_list(args):
    for name, content in read_tree(Path(args.image)).items():
        print(f"{len(content):>9}  {name}")


def cmd_get(args):
    tree = read_tree(Path(args.image))
    if args.name not in tree:
        raise SystemExit(f"{args.name}: not in the image")
    Path(args.out).write_bytes(tree[args.name])


def main():
    p = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    sub = p.add_subparsers(dest="cmd", required=True)
    c = sub.add_parser("create")
    c.add_argument("image")
    c.add_argument("--kernel", required=True)
    c.add_argument("--config", required=True)
    c.add_argument("--firmware", required=True)
    c.add_argument("--size-mb", type=int, default=64)
    c.add_argument("--cmdline", help="a file with one line of settings for the kernel; it becomes cmdline.txt")
    c.set_defaults(fn=cmd_create)
    c = sub.add_parser("list")
    c.add_argument("image")
    c.set_defaults(fn=cmd_list)
    c = sub.add_parser("get")
    c.add_argument("image")
    c.add_argument("name")
    c.add_argument("out")
    c.set_defaults(fn=cmd_get)
    args = p.parse_args()
    args.fn(args)


if __name__ == "__main__":
    main()
