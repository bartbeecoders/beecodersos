# BeeCodersOs for the Raspberry Pi 3 Model B (see Docs/raspberry-pi-plan.html)
#   make -C pi            build the kernel      -> build/pi/kernel8.img
#   make -C pi image      the SD card image     -> build/pi/beecoders-pi.img
#   make -C pi sdfiles    the same files in a folder (build/pi/sdcard/), to
#                         copy onto a card that is already FAT32
#   make -C pi firmware   download the Raspberry Pi boot firmware (once, 3 MiB)
#   make -C pi run        boot in QEMU's Raspberry Pi 3B (serial console here;
#                         quit: Ctrl-A then X)
#   make -C pi check      all Pi tests: image tool, boot in QEMU, the card image
#
# The build number of the Pi kernel is pi/BUILD_NUMBER, bumped when a build
# sees changed sources; the OS version is the one in the main Makefile.

ROOT       := ..
OUT        := $(ROOT)/build/pi
OS_VERSION := $(shell sed -n 's/^OS_VERSION := //p' $(ROOT)/Makefile)
BUILD_NUMBER_FILE := BUILD_NUMBER
BUILD_STAMP := $(OUT)/.build-stamp
SOURCES    := $(shell find src -type f) $(ROOT)/kernel/src/font.rs build.rs linker.ld Cargo.toml
KERNEL_ELF := target/aarch64-unknown-none/release/beecoders_pi
KERNEL_IMG := $(OUT)/kernel8.img
IMAGE      := $(OUT)/beecoders-pi.img
PIIMAGE    := $(ROOT)/tools/piimage.py

# The firmware the Pi needs before any kernel runs (closed, from Raspberry Pi
# Ltd; its license allows passing it on for use on a Pi). Pinned to a release
# and checked against firmware.sha256.
FW_TAG     := 1.20260915
FW_URL     := https://raw.githubusercontent.com/raspberrypi/firmware/$(FW_TAG)/boot
FW_DIR     := $(OUT)/firmware
FW_FILES   := bootcode.bin start.elf fixup.dat LICENCE.broadcom bcm2710-rpi-3-b.dtb
FW_STAMP   := $(FW_DIR)/.checked-$(FW_TAG)-dtb

# This Pi's own settings (the link to beehive with its key: see README.md).
# The file is not in git; without it the card has an empty cmdline.txt.
CMDLINE    := $(wildcard cmdline.local.txt)

# qemu-system-aarch64 from the system, or the copy unpacked from the
# distribution's package under ~/.cache (see pi/README.md).
QEMU       := $(shell command -v qemu-system-aarch64 || echo $(HOME)/.cache/beecoders-pi/qemu/usr/bin/qemu-system-aarch64)

.PHONY: all image sdfiles firmware run check clean

all: $(KERNEL_IMG)

$(BUILD_STAMP): $(SOURCES)
	@mkdir -p $(OUT)
	@if [ -f $@ ]; then \
	   echo $$(( $$(cat $(BUILD_NUMBER_FILE)) + 1 )) > $(BUILD_NUMBER_FILE); \
	   echo "pi build number -> $$(cat $(BUILD_NUMBER_FILE))"; \
	 fi
	@touch $@

$(KERNEL_IMG): $(BUILD_STAMP)
	BEECODERS_VERSION=$(OS_VERSION) BEECODERS_PI_BUILD=$$(cat $(BUILD_NUMBER_FILE)) cargo build --release
	llvm-objcopy -O binary $(KERNEL_ELF) $@

firmware: $(FW_STAMP)

$(FW_STAMP): firmware.sha256
	@mkdir -p $(FW_DIR)
	@cd $(FW_DIR) && for f in $(FW_FILES); do \
	   [ -f $$f ] || { echo "downloading $$f"; curl -sfLO $(FW_URL)/$$f || exit 1; }; \
	 done
	cd $(FW_DIR) && sha256sum -c --quiet $(CURDIR)/firmware.sha256
	@touch $@

image: $(IMAGE)

$(IMAGE): $(KERNEL_IMG) $(FW_STAMP) config.txt $(PIIMAGE) $(CMDLINE)
	python3 $(PIIMAGE) create $@ --kernel $(KERNEL_IMG) --config config.txt --firmware $(FW_DIR) $(addprefix --cmdline ,$(CMDLINE))

sdfiles: $(KERNEL_IMG) $(FW_STAMP)
	@mkdir -p $(OUT)/sdcard
	cp $(addprefix $(FW_DIR)/,$(FW_FILES)) config.txt $(KERNEL_IMG) $(OUT)/sdcard/
	cat $(or $(CMDLINE),/dev/null) > $(OUT)/sdcard/cmdline.txt
	@echo "copy everything in $(OUT)/sdcard/ onto a FAT32 SD card"

run: $(KERNEL_IMG)
	$(QEMU) -M raspi3b -kernel $(KERNEL_IMG) -display none -monitor none \
	  -chardev stdio,id=serial0,mux=on,signal=off -serial chardev:serial0

check: $(IMAGE)
	python3 tests/test_piimage.py
	QEMU_PI=$(QEMU) PI_DTB=$(FW_DIR)/bcm2710-rpi-3-b.dtb python3 tests/boot_pi.py $(KERNEL_IMG) $(IMAGE)

clean:
	cargo clean
	rm -rf $(OUT)/kernel8.img $(OUT)/beecoders-pi.img $(OUT)/sdcard $(BUILD_STAMP)
