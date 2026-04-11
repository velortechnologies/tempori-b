# Minimal C UART probe for Pi 5 — raw image @ 0x80000 (`probe.img`).
# `make -C experiments/pi-c-probe probe` or `just pi5-c-probe` from repo root.

PROG := probe
OBJS := start.o probe.o

TRIPLE := aarch64-unknown-none

CLANG := clang
SYSROOT := $(shell rustc --print sysroot 2>/dev/null)
RUST_HOST := $(strip $(shell rustc -vV 2>/dev/null | sed -n 's/^host: //p'))
RUST_LLVM_BIN := $(SYSROOT)/lib/rustlib/$(RUST_HOST)/bin
RUST_LLD := $(RUST_LLVM_BIN)/rust-lld
RUST_OBJCOPY := $(RUST_LLVM_BIN)/rust-objcopy

ifneq (,$(shell command -v aarch64-linux-gnu-gcc 2>/dev/null))
  CC := aarch64-linux-gnu-gcc
  OBJCOPY ?= aarch64-linux-gnu-objcopy
else ifneq (,$(shell command -v aarch64-none-elf-gcc 2>/dev/null))
  CC := aarch64-none-elf-gcc
  OBJCOPY ?= aarch64-none-elf-objcopy
else
  CC := $(CLANG) --target=$(TRIPLE)
  OBJCOPY ?= $(RUST_OBJCOPY)
endif

CFLAGS := -ffreestanding -fno-builtin -fno-pie -fno-stack-protector \
	-fno-exceptions -fno-unwind-tables -fno-asynchronous-unwind-tables \
	-O2 -Wall -Wextra -Werror -std=c11

LDFLAGS_GCC := -T link.ld -nostdlib -static -ffreestanding -Wl,--build-id=none

.PHONY: all probe clean

all: probe

probe: $(PROG).img

$(PROG).img: $(PROG).elf
	$(OBJCOPY) -O binary $< $@

$(PROG).elf: $(OBJS) link.ld
	@if echo "$(CC)" | grep -q clang; then \
		$(RUST_LLD) -flavor gnu -nostdlib -static -T link.ld $(OBJS) -o $@; \
	else \
		$(CC) $(LDFLAGS_GCC) -o $@ $(OBJS); \
	fi

start.o: start.S
	$(CC) $(CFLAGS) -c $< -o $@

probe.o: probe.c
	$(CC) $(CFLAGS) -c $< -o $@

clean:
	rm -f $(OBJS) $(PROG).elf $(PROG).img
