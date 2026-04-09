# rtos — stage 0 (QEMU `virt`, aarch64)

Hard-real-time path **stage 0**: EL1 kernel, **vector table**, **GPR IRQ frame**, **GICv3** +
**generic timer**, **PL011** proof (`'.'` every tick). Built in **Rust (2024 edition)** with a
`no_std` **`kernel`** crate.

## Requirements

- Rust stable with `rustup target add aarch64-unknown-none-softfloat`
- `qemu-system-aarch64` (Homebrew: `brew install qemu`) for the smoke script
- Optional: [`just`](https://github.com/casey/just) for recipes

## Run (manual)

```sh
cargo build -p kernel --target aarch64-unknown-none-softfloat
qemu-system-aarch64 -M virt,gic-version=3 -cpu cortex-a72 -nographic -serial mon:stdio \
  -kernel target/aarch64-unknown-none-softfloat/debug/kernel
```

You should see a boot banner, `CurrentEL=1`, then a stream of `.` from the timer IRQ handler.

## Tests

```sh
cargo test -p kernel          # host-side lib tests
just test                     # adds QEMU smoke when QEMU is available
```

## Docs

- `AGENTS.md` — machine scope, test entrypoints, GIC/timer doctrine.
- `docs/stage-0.md` — memory map, boot flow, IRQ contract.
