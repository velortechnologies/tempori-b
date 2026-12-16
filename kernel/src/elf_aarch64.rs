//! Minimal read-only AArch64 ELF64 checks for usermode stage 1 (`rtos/meetings/usermode-1`).

const ELFMAG: [u8; 4] = *b"\x7FELF";
const ELFCLASS64: u8 = 2;
const ELFDATA2LSB: u8 = 1;
const EM_AARCH64: u16 = 0xB7;
const ET_EXEC: u16 = 2;
const ET_DYN: u16 = 3;
const PT_LOAD: u32 = 1;
const PT_INTERP: u32 = 3;

#[inline]
fn read_u16_le(data: &[u8], off: usize) -> Option<u16> {
    data.get(off..off + 2)?
        .try_into()
        .ok()
        .map(u16::from_le_bytes)
}

#[inline]
fn read_u32_le(data: &[u8], off: usize) -> Option<u32> {
    data.get(off..off + 4)?
        .try_into()
        .ok()
        .map(u32::from_le_bytes)
}

#[inline]
fn read_u64_le(data: &[u8], off: usize) -> Option<u64> {
    data.get(off..off + 8)?
        .try_into()
        .ok()
        .map(u64::from_le_bytes)
}

/// Static AArch64 ELF: magic/class/endian, `ET_EXEC` or `ET_DYN`, `EM_AARCH64`, at least one
/// `PT_LOAD`, each with `p_filesz <= p_memsz`, and **no** `PT_INTERP` (no dynamic linker).
pub fn validate_minimal_static_aarch64_elf(data: &[u8]) -> Result<(), &'static str> {
    if data.len() < 64 {
        return Err("elf: truncated ehdr");
    }
    if data[0..4] != ELFMAG {
        return Err("elf: bad magic");
    }
    if data[4] != ELFCLASS64 {
        return Err("elf: not ELFCLASS64");
    }
    if data[5] != ELFDATA2LSB {
        return Err("elf: not little-endian");
    }
    let ty = read_u16_le(data, 16).ok_or("elf: e_type")?;
    if ty != ET_EXEC && ty != ET_DYN {
        return Err("elf: e_type not ET_EXEC/ET_DYN");
    }
    let machine = read_u16_le(data, 18).ok_or("elf: e_machine")?;
    if machine != EM_AARCH64 {
        return Err("elf: wrong e_machine");
    }
    let phoff = read_u64_le(data, 32).ok_or("elf: e_phoff")?;
    let phentsize = read_u16_le(data, 54).ok_or("elf: e_phentsize")?;
    let phnum = read_u16_le(data, 56).ok_or("elf: e_phnum")?;
    if phentsize < 56 || phnum == 0 {
        return Err("elf: no phdrs");
    }
    let ph0 = usize::try_from(phoff).map_err(|_| "elf: phoff")?;
    let phent = usize::from(phentsize);
    let need = ph0
        .checked_add(phnum as usize * phent)
        .ok_or("elf: ph overflow")?;
    if need > data.len() {
        return Err("elf: phdrs out of range");
    }

    let mut loads = 0usize;
    let mut i = 0u16;
    while i < phnum {
        let base = ph0
            .checked_add((i as usize) * phent)
            .ok_or("elf: ph base")?;
        let p_type = read_u32_le(data, base).ok_or("elf: p_type")?;
        if p_type == PT_INTERP {
            return Err("elf: PT_INTERP present (not static)");
        }
        if p_type == PT_LOAD {
            let filesz = read_u64_le(data, base + 32).ok_or("elf: p_filesz")?;
            let memsz = read_u64_le(data, base + 40).ok_or("elf: p_memsz")?;
            if filesz > memsz {
                return Err("elf: PT_LOAD p_filesz > p_memsz");
            }
            loads += 1;
        }
        i += 1;
    }
    if loads == 0 {
        return Err("elf: no PT_LOAD");
    }
    Ok(())
}

/// Tiny AArch64 ELF64 `ET_EXEC` with one `PT_LOAD` (host tests + tar fixture).
#[cfg(test)]
pub(crate) fn synth_elf_exec() -> Vec<u8> {
    const EHDR: usize = 64;
    const PHDR: usize = 56;
    let filesz = EHDR + PHDR;
    let mut b = vec![0u8; filesz];
    b[0..4].copy_from_slice(&ELFMAG);
    b[4] = ELFCLASS64;
    b[5] = ELFDATA2LSB;
    b[6] = 1;
    b[16..18].copy_from_slice(&ET_EXEC.to_le_bytes());
    b[18..20].copy_from_slice(&EM_AARCH64.to_le_bytes());
    b[20..24].copy_from_slice(&1u32.to_le_bytes());
    b[24..32].copy_from_slice(&0x400000u64.to_le_bytes());
    b[32..40].copy_from_slice(&(EHDR as u64).to_le_bytes());
    b[52..54].copy_from_slice(&64u16.to_le_bytes());
    b[54..56].copy_from_slice(&56u16.to_le_bytes());
    b[56..58].copy_from_slice(&1u16.to_le_bytes());
    let p = EHDR;
    b[p..p + 4].copy_from_slice(&PT_LOAD.to_le_bytes());
    b[p + 4..p + 8].copy_from_slice(&5u32.to_le_bytes());
    b[p + 8..p + 16].copy_from_slice(&0u64.to_le_bytes());
    b[p + 16..p + 24].copy_from_slice(&0x400000u64.to_le_bytes());
    b[p + 24..p + 32].copy_from_slice(&0x400000u64.to_le_bytes());
    b[p + 32..p + 40].copy_from_slice(&(filesz as u64).to_le_bytes());
    b[p + 40..p + 48].copy_from_slice(&0x1000u64.to_le_bytes());
    b[p + 48..p + 56].copy_from_slice(&0x10000u64.to_le_bytes());
    b
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn valid_exec() {
        let v = synth_elf_exec();
        assert!(validate_minimal_static_aarch64_elf(&v).is_ok());
    }

    #[test]
    fn bad_magic() {
        let mut v = synth_elf_exec();
        v[1] = b'X';
        assert_eq!(
            validate_minimal_static_aarch64_elf(&v),
            Err("elf: bad magic")
        );
    }

    #[test]
    fn wrong_machine() {
        let mut v = synth_elf_exec();
        v[18..20].copy_from_slice(&0x3Eu16.to_le_bytes()); // EM_X86_64
        assert_eq!(
            validate_minimal_static_aarch64_elf(&v),
            Err("elf: wrong e_machine")
        );
    }

    #[test]
    fn no_pt_load() {
        let mut v2 = synth_elf_exec();
        let p = 64;
        v2[p..p + 4].copy_from_slice(&0u32.to_le_bytes());
        assert_eq!(
            validate_minimal_static_aarch64_elf(&v2),
            Err("elf: no PT_LOAD")
        );
    }

    #[test]
    fn filesz_gt_memsz() {
        let mut v = synth_elf_exec();
        let p = 64;
        v[p + 32..p + 40].copy_from_slice(&0x2000u64.to_le_bytes());
        v[p + 40..p + 48].copy_from_slice(&0x1000u64.to_le_bytes());
        assert_eq!(
            validate_minimal_static_aarch64_elf(&v),
            Err("elf: PT_LOAD p_filesz > p_memsz")
        );
    }

    #[test]
    fn pt_interp_rejected() {
        let mut v = synth_elf_exec();
        let p = 64;
        v[p..p + 4].copy_from_slice(&PT_INTERP.to_le_bytes());
        assert_eq!(
            validate_minimal_static_aarch64_elf(&v),
            Err("elf: PT_INTERP present (not static)")
        );
    }

    #[test]
    fn et_dyn_ok() {
        let mut v = synth_elf_exec();
        v[16..18].copy_from_slice(&ET_DYN.to_le_bytes());
        assert!(validate_minimal_static_aarch64_elf(&v).is_ok());
    }
}

/// Boot-only profile: exactly one RX PT_LOAD within one page, no relocation.
pub fn init_segment(elf: &[u8]) -> Result<(u64, &[u8]), &'static str> {
    validate_minimal_static_aarch64_elf(elf)?;
    if read_u16_le(elf, 16) != Some(ET_EXEC)
        || read_u16_le(elf, 56) != Some(1)
        || elf[6] != 1
        || read_u32_le(elf, 20) != Some(1)
        || read_u16_le(elf, 52) != Some(64)
        || read_u16_le(elf, 54) != Some(56)
    {
        return Err("init: unsupported ELF profile");
    }
    let ph = read_u64_le(elf, 32).unwrap() as usize;
    let base = 0x1_0000_0000;
    let entry = read_u64_le(elf, 24).unwrap();
    let off = read_u64_le(elf, ph + 8).unwrap();
    let len = read_u64_le(elf, ph + 32).unwrap();
    let align = read_u64_le(elf, ph + 48).unwrap();
    if read_u32_le(elf, ph + 4) != Some(5)
        || read_u64_le(elf, ph + 16) != Some(base)
        || read_u64_le(elf, ph + 40).unwrap() > 4096
        || len < 4
        || entry % 4 != 0
        || entry < base
        || entry > base + len - 4
        || (align > 1 && (!align.is_power_of_two() || off % align != base % align))
    {
        return Err("init: invalid RX mapping");
    }
    let end = off.checked_add(len).ok_or("init: overflow")?;
    let bytes = elf
        .get(off as usize..end as usize)
        .ok_or("init: truncated segment")?;
    Ok((entry, bytes))
}

#[cfg(test)]
mod init_tests {
    use super::*;
    fn sample() -> Vec<u8> {
        let mut b = synth_elf_exec();
        b[24..32].copy_from_slice(&0x1_0000_0000u64.to_le_bytes());
        b[80..88].copy_from_slice(&0x1_0000_0000u64.to_le_bytes());
        b
    }
    #[test]
    fn accept_rx() {
        assert!(init_segment(&sample()).is_ok());
    }
    #[test]
    fn reject_bad_load() {
        for (off, value) in [
            (24, 0),
            (24, 0x1_0000_0001),
            (24, 0x1_0000_1000),
            (72, u64::MAX - 4095),
            (72, 65536),
            (80, 0),
            (104, 4097),
        ] {
            let mut b = sample();
            b[off..off + 8].copy_from_slice(&value.to_le_bytes());
            assert!(init_segment(&b).is_err());
        }
        let mut b = sample();
        b[68] = 7;
        assert!(init_segment(&b).is_err());
    }
}
