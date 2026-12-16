#!/usr/bin/env python3
"""Tests of tools/piimage.py: the card image has the layout the Pi's ROM
needs, and every file comes back out of it unchanged."""

import struct
import sys
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent.parent
sys.path.insert(0, str(ROOT / "tools"))
import piimage  # noqa: E402
from bootdisk import Fat16Reader  # noqa: E402

FIRMWARE = {
    "bootcode.bin": b"B" * 52_000,
    "start.elf": bytes(range(256)) * 12_000,   # 3 MiB, like the real one
    "fixup.dat": b"F" * 7_000,
    "LICENCE.broadcom": b"license text\n",
    "bcm2710-rpi-3-b.dtb": b"\xd0\x0d\xfe\xed" + b"D" * 30_000,
}
KERNEL = b"\x1f\x20\x03\xd5" * 7_001
CONFIG = b"arm_64bit=1\nkernel=kernel8.img\n"


class PiImage(unittest.TestCase):
    def setUp(self):
        self.image = piimage.build(KERNEL, CONFIG, FIRMWARE, size_mb=64)

    def test_partition_table(self):
        self.assertEqual(len(self.image), 64 << 20)
        self.assertEqual(self.image[510:512], b"\x55\xAA")
        status, _, kind, _, start, sectors = struct.unpack_from("<B3sB3sII", self.image, 446)
        self.assertEqual((status, kind, start), (0x80, 0x0C, 2048))
        self.assertEqual(start + sectors, len(self.image) // 512)
        # The other three entries are empty.
        self.assertEqual(self.image[462:510], bytes(48))

    def test_boot_sector(self):
        part = self.image[2048 * 512:]
        self.assertEqual(part[510:512], b"\x55\xAA")
        self.assertEqual(part[54:59], b"FAT16")
        hidden = struct.unpack_from("<I", part, 28)[0]
        self.assertEqual(hidden, 2048)

    def test_files_round_trip(self):
        tree = Fat16Reader(self.image[2048 * 512:]).tree()
        expected = dict(FIRMWARE, **{"config.txt": CONFIG, "kernel8.img": KERNEL, "cmdline.txt": b"\n"})
        self.assertEqual(set(tree), set(expected))
        for name, content in expected.items():
            self.assertEqual(tree[name], content, name)

    def test_names_the_firmware_looks_for(self):
        """The ROM and start.elf find files by their 8.3 names."""
        part = self.image[2048 * 512:]
        reader = Fat16Reader(part)
        root = part[reader.root_off:reader.root_off + reader.root_len]
        short = {sfn for _name, sfn, _attr, _cluster, _size, _off in reader.entries(root)}
        for sfn in (b"BOOTCODEBIN", b"START   ELF", b"FIXUP   DAT", b"CONFIG  TXT", b"KERNEL8 IMG"):
            self.assertIn(sfn, short)

    def test_settings_become_cmdline_txt(self):
        line = b"bee.hive=192.168.1.10 bee.name=pi bee.key=abcde-fghij-kmnpq-rstuv"
        image = piimage.build(KERNEL, CONFIG, FIRMWARE, cmdline=line + b"\n")
        tree = Fat16Reader(image[piimage.START * 512:]).tree()
        self.assertEqual(tree["cmdline.txt"], line + b"\n")
        for bad in (b"one\ntwo", b"x" * 1001):
            with self.assertRaises(SystemExit):
                piimage.build(KERNEL, CONFIG, FIRMWARE, cmdline=bad)

    def test_missing_firmware_is_an_error(self):
        firmware = dict(FIRMWARE)
        del firmware["start.elf"]
        with self.assertRaises(SystemExit):
            piimage.build(KERNEL, CONFIG, firmware)


if __name__ == "__main__":
    unittest.main()
