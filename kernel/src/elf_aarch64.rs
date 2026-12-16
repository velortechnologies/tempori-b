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

pub const IMAGE_BASE: u64 = 0x1_0000_0000;
pub const STACK_TOP: u64 = IMAGE_BASE + (2 << 20);
pub struct Load<'a> {
    pub va: u64,
    pub mem: u64,
    pub bytes: &'a [u8],
    pub flags: u32,
}
pub struct Program<'a> {
    pub entry: u64,
    pub stack_pages: usize,
    headers: &'a [u8],
    elf: &'a [u8],
}
impl<'a> Program<'a> {
    // Constructed only after every range and header has passed validation.
    pub fn loads(&self) -> impl Iterator<Item = Load<'a>> + '_ {
        self.headers
            .chunks_exact(56)
            .filter(|h| read_u32_le(h, 0) == Some(PT_LOAD))
            .map(|h| {
                let f = |i| read_u64_le(h, i).unwrap();
                let start = f(8) as usize;
                Load {
                    va: f(16),
                    mem: f(40),
                    flags: read_u32_le(h, 4).unwrap(),
                    bytes: &self.elf[start..start + f(32) as usize],
                }
            })
    }
}
pub fn program(elf: &[u8]) -> Result<Program<'_>, &'static str> {
    program_for_stack(elf, 0)
}
pub fn program_for_stack(elf: &[u8], minimum: usize) -> Result<Program<'_>, &'static str> {
    if minimum > 64 {
        return Err("stack too large");
    }
    if read_u16_le(elf, 56).is_none_or(|n| n > 32) {
        return Err("ELF header count");
    }
    validate_minimal_static_aarch64_elf(elf)?;
    if read_u16_le(elf, 16) != Some(ET_EXEC)
        || elf[6] != 1
        || read_u32_le(elf, 20) != Some(1)
        || read_u16_le(elf, 52) != Some(64)
        || read_u16_le(elf, 54) != Some(56)
    {
        return Err("unsupported static ELF");
    }
    let start = read_u64_le(elf, 32).unwrap() as usize;
    let headers = &elf[start..start + 56 * read_u16_le(elf, 56).unwrap() as usize];
    let entry = read_u64_le(elf, 24).unwrap();
    let mut entry_ok = false;
    let mut used = [0u64; 8];
    let mut end = 0;
    let mut stack = None;
    for h in headers.chunks_exact(56) {
        let flags = read_u32_le(h, 4).unwrap();
        let f = |i| read_u64_le(h, i).unwrap();
        let (off, va, len, mem, align) = (f(8), f(16), f(32), f(40), f(48));
        match read_u32_le(h, 0).unwrap() {
            0 | 4 | 6 => continue,
            0x6474e551 => {
                if stack.is_some() || flags != 6 || mem > 64 * 4096 {
                    return Err("invalid GNU stack");
                }
                stack = Some(if mem == 0 {
                    4
                } else {
                    mem.div_ceil(4096) as usize
                });
                continue;
            }
            PT_LOAD => {}
            _ => return Err("unsupported program header"),
        }
        let limit = va.checked_add(mem).ok_or("VA overflow")?;
        if !matches!(flags, 4..=6)
            || mem == 0
            || va < IMAGE_BASE
            || limit > STACK_TOP
            || off.checked_add(len).is_none_or(|n| n > elf.len() as u64)
            || (align > 1 && (!align.is_power_of_two() || off % align != va % align))
            || off % 4096 != va % 4096
        {
            return Err("bad PT_LOAD");
        }
        for page in (va - IMAGE_BASE) / 4096..(limit - IMAGE_BASE).div_ceil(4096) {
            let word = &mut used[page as usize / 64];
            let bit = 1u64 << (page % 64);
            if *word & bit != 0 {
                return Err("overlapping load pages");
            }
            *word |= bit;
        }
        end = end.max(limit);
        entry_ok |= flags == 5
            && entry % 4 == 0
            && entry >= va
            && entry.checked_add(4).is_some_and(|e| e <= va + len);
    }
    let stack_pages = stack.unwrap_or(4).max(minimum);
    if !entry_ok || end > STACK_TOP - (stack_pages as u64 + 1) * 4096 {
        return Err("entry or guard");
    }
    Ok(Program {
        entry,
        stack_pages,
        headers,
        elf,
    })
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
        assert!(program(&sample()).is_ok());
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
            (104, 2 << 20),
        ] {
            let mut b = sample();
            b[off..off + 8].copy_from_slice(&value.to_le_bytes());
            assert!(program(&b).is_err());
        }
        let mut b = sample();
        b[68] = 7;
        assert!(program(&b).is_err());
    }
}

#[cfg(test)]
mod segments {
    use super::*;
    fn pair() -> Vec<u8> {
        let mut v = synth_elf_exec();
        v.resize(4100, 0);
        v[24..32].copy_from_slice(&IMAGE_BASE.to_le_bytes());
        v[80..88].copy_from_slice(&IMAGE_BASE.to_le_bytes());
        v[56] = 2;
        v.copy_within(64..120, 120);
        v[124] = 6;
        for (i, n) in [
            (128, 4096),
            (136, IMAGE_BASE + 8192),
            (152, 4),
            (160, 9000),
            (168, 4096),
        ] {
            v[i..i + 8].copy_from_slice(&n.to_le_bytes());
        }
        v
    }
    #[test]
    fn data_and_bss() {
        let b = pair();
        let p = program(&b).unwrap();
        let d = p.loads().nth(1).unwrap();
        assert_eq!((d.mem, d.bytes.len(), d.flags), (9000, 4, 6));
    }
    #[test]
    fn reject_segments() {
        for (i, n) in [
            (136, IMAGE_BASE),
            (136, u64::MAX - 4095),
            (136, IMAGE_BASE + 4097),
            (128, u64::MAX),
            (168, 3),
            (160, 1),
            (24, IMAGE_BASE + 8192),
            (160, 2 << 20),
        ] {
            let mut b = pair();
            b[i..i + 8].copy_from_slice(&n.to_le_bytes());
            assert!(program(&b).is_err());
        }
        for flags in [1, 2, 3, 7, 9] {
            let mut b = pair();
            b[124] = flags;
            assert!(program(&b).is_err())
        }
    }
    #[test]
    fn stack_policy() {
        let mut b = pair();
        b[120..124].copy_from_slice(&0x6474e551u32.to_le_bytes());
        assert_eq!(program(&b).unwrap().stack_pages, 3);
        b[124] = 7;
        assert!(program(&b).is_err());
        b[124] = 6;
        b[160..168].copy_from_slice(&262145u64.to_le_bytes());
        assert!(program(&b).is_err());
    }
}
