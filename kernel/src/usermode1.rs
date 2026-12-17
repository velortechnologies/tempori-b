//! Stage-1 **ramdisk probe** (`rtos/meetings/usermode-1`): DT `/chosen` `linux,initrd-start` /
//! `linux,initrd-end` (Pi firmware when initrd is wired; QEMU **ELF** `-kernel` + `-initrd` alone often
//! leaves these absent — CI merges `dumpdtb` + `fdtput` + `loader` at fixed PA, see `scripts/qemu-smoke.py`),
//! **ustar** scan, minimal AArch64 ELF check.

use crate::elf_aarch64::validate_minimal_static_aarch64_elf;
use crate::ramfs::RamFs;

#[cfg(target_os = "none")]
const MAX_INITRD_BYTES: u64 = 256 * 1024 * 1024;
const WANT_INIT: &[u8] = b"/sbin/init";

/// UART line asserted by CI on success (`mode=regular` + valid initrd).
pub const USERMODE1_INIT_OK: &str = "[usermode-1] /sbin/init: located, valid ELF\n";

#[cfg(target_os = "none")]
fn initrd_phys_range_ok(start: u64, end: u64) -> bool {
    if end <= start {
        return false;
    }
    let len = end - start;
    if len == 0 || len > MAX_INITRD_BYTES {
        return false;
    }
    #[cfg(any(board = "qemu_virt", board = "rpi4"))]
    {
        let b = crate::bsp::DTB_RAM_BASE;
        let hi = b.saturating_add(crate::bsp::ram_bytes());
        start >= b && end <= hi
    }
    #[cfg(board = "odroid_n2")]
    {
        // No ramdisk accepted until the board reserved-memory layout is validated.
        false
    }
    #[cfg(board = "rpi5")]
    {
        start >= 0x1000 && end <= 0x000f_ffff_ffff_f000u64
    }
    #[cfg(board = "rpi_zero2w")]
    {
        // raspi3ap / Zero 2 W: 512 MiB from PA 0; fixed loader PA also accepted.
        let hi = crate::bsp::GUEST_RAM_BYTES;
        start >= 0x1000 && end <= hi && end > start
    }
}

/// Locate `/sbin/init` in a tar ramdisk and validate ELF (host unit tests).
pub fn validate_tar_ramdisk_init(blob: &[u8]) -> Result<(), &'static str> {
    let init = RamFs::mount(blob)?.read(WANT_INIT)?;
    validate_minimal_static_aarch64_elf(init)
}

/// # Safety
/// `dtb` must point at a valid FDT (same contract as [`dtb_as_slice`]).
#[cfg(target_os = "none")]
pub unsafe fn probe_usermode1_from_dtb(dtb: *const u8, loaded: impl FnOnce(&[u8], &RamFs<'_>)) {
    use crate::bsp::uart::puts;
    use crate::fdt::{chosen_linux_initrd_bounds, dtb_as_slice};

    let Some(blob) = (unsafe { dtb_as_slice(dtb) }) else {
        puts("usermode-1: FDT unreadable\n");
        // QEMU `raspi3ap` / Zero 2 W `-kernel` does not hand off an FDT in x0.
        #[cfg(board = "rpi_zero2w")]
        {
            if !probe_fixed_zero_initrd(loaded) {
                puts("usermode-1: skipped (no FDT / no fixed initrd)\n");
            }
            return;
        }
        #[cfg(not(board = "rpi_zero2w"))]
        fail_line("usermode-1: panic (FDT)\n");
    };

    let Some((start, end)) = chosen_linux_initrd_bounds(blob) else {
        puts("usermode-1: no linux,initrd-start/end in /chosen (skipped)\n");
        #[cfg(board = "rpi_zero2w")]
        {
            let _ = probe_fixed_zero_initrd(loaded);
        }
        return;
    };

    finish_initrd(start, end, loaded);
}

/// Fixed-PA initrd for `raspi3ap` (no `dumpdtb` / no `/chosen` contract).
/// Blob: `u64` LE byte length of the following ustar, then the ustar itself.
#[cfg(all(target_os = "none", board = "rpi_zero2w"))]
fn probe_fixed_zero_initrd(loaded: impl FnOnce(&[u8], &RamFs<'_>)) -> bool {
    use crate::bsp::uart::puts;
    let base = crate::bsp::ZERO_INITRD_LOAD as usize;
    let max = crate::bsp::ZERO_INITRD_MAX as usize;
    if max < 8 + 512 {
        return false;
    }
    let hdr = unsafe { core::slice::from_raw_parts(base as *const u8, 8) };
    let len = u64::from_le_bytes(hdr.try_into().unwrap_or([0; 8])) as usize;
    if len < 512 || len > max - 8 {
        return false;
    }
    let tar_pa = base + 8;
    let magic = unsafe { core::slice::from_raw_parts((tar_pa + 257) as *const u8, 5) };
    if magic != b"ustar" {
        return false;
    }
    let start = tar_pa as u64;
    let end = start + len as u64;
    puts("usermode-1: fixed initrd at ZERO_INITRD_LOAD\n");
    finish_initrd(start, end, loaded);
    true
}

#[cfg(target_os = "none")]
fn finish_initrd(start: u64, end: u64, loaded: impl FnOnce(&[u8], &RamFs<'_>)) {
    use crate::bsp::uart::puts;

    if !initrd_phys_range_ok(start, end) {
        puts("usermode-1: initrd phys range rejected\n");
        fail_line("usermode-1: panic (initrd bounds)\n");
    }

    let len = match usize::try_from(end - start) {
        Ok(n) if n > 0 => n,
        _ => {
            puts("usermode-1: initrd length invalid\n");
            fail_line("usermode-1: panic (initrd len)\n");
        }
    };
    let base = match usize::try_from(start) {
        Ok(a) => a,
        Err(_) => {
            puts("usermode-1: initrd base does not fit usize\n");
            fail_line("usermode-1: panic (initrd base)\n");
        }
    };
    let rd = unsafe { core::slice::from_raw_parts(base as *const u8, len) };

    let fs = RamFs::mount(rd).unwrap_or_else(|e| {
        puts(e);
        fail_line("\nusermode-1: panic (ramfs mount)\n");
    });
    let init_payload = fs.read(WANT_INIT).unwrap_or_else(|e| {
        puts(e);
        fail_line("\nusermode-1: panic (missing /sbin/init)\n");
    });
    // Boot diagnostics, not a user shell. Avoid emitting control bytes from names.
    for path in ["/", "/sbin"] {
        puts("ramfs: ");
        puts(path);
        puts(":");
        if let Ok(entries) = fs.read_dir(path.as_bytes()) {
            for entry in entries {
                puts(" ");
                for &b in entry.name {
                    crate::bsp::uart::putb(if b.is_ascii_graphic() { b } else { b'?' });
                }
                if entry.is_dir {
                    puts("/");
                }
            }
        }
        puts("\n");
    }

    if let Err(e) = validate_minimal_static_aarch64_elf(init_payload) {
        puts("usermode-1: ELF check failed: ");
        puts(e);
        puts("\n");
        fail_line("usermode-1: panic (elf)\n");
    }

    puts(USERMODE1_INIT_OK);
    loaded(init_payload, &fs);
}

#[cfg(target_os = "none")]
fn fail_line(msg: &'static str) -> ! {
    crate::bsp::uart::puts(msg);
    panic!("usermode-1");
}

#[cfg(not(target_os = "none"))]
pub unsafe fn probe_usermode1_from_dtb(_dtb: *const u8, _loaded: impl FnOnce(&[u8], &RamFs<'_>)) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validate_fixture_ok() {
        let elf = crate::elf_aarch64::synth_elf_exec();
        let tar = crate::tar_ustar::tar_fixture_sbin_init(&elf);
        assert!(validate_tar_ramdisk_init(&tar).is_ok());
    }
}
