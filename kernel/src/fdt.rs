//! Minimal read-only FDT walk: locate `/chosen` `bootargs` only. All multi-byte integers are **big-endian**.

const FDT_MAGIC: u32 = 0xd00d_feed;
/// QEMU `virt` bare-metal ELF (`-kernel` image is ELF): DTB is at RAM start, not in `x0` (see QEMU virt docs).
pub const QEMU_VIRT_DTB_RAM_BASE: u64 = 0x4000_0000;
const FDT_BEGIN_NODE: u32 = 0x0000_0001;
const FDT_END_NODE: u32 = 0x0000_0002;
const FDT_PROP: u32 = 0x0000_0003;
const FDT_NOP: u32 = 0x0000_0004;
const FDT_END: u32 = 0x0000_0009;

#[inline]
const fn align4(n: usize) -> usize {
    (n + 3) & !3
}

fn be_u32(blob: &[u8], off: usize) -> Option<u32> {
    if off + 4 > blob.len() {
        return None;
    }
    Some(u32::from_be_bytes(blob[off..off + 4].try_into().ok()?))
}

fn be_u64(blob: &[u8], off: usize) -> Option<u64> {
    if off + 8 > blob.len() {
        return None;
    }
    Some(u64::from_be_bytes(blob[off..off + 8].try_into().ok()?))
}

fn read_cstr(blob: &[u8], mut off: usize, end: usize) -> Option<(&[u8], usize)> {
    let start = off;
    while off < end {
        if blob[off] == 0 {
            return Some((&blob[start..off], align4(off + 1)));
        }
        off += 1;
    }
    None
}

fn cstr_name_in_strings(
    blob: &[u8],
    strings_off: usize,
    strings_end: usize,
    nameoff: usize,
) -> Option<&[u8]> {
    let base = strings_off.checked_add(nameoff)?;
    if base >= strings_end {
        return None;
    }
    let mut end = base;
    while end < strings_end && blob[end] != 0 {
        end += 1;
    }
    if end >= strings_end {
        return None;
    }
    Some(&blob[base..end])
}

/// Copy the `bootargs` property from `/chosen` into `buf` (truncated if too long). Returns length copied.
///
/// # Safety
/// `dtb` must be null or point to a valid FDT blob in device memory for the lifetime of this call.
pub unsafe fn copy_chosen_bootargs(dtb: *const u8, buf: &mut [u8]) -> Option<usize> {
    let dtb = unsafe { dtb_effective_pointer(dtb) };
    if dtb.is_null() {
        return Some(0);
    }
    // SAFETY: valid FDT per `dtb_effective_pointer` + `read_totalsize`; we only read within totalsize.
    let tot = unsafe { read_totalsize(dtb)? };
    if tot > 16 * 1024 * 1024 {
        return None;
    }
    let blob = unsafe { core::slice::from_raw_parts(dtb, tot) };
    copy_chosen_bootargs_slice(blob, buf)
}

/// # Safety
/// `ptr` must be null or point to at least 4 readable bytes.
pub unsafe fn fdt_magic_valid(ptr: *const u8) -> bool {
    if ptr.is_null() {
        return false;
    }
    let hdr = unsafe { core::slice::from_raw_parts(ptr, 4) };
    let magic = u32::from_be_bytes(hdr.try_into().unwrap());
    magic == FDT_MAGIC
}

/// Linux boot protocol passes DTB in `x0`; QEMU `virt` **ELF** guests find it at [`QEMU_VIRT_DTB_RAM_BASE`].
///
/// # Safety
/// Pointers (when non-null) must be readable for FDT header probes only.
pub unsafe fn dtb_effective_pointer(primary: *const u8) -> *const u8 {
    if unsafe { fdt_magic_valid(primary) } {
        return primary;
    }
    let fallback = QEMU_VIRT_DTB_RAM_BASE as *const u8;
    if unsafe { fdt_magic_valid(fallback) } {
        return fallback;
    }
    primary
}

unsafe fn read_totalsize(dtb: *const u8) -> Option<usize> {
    let hdr = unsafe { core::slice::from_raw_parts(dtb, 8) };
    let magic = u32::from_be_bytes(hdr[0..4].try_into().ok()?);
    if magic != FDT_MAGIC {
        return None;
    }
    let totalsize = u32::from_be_bytes(hdr[4..8].try_into().ok()?);
    usize::try_from(totalsize).ok()
}

fn copy_chosen_bootargs_slice(blob: &[u8], buf: &mut [u8]) -> Option<usize> {
    let tot = blob.len();
    if tot < 40 {
        return None;
    }
    let off_struct = be_u32(blob, 8)? as usize;
    let off_strings = be_u32(blob, 12)? as usize;
    let off_rsv = be_u32(blob, 16)? as usize;
    let version = be_u32(blob, 20)?;
    if version < 17 {
        return None;
    }
    let size_dt_strings = be_u32(blob, 32)? as usize;
    let size_dt_struct = be_u32(blob, 36)? as usize;
    if off_struct
        .checked_add(size_dt_struct)
        .filter(|&e| e <= tot)
        .is_none()
    {
        return None;
    }
    if off_strings
        .checked_add(size_dt_strings)
        .filter(|&e| e <= tot)
        .is_none()
    {
        return None;
    }
    let strings_end = off_strings.saturating_add(size_dt_strings);
    let struct_end = off_struct.saturating_add(size_dt_struct);

    let mut r = off_rsv;
    loop {
        let a = be_u64(blob, r)?;
        let b = be_u64(blob, r + 8)?;
        if a == 0 && b == 0 {
            break;
        }
        r = r.checked_add(16)?;
        if r > tot {
            return None;
        }
    }

    let mut cur = off_struct;
    let mut depth = 0usize;
    let mut in_chosen = false;

    while cur < struct_end {
        let tok = be_u32(blob, cur)?;
        cur = cur.checked_add(4)?;
        if cur > struct_end {
            return None;
        }
        match tok {
            FDT_BEGIN_NODE => {
                let (name, next) = read_cstr(blob, cur, struct_end)?;
                cur = next;
                depth = depth.checked_add(1)?;
                if depth == 2 && name == b"chosen" {
                    in_chosen = true;
                }
            }
            FDT_END_NODE => {
                if in_chosen {
                    in_chosen = false;
                }
                depth = depth.checked_sub(1)?;
            }
            FDT_PROP => {
                let plen = be_u32(blob, cur)? as usize;
                cur = cur.checked_add(4)?;
                let nameoff = be_u32(blob, cur)? as usize;
                cur = cur.checked_add(4)?;
                let data_end = cur.checked_add(plen)?;
                if data_end > struct_end {
                    return None;
                }
                if in_chosen {
                    if let Some(pname) =
                        cstr_name_in_strings(blob, off_strings, strings_end, nameoff)
                        && pname == b"bootargs"
                    {
                        let n = plen.min(buf.len());
                        buf[..n].copy_from_slice(&blob[cur..cur + n]);
                        return Some(n);
                    }
                }
                cur = align4(data_end);
                if cur > struct_end {
                    return None;
                }
            }
            FDT_NOP => {}
            FDT_END => break,
            _ => return None,
        }
    }

    Some(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn be_u32_w(v: u32) -> [u8; 4] {
        v.to_be_bytes()
    }

    fn be_u64_w(v: u64) -> [u8; 8] {
        v.to_be_bytes()
    }

    /// `/chosen` `bootargs` = `mode=test-timer` (compact hand-built blob).
    fn minimal_dtb_bootargs(value: &[u8]) -> Vec<u8> {
        let strings = b"chosen\0bootargs\0";
        let strings_len = strings.len();

        let struct_inner = {
            let mut v = Vec::new();
            v.extend_from_slice(&be_u32_w(FDT_BEGIN_NODE));
            v.extend_from_slice(b"\0\0\0\0");
            v.extend_from_slice(&be_u32_w(FDT_BEGIN_NODE));
            v.extend_from_slice(b"chosen\0\0");
            v.extend_from_slice(&be_u32_w(FDT_PROP));
            v.extend_from_slice(&be_u32_w(value.len() as u32));
            v.extend_from_slice(&be_u32_w(7u32));
            v.extend_from_slice(value);
            while v.len() % 4 != 0 {
                v.push(0);
            }
            v.extend_from_slice(&be_u32_w(FDT_END_NODE));
            v.extend_from_slice(&be_u32_w(FDT_END_NODE));
            v.extend_from_slice(&be_u32_w(FDT_END));
            v
        };
        let size_struct = struct_inner.len();

        let off_rsv = 40usize;
        let off_struct = align4(off_rsv + 16);
        let off_strings = off_struct + size_struct;
        let totalsize = off_strings + strings_len;

        let mut blob = vec![0u8; totalsize];
        blob[0..4].copy_from_slice(&be_u32_w(FDT_MAGIC));
        blob[4..8].copy_from_slice(&(totalsize as u32).to_be_bytes());
        blob[8..12].copy_from_slice(&(off_struct as u32).to_be_bytes());
        blob[12..16].copy_from_slice(&(off_strings as u32).to_be_bytes());
        blob[16..20].copy_from_slice(&(off_rsv as u32).to_be_bytes());
        blob[20..24].copy_from_slice(&be_u32_w(17));
        blob[24..28].copy_from_slice(&be_u32_w(16));
        blob[28..32].copy_from_slice(&[0u8; 4]);
        blob[32..36].copy_from_slice(&(strings_len as u32).to_be_bytes());
        blob[36..40].copy_from_slice(&(size_struct as u32).to_be_bytes());

        let rsv = off_rsv;
        blob[rsv..rsv + 8].copy_from_slice(&be_u64_w(0));
        blob[rsv + 8..rsv + 16].copy_from_slice(&be_u64_w(0));

        blob[off_struct..off_struct + size_struct].copy_from_slice(&struct_inner);
        blob[off_strings..off_strings + strings_len].copy_from_slice(strings);

        blob
    }

    #[test]
    fn finds_bootargs() {
        let v = b"mode=test-timer";
        let dtb = minimal_dtb_bootargs(v);
        let mut buf = [0u8; 64];
        let n = copy_chosen_bootargs_slice(&dtb, &mut buf).expect("walk");
        assert_eq!(&buf[..n], v);
    }

    #[test]
    fn empty_blob_rejected() {
        let mut buf = [0u8; 8];
        assert_eq!(copy_chosen_bootargs_slice(&[], &mut buf), None);
    }

    /// Local dev: `qemu-system-aarch64 -M virt,gic-version=3,dumpdtb=virt-dump.dtb ...`
    #[test]
    fn qemu_virt_dump_bootargs_if_present() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../virt-dump.dtb");
        let Ok(dtb) = std::fs::read(path) else {
            return;
        };
        let mut buf = [0u8; 256];
        let n = copy_chosen_bootargs_slice(&dtb, &mut buf).expect("walk");
        let s = core::str::from_utf8(&buf[..n]).expect("utf8");
        assert!(
            s.contains("mode=test-scheduler") || s.contains("console="),
            "unexpected bootargs: {s:?}"
        );
    }
}
