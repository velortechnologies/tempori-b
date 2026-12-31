//! BCM2711 simple-bus children. Resolve ranges in DT order (SCB has an identity fallback).
use super::*;

#[derive(Clone, Copy, Default)]
pub struct Controller<'a> {
    pub base: u64,
    pub len: u64,
    pub ranges: &'a [u8],
    pub dma: &'a [u8],
    pub interrupts: &'a [u8],
}
fn translate(reg: &[u8], ranges: &[u8], ac: u32, sc: u32, root: u32) -> Option<(u64, u64)> {
    if ![ac, sc, root].iter().all(|v| (1..=2).contains(v)) {
        return None;
    }
    let a = 4 * ac as usize;
    let r = 4 * root as usize;
    if reg.len() < a + 4 * sc as usize {
        return None;
    }
    let addr = cells_at(reg, 0, ac)?;
    let len = cells_at(reg, a, sc)?;
    if len == 0 {
        return None;
    }
    let width = a + r + 4 * sc as usize;
    if !ranges.len().is_multiple_of(width) {
        return None;
    }
    for row in ranges.chunks_exact(width) {
        let Some(off) = addr.checked_sub(cells_at(row, 0, ac)?) else {
            continue;
        };
        if off.checked_add(len)? <= cells_at(row, a + r, sc)? {
            let base = cells_at(row, a, root)?.checked_add(off)?;
            base.checked_add(len)?;
            return Some((base, len));
        }
    }
    None
}
pub fn controller<'a>(blob: &'a [u8], compat: &[u8]) -> Option<Controller<'a>> {
    if be_u32(blob, 0)? != FDT_MAGIC {
        return None;
    }
    let l = fdt_layout(blob)?;
    let (mut cur, mut depth) = (l.struct_off, 0usize);
    let (mut root, mut ac, mut sc) = (2, 2, 1);
    let (mut bus, mut reg): (&[u8], &[u8]) = (&[], &[]);
    let (mut hit, mut enabled, mut parent) = (false, true, true);
    let mut c = Controller::default();
    while cur + 4 <= l.struct_end {
        let token = be_u32(blob, cur)?;
        cur += 4;
        match token {
            FDT_BEGIN_NODE => {
                cur = read_cstr(blob, cur, l.struct_end)?.1;
                depth += 1;
                if depth == 2 {
                    ac = 2;
                    sc = 1;
                    bus = &[];
                    parent = true;
                }
                if depth == 3 {
                    hit = false;
                    enabled = true;
                    reg = &[];
                    c = Controller::default();
                }
            }
            FDT_END_NODE => {
                if depth == 3 && hit && enabled && parent {
                    (c.base, c.len) = translate(reg, bus, ac, sc, root)?;
                    return Some(c);
                }
                depth = depth.checked_sub(1)?;
            }
            FDT_PROP => {
                let n = be_u32(blob, cur)? as usize;
                let key = cstr_name_in_strings(
                    blob,
                    l.strings_off,
                    l.strings_end,
                    be_u32(blob, cur + 4)? as usize,
                )?;
                cur += 8;
                let end = cur.checked_add(n)?;
                if end > l.struct_end {
                    return None;
                }
                let val = &blob[cur..end];
                cur = align4(end);
                match (depth, key) {
                    (1, b"#address-cells") => root = be_u32(val, 0)?,
                    (2, b"#address-cells") => ac = be_u32(val, 0)?,
                    (2, b"#size-cells") => sc = be_u32(val, 0)?,
                    (2, b"ranges") => bus = val,
                    (2, b"status") => parent = matches!(val, b"okay\0" | b"ok\0"),
                    (3, b"status") => enabled = matches!(val, b"okay\0" | b"ok\0"),
                    (3, b"compatible") => hit = val.split(|b| *b == 0).any(|s| s == compat),
                    (3, b"reg") => reg = val,
                    (3, b"ranges") => c.ranges = val,
                    (3, b"dma-ranges") => c.dma = val,
                    (3, b"interrupt-map") => c.interrupts = val,
                    _ => {}
                }
            }
            FDT_NOP => {}
            FDT_END => break,
            _ => return None,
        }
    }
    None
}

/// SD physical layer CSD v1 / v2, restored to wire bit positions.
pub fn sd_blocks(csd: u128) -> Option<u64> {
    match csd >> 126 {
        0 => {
            let read = (csd >> 80) & 15;
            if !(9..=11).contains(&read) {
                return None;
            }
            Some(((((csd >> 62) & 4095) + 1) << (((csd >> 47) & 7) + 2 + read - 9)) as u64)
        }
        1 => Some(((((csd >> 48) & 0x3fffff) + 1) * 1024) as u64),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scb_priority_and_full_span() {
        let rows: [u32; 12] = [0, 0x1000, 1, 0x2000, 0, 0x100, 0, 0, 0, 0, 0, 0x8000];
        let bytes = rows.map(u32::to_be_bytes);
        let reg = [0u32, 0x1010, 0, 0x10].map(u32::to_be_bytes);
        assert_eq!(
            translate(reg.as_flattened(), bytes.as_flattened(), 2, 2, 2),
            Some((0x100002010, 0x10))
        );
        assert_eq!(
            translate(reg.as_flattened(), &bytes.as_flattened()[..23], 2, 2, 2),
            None
        );
        let short = [0u32, 0x10ff, 0, 2].map(u32::to_be_bytes);
        assert_eq!(
            translate(short.as_flattened(), &bytes.as_flattened()[..24], 2, 2, 2),
            None
        );
    }
    #[test]
    fn csd_sector_units() {
        assert_eq!(sd_blocks((1 << 126) | (17 << 48)), Some(18 * 1024));
        assert_eq!(
            sd_blocks((9 << 80) | (127 << 62) | (3 << 47)),
            Some(128 * 32)
        );
        assert_eq!(sd_blocks(3 << 126), None);
        assert_eq!(sd_blocks(0), None);
    }
}
