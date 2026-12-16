//! Stage-1 **ramdisk probe** (`rtos/meetings/usermode-1`): DT `/chosen` `linux,initrd-start` /
//! `linux,initrd-end` (Pi firmware when initrd is wired; QEMU **ELF** `-kernel` + `-initrd` alone often
//! leaves these absent — CI merges `dumpdtb` + `fdtput` + `loader` at fixed PA, see `scripts/qemu-smoke.py`),
//! **ustar** scan, minimal AArch64 ELF check.

use crate::elf_aarch64::validate_minimal_static_aarch64_elf;
use crate::tar_ustar::find_ustar_file_payload;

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
    #[cfg(board = "qemu_virt")]
    {
        let b = crate::bsp::DTB_RAM_BASE;
        let hi = b.saturating_add(crate::bsp::RAM_IDENTITY_SIZE);
        start >= b && end <= hi
    }
    #[cfg(board = "odroid")]
    {
        // No ramdisk accepted until the N2 reserved-memory layout is validated.
        false
    }
    #[cfg(board = "rpi5")]
    {
        start >= 0x1000 && end <= 0x000f_ffff_ffff_f000u64
    }
}

/// Locate `/sbin/init` in a tar ramdisk and validate ELF (host unit tests).
pub fn validate_tar_ramdisk_init(blob: &[u8]) -> Result<(), &'static str> {
    let init =
        find_ustar_file_payload(blob, WANT_INIT)?.ok_or("usermode-1: /sbin/init not in ramdisk")?;
    validate_minimal_static_aarch64_elf(init)
}

/// # Safety
/// `dtb` must point at a valid FDT (same contract as [`dtb_as_slice`]).
#[cfg(target_os = "none")]
pub unsafe fn probe_usermode1_from_dtb(dtb: *const u8) {
    use crate::bsp::uart::puts;
    use crate::fdt::{chosen_linux_initrd_bounds, dtb_as_slice};

    let Some(blob) = (unsafe { dtb_as_slice(dtb) }) else {
        puts("usermode-1: FDT unreadable\n");
        fail_line("usermode-1: panic (FDT)\n");
    };

    let Some((start, end)) = chosen_linux_initrd_bounds(blob) else {
        puts("usermode-1: no linux,initrd-start/end in /chosen (skipped)\n");
        return;
    };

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

    let init_payload = match find_ustar_file_payload(rd, WANT_INIT) {
        Ok(Some(p)) => p,
        Ok(None) => {
            puts("usermode-1: /sbin/init not found in initrd (ustar)\n");
            fail_line("usermode-1: panic (missing /sbin/init)\n");
        }
        Err(e) => {
            puts("usermode-1: tar parse failed: ");
            puts(e);
            puts("\n");
            fail_line("usermode-1: panic (tar)\n");
        }
    };

    if let Err(e) = validate_minimal_static_aarch64_elf(init_payload) {
        puts("usermode-1: ELF check failed: ");
        puts(e);
        puts("\n");
        fail_line("usermode-1: panic (elf)\n");
    }

    puts(USERMODE1_INIT_OK);
}

#[cfg(target_os = "none")]
fn fail_line(msg: &'static str) -> ! {
    crate::bsp::uart::puts(msg);
    panic!("usermode-1");
}

#[cfg(not(target_os = "none"))]
pub unsafe fn probe_usermode1_from_dtb(_dtb: *const u8) {}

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
