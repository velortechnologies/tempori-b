#!/bin/sh
# Independently assemble the EL1 page; never trust a matching source hash alone.
set -eu
cd "$(dirname "$0")/.."
export LC_ALL=C
sha256sum -c kernel/secondary-sources.sha256
triple=aarch64-unknown-none-softfloat
dir=target/secondary-check
mkdir -p "$dir"
prefix=${CROSS_COMPILE:-aarch64-linux-gnu-}
"${prefix}as" kernel/src/secondary/runtime.s -o "$dir/runtime.o"
"${prefix}readelf" -r "$dir/runtime.o" | grep -q 'There are no relocations'
test -z "$("${prefix}nm" -u "$dir/runtime.o")"
extract() { "${prefix}objcopy" -O binary -j "$1" "$2" "$3"; }
extract .secondary "$dir/runtime.o" "$dir/secondary.bin"
test "$(wc -c <"$dir/secondary.bin")" -eq 4096
sha256sum -c kernel/secondary.sha256
# rt-bench changes primary code and its layout, not the secondary ABI.
for target in qemu-virt bench rpi4; do
    board=$target
    features=smp
    if [ "$target" = bench ]; then board=qemu-virt; features=smp,rt-bench; fi
    RTOS_BOARD="$board" cargo build --locked --target-dir "$dir/build" -p kernel --release --features "$features" --target "$triple"
    elf="$dir/build/$triple/release/kernel"
    extract .secondary "$elf" "$dir/$target.bin"
    extract .text "$elf" "$dir/$target.text"
    cmp "$dir/secondary.bin" "$dir/$target.bin"
done
if cmp -s "$dir/bench.text" "$dir/qemu-virt.text"; then echo 'primary variation had no effect' >&2; exit 1; fi
sha256sum "$dir"/*.bin
