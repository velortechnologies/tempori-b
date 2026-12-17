//! Linker script + compile-time labels for the boot banner (`env!("RTOS_*")`).
//! Board default is stage-0 QEMU `virt`; CPU is taken from `-C target-cpu=` when present.

use std::path::Path;

fn target_cpu_from_rustflags() -> String {
    fn from_encoded(encoded: &str) -> Option<String> {
        for part in encoded.split('\x1f') {
            let p = part.trim();
            if let Some(v) = p.strip_prefix("-Ctarget-cpu=") {
                return Some(v.to_string());
            }
            let p = p.strip_prefix("-C").map_or(p, str::trim);
            if let Some(v) = p.strip_prefix("target-cpu=") {
                return Some(v.to_string());
            }
        }
        None
    }

    if let Ok(f) = std::env::var("CARGO_ENCODED_RUSTFLAGS")
        && let Some(cpu) = from_encoded(&f)
    {
        return cpu;
    }
    if let Ok(f) = std::env::var("RUSTFLAGS") {
        let mut it = f.split_whitespace();
        while let Some(w) = it.next() {
            if w == "-C"
                && let Some(next) = it.next()
                && let Some(v) = next.strip_prefix("target-cpu=")
            {
                return v.to_string();
            } else if let Some(v) = w.strip_prefix("-Ctarget-cpu=") {
                return v.to_string();
            }
        }
    }
    "generic".to_string()
}

fn main() {
    println!(
        "cargo::rustc-check-cfg=cfg(board, values(\"qemu_virt\", \"rpi4\", \"rpi5\", \"odroid_n2\", \"rpi_zero2w\"))"
    );

    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let target = std::env::var("TARGET").expect("TARGET must be set by Cargo");

    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed=RTOS_BOARD");

    let board_raw = std::env::var("RTOS_BOARD").unwrap_or_else(|_| "qemu-virt".into());
    let (board_cfg, linker_name) = match board_raw.as_str() {
        "odroid-n2" => ("odroid_n2", "linker-odroid.ld"),
        "rpi4" => ("rpi4", "linker-rpi5.ld"),
        "rpi5" => ("rpi5", "linker-rpi5.ld"),
        "rpi-zero2w" => ("rpi_zero2w", "linker-rpi5.ld"),
        "qemu-virt" => ("qemu_virt", "linker.ld"),
        _ => panic!(
            "unsupported RTOS_BOARD={board_raw}; expected qemu-virt, rpi4, rpi5, rpi-zero2w or odroid-n2"
        ),
    };
    println!("cargo:rustc-cfg=board=\"{board_cfg}\"");
    println!("cargo:rustc-env=RTOS_BOARD={board_raw}");

    println!(
        "cargo:rerun-if-changed={}",
        manifest_dir.join("linker.ld").display()
    );
    println!(
        "cargo:rerun-if-changed={}",
        manifest_dir.join("linker-rpi5.ld").display()
    );

    let linker = manifest_dir.join(linker_name);
    println!("cargo:rerun-if-changed={}", linker.display());
    if target == "aarch64-unknown-none-softfloat" {
        println!("cargo:rustc-link-arg=-T{}", linker.display());
    }

    let cpu = target_cpu_from_rustflags();
    println!("cargo:rustc-env=RTOS_CPU={cpu}");

    println!("cargo:rustc-env=RTOS_RUST_TARGET={target}");
}
