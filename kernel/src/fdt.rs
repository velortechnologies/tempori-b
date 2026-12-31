//! Minimal read-only FDT walk: locate `/chosen` `bootargs` only. All multi-byte integers are **big-endian**.
#![allow(clippy::all, clippy::pedantic)]
// Bytecode walker: DT `*_cells` names + test blobs trip style lints.
// UART probe stack is exported only with `pi5-probe` (`lib.rs`); default `kernel` lib does not reference it.
#![cfg_attr(not(any(test, feature = "pi5-probe")), allow(dead_code))]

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

/// Copy the `stdout-path` property from `/chosen` into `buf`. Returns byte count, or `None` on parse error.
///
/// # Safety
/// `dtb` must be null or point to a valid FDT blob in device memory for the lifetime of this call.
pub unsafe fn copy_chosen_stdout_path(dtb: *const u8, buf: &mut [u8]) -> Option<usize> {
    let dtb = unsafe { dtb_effective_pointer(dtb) };
    if dtb.is_null() {
        return Some(0);
    }
    let tot = unsafe { read_totalsize(dtb)? };
    if tot > 16 * 1024 * 1024 {
        return None;
    }
    let blob = unsafe { core::slice::from_raw_parts(dtb, tot) };
    copy_chosen_prop_slice(blob, buf, b"stdout-path")
}

/// Parsed FDT layout (bounds for struct + strings blocks).
struct FdtLayout {
    struct_off: usize,
    struct_end: usize,
    strings_off: usize,
    strings_end: usize,
}

fn fdt_layout(blob: &[u8]) -> Option<FdtLayout> {
    let tot = blob.len();
    if tot < 40 {
        return None;
    }
    let off_struct = be_u32(blob, 8)? as usize;
    let off_strings = be_u32(blob, 12)? as usize;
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
    Some(FdtLayout {
        struct_off: off_struct,
        struct_end,
        strings_off: off_strings,
        strings_end,
    })
}

fn trim_nul(data: &[u8]) -> &[u8] {
    let end = data.iter().position(|&b| b == 0).unwrap_or(data.len());
    &data[..end]
}

fn path_normalize_in_place(buf: &mut [u8], len: &mut usize) {
    if *len == 0 {
        return;
    }
    if buf[0] != b'/' {
        let n = *len;
        if n + 1 > buf.len() {
            *len = 0;
            return;
        }
        buf.copy_within(0..n, 1);
        buf[0] = b'/';
        *len = n + 1;
    }
}

/// If `name` is `serial` + decimal digits, return the numeric suffix (e.g. `serial10` → 10).
fn serial_alias_index(name: &[u8]) -> Option<u32> {
    decimal_suffix_after_prefix(name, b"serial")
}

/// Same as [`serial_alias_index`] for `uart0` / `uart10` style aliases (Pi DTS uses both).
fn uart_alias_index(name: &[u8]) -> Option<u32> {
    decimal_suffix_after_prefix(name, b"uart")
}

fn decimal_suffix_after_prefix(name: &[u8], prefix: &[u8]) -> Option<u32> {
    let rest = name.strip_prefix(prefix)?;
    if rest.is_empty() {
        return None;
    }
    let mut n = 0u32;
    for &b in rest {
        if !matches!(b, b'0'..=b'9') {
            return None;
        }
        n = n.checked_mul(10)?.checked_add(u32::from(b - b'0'))?;
    }
    Some(n)
}

const MAX_ALIASES: usize = 48;

struct AliasTable {
    names: [[u8; 32]; MAX_ALIASES],
    name_lens: [u8; MAX_ALIASES],
    targets: [[u8; 160]; MAX_ALIASES],
    target_lens: [u8; MAX_ALIASES],
    len: usize,
}

impl AliasTable {
    const fn empty() -> Self {
        Self {
            names: [[0u8; 32]; MAX_ALIASES],
            name_lens: [0u8; MAX_ALIASES],
            targets: [[0u8; 160]; MAX_ALIASES],
            target_lens: [0u8; MAX_ALIASES],
            len: 0,
        }
    }

    fn push(&mut self, name: &[u8], target: &[u8]) -> Option<()> {
        if self.len >= MAX_ALIASES || name.is_empty() || name.len() > 31 || target.len() > 159 {
            return None;
        }
        let i = self.len;
        self.names[i][..name.len()].copy_from_slice(name);
        self.name_lens[i] = name.len().try_into().ok()?;
        self.targets[i][..target.len()].copy_from_slice(target);
        self.target_lens[i] = target.len().try_into().ok()?;
        self.len += 1;
        Some(())
    }

    fn find_target(&self, name: &[u8]) -> Option<&[u8]> {
        for i in 0..self.len {
            let nl = usize::from(self.name_lens[i]);
            if name == &self.names[i][..nl] {
                let tl = usize::from(self.target_lens[i]);
                return Some(&self.targets[i][..tl]);
            }
        }
        None
    }
}

/// All `/aliases` properties (names + string targets). Used to resolve `stdout-path` chains like
/// `uart0` → `serial0` → `/soc/...`.
fn collect_aliases(blob: &[u8], layout: &FdtLayout) -> Option<AliasTable> {
    let mut table = AliasTable::empty();
    let mut cur = layout.struct_off;
    let struct_end = layout.struct_end;
    let strings_off = layout.strings_off;
    let strings_end = layout.strings_end;

    let mut depth = 0usize;
    let mut path_buf = [0u8; 256];
    let mut path_len = 0usize;
    let mut path_snap = [0usize; 48];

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
                path_snap[depth] = path_len;
                depth = depth.checked_add(1)?;
                if depth >= 2 {
                    let seg = trim_nul(name);
                    if !seg.is_empty() {
                        let need = path_len.checked_add(1)?.checked_add(seg.len())?;
                        if need > path_buf.len() {
                            return None;
                        }
                        path_buf[path_len] = b'/';
                        path_buf[path_len + 1..need].copy_from_slice(seg);
                        path_len = need;
                    }
                }
            }
            FDT_END_NODE => {
                depth = depth.checked_sub(1)?;
                path_len = path_snap[depth];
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
                let pname = cstr_name_in_strings(blob, strings_off, strings_end, nameoff)?;
                if &path_buf[..path_len] == b"/aliases" {
                    let v = trim_nul(&blob[cur..data_end]);
                    table.push(pname, v)?;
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
    Some(table)
}

/// Resolve a device path or alias name to a full `/...` path using `/aliases` (chains, bounded).
/// Returns the byte length written to `out`.
fn resolve_device_path_into(table: &AliasTable, start: &[u8], out: &mut [u8]) -> Option<usize> {
    let mut scratch = [0u8; 160];
    let mut len = start.len().min(scratch.len());
    scratch[..len].copy_from_slice(&start[..len]);

    for _ in 0..8 {
        let cur = trim_nul(&scratch[..len]);
        if cur.is_empty() {
            return None;
        }
        if cur[0] == b'/' {
            let n = cur.len().min(out.len());
            out[..n].copy_from_slice(cur);
            return Some(n);
        }
        let next = table.find_target(cur)?;
        len = next.len().min(scratch.len());
        scratch[..len].copy_from_slice(next);
    }
    None
}

fn reg_first_address(reg: &[u8], address_cells: u32, size_cells: u32) -> Option<u64> {
    let cell = 4usize;
    let ac = usize::try_from(address_cells).ok()?;
    let sc = usize::try_from(size_cells).ok()?;
    let entry = ac.checked_add(sc)?.checked_mul(cell)?;
    if reg.len() < entry {
        return None;
    }
    match address_cells {
        1 => Some(u64::from(be_u32(reg, 0)?)),
        2 => Some((u64::from(be_u32(reg, 0)?) << 32) | u64::from(be_u32(reg, 4)?)),
        _ => None,
    }
}

/// BCM2712 / Pi 5: RP1 PL011 nodes use `reg` cells like `<0xc0 0x40030000 0x0 0x100>` under
/// `#address-cells = <2>`. That encodes an RP1-side bus address, **not** the CPU physical MMIO
/// window (Linux / firmware report `0x1c00030000` for the same UART). Map only that pattern so
/// other boards’ two-cell addresses pass through untouched.
fn bcm2712_rp1_reg_encoded_to_cpu_phys(encoded: u64) -> u64 {
    let hi = (encoded >> 32) as u32;
    let lo = (encoded & 0xffff_ffff) as u32;
    if hi == 0xc0 && (0x4000_0000..0x5000_0000).contains(&lo) {
        0x1c_0000_0000u64 + u64::from(lo - 0x4000_0000)
    } else {
        encoded
    }
}

/// Walk subtree starting at `cur` (must point at `FDT_BEGIN_NODE`).
/// Returns `(hit, bubble)` where `bubble` means a matching node with `reg` was found in this subtree.
fn walk_find_reg_clock(
    blob: &[u8],
    cur: &mut usize,
    struct_end: usize,
    strings_off: usize,
    strings_end: usize,
    path_buf: &mut [u8],
    path_len: &mut usize,
    depth: usize,
    path_snap: &mut [usize; 48],
    target_path: &[u8],
    parent_ac: u32,
    parent_sc: u32,
) -> Option<(Option<(u64, Option<u32>)>, bool)> {
    let tok = be_u32(blob, *cur)?;
    if tok != FDT_BEGIN_NODE {
        return None;
    }
    *cur = cur.checked_add(4)?;
    let (name, next) = read_cstr(blob, *cur, struct_end)?;
    *cur = next;
    if depth >= path_snap.len() {
        return None;
    }
    path_snap[depth] = *path_len;
    let d = depth.checked_add(1)?;
    if d >= 2 {
        let seg = trim_nul(name);
        if !seg.is_empty() {
            let need = path_len.checked_add(1)?.checked_add(seg.len())?;
            if need > path_buf.len() {
                return None;
            }
            path_buf[*path_len] = b'/';
            path_buf[*path_len + 1..need].copy_from_slice(seg);
            *path_len = need;
        }
    }

    let path_matches = *path_len == target_path.len() && &path_buf[..*path_len] == target_path;

    let mut child_ac = parent_ac;
    let mut child_sc = parent_sc;
    let mut reg_val: Option<u64> = None;
    let mut clk_val: Option<u32> = None;

    loop {
        if *cur >= struct_end {
            return None;
        }
        let tok = be_u32(blob, *cur)?;
        *cur = cur.checked_add(4)?;
        if *cur > struct_end {
            return None;
        }
        match tok {
            FDT_PROP => {
                let plen = be_u32(blob, *cur)? as usize;
                *cur = cur.checked_add(4)?;
                let nameoff = be_u32(blob, *cur)? as usize;
                *cur = cur.checked_add(4)?;
                let data_end = cur.checked_add(plen)?;
                if data_end > struct_end {
                    return None;
                }
                let pname = cstr_name_in_strings(blob, strings_off, strings_end, nameoff)?;
                let data = &blob[*cur..data_end];
                if pname == b"#address-cells" && plen >= 4 {
                    child_ac = be_u32(data, 0)?;
                } else if pname == b"#size-cells" && plen >= 4 {
                    child_sc = be_u32(data, 0)?;
                } else if path_matches {
                    if pname == b"reg" {
                        reg_val = reg_first_address(data, parent_ac, parent_sc)
                            .map(bcm2712_rp1_reg_encoded_to_cpu_phys);
                    } else if pname == b"clock-frequency" && plen >= 4 {
                        clk_val = Some(be_u32(data, 0)?);
                    }
                }
                *cur = align4(data_end);
                if *cur > struct_end {
                    return None;
                }
            }
            FDT_BEGIN_NODE => {
                *cur -= 4;
                let (sub, bubble) = walk_find_reg_clock(
                    blob,
                    cur,
                    struct_end,
                    strings_off,
                    strings_end,
                    path_buf,
                    path_len,
                    d,
                    path_snap,
                    target_path,
                    child_ac,
                    child_sc,
                )?;
                if bubble {
                    return Some((sub, true));
                }
            }
            FDT_END_NODE => {
                *path_len = path_snap[depth];
                if path_matches {
                    if let Some(addr) = reg_val {
                        return Some((Some((addr, clk_val)), true));
                    }
                }
                return Some((None, false));
            }
            FDT_NOP => {}
            FDT_END => return None,
            _ => return None,
        }
    }
}

fn find_reg_clock_for_path(
    blob: &[u8],
    layout: &FdtLayout,
    target_path: &[u8],
) -> Option<(u64, Option<u32>)> {
    let mut cur = layout.struct_off;
    let mut path_buf = [0u8; 256];
    let mut path_len = 0usize;
    let mut path_snap = [0usize; 48];
    let (hit, bubble) = walk_find_reg_clock(
        blob,
        &mut cur,
        layout.struct_end,
        layout.strings_off,
        layout.strings_end,
        &mut path_buf,
        &mut path_len,
        0,
        &mut path_snap,
        target_path,
        2,
        2,
    )?;
    if bubble { hit } else { None }
}

/// Copy `/chosen` `stdout-path`, resolve through `/aliases` when needed, normalize to a `/` path in `out`.
/// Returns length of the path in `out`, or `None` on parse error.
pub fn chosen_stdout_resolved_path(blob: &[u8], out: &mut [u8]) -> Option<usize> {
    let layout = fdt_layout(blob)?;
    let mut raw = [0u8; 256];
    let n = copy_chosen_prop_slice(blob, &mut raw, b"stdout-path")?;
    if n == 0 {
        return None;
    }
    let mut tmp = [0u8; 256];
    let path_part = trim_nul(&raw[..n]);
    let path_part = if let Some(colon) = path_part.iter().position(|&b| b == b':') {
        &path_part[..colon]
    } else {
        path_part
    };
    if path_part.is_empty() {
        return None;
    }
    let table = collect_aliases(blob, &layout)?;
    let rlen = resolve_device_path_into(&table, path_part, &mut tmp)?;
    let mut wlen = rlen;
    if wlen > out.len() {
        return None;
    }
    out[..wlen].copy_from_slice(&tmp[..wlen]);
    path_normalize_in_place(out, &mut wlen);
    Some(wlen)
}

/// DT-backed UART MMIO target for bring-up probes. Immutable snapshot — no device model.
pub struct UartCandidate {
    label: [u8; 48],
    label_len: u8,
    base: u64,
    clock_hz: Option<u32>,
}

impl Default for UartCandidate {
    fn default() -> Self {
        Self {
            label: [0u8; 48],
            label_len: 0,
            base: 0,
            clock_hz: None,
        }
    }
}

impl UartCandidate {
    pub fn label_bytes(&self) -> &[u8] {
        &self.label[..usize::from(self.label_len)]
    }

    pub fn base(&self) -> u64 {
        self.base
    }

    pub fn clock_hz(&self) -> Option<u32> {
        self.clock_hz
    }

    /// When DT enumeration yields no MMIO UART (parse quirks / `reg` decode), Pi bring-up still needs a mouthpiece.
    #[allow(dead_code)] // `pi5-probe` binary only; not exercised by this module's unit tests.
    pub fn probe_fallback_pl011(mmio_base: u64) -> Self {
        const L: &[u8] = b"fallback-pl011";
        let mut u = Self::default();
        u.label[..L.len()].copy_from_slice(L);
        u.label_len = L.len() as u8;
        u.base = mmio_base;
        u.clock_hz = None;
        u
    }
}

/// PL011 divisors for **115200 8N1** from a UART reference clock (`clock-frequency` in DT), integer-rounded `FBRD`.
pub fn pl011_divisors_115200(clock_hz: u32) -> (u32, u32) {
    const BAUD: u64 = 115_200;
    let num = u64::from(clock_hz);
    let den = 16 * BAUD;
    if den == 0 {
        return (1, 0);
    }
    let ibrd = u32::try_from(num / den).unwrap_or(1);
    let rem = num % den;
    let fbrd = u32::try_from((rem.saturating_mul(64).saturating_add(den / 2)) / den).unwrap_or(0);
    if fbrd >= 64 {
        (ibrd.saturating_add(1), 0)
    } else {
        (ibrd, fbrd)
    }
}

fn push_candidate(
    out: &mut [UartCandidate],
    count: &mut usize,
    label: &[u8],
    base: u64,
    clock_hz: Option<u32>,
) -> Option<()> {
    let i = *count;
    if i >= out.len() || label.is_empty() || label.len() > out[0].label.len() {
        return None;
    }
    out[i].label = [0u8; 48];
    out[i].label[..label.len()].copy_from_slice(label);
    out[i].label_len = label.len().try_into().ok()?;
    out[i].base = base;
    out[i].clock_hz = clock_hz;
    *count += 1;
    Some(())
}

fn base_already_listed(out: &[UartCandidate], n: usize, base: u64) -> bool {
    out[..n].iter().any(|c| c.base == base)
}

/// Enumerate UART MMIO bases from the FDT: resolved `stdout-path` first, then `serialN` and `uartN`
/// aliases (numeric order), deduplicated by `reg` address. Pi 5 / real boards: **DT only** — no compile-time UART base.
///
/// Returns the number of entries written to `out`, or `None` if the blob is malformed.
pub fn enumerate_uart_probe_targets(blob: &[u8], out: &mut [UartCandidate]) -> Option<usize> {
    let layout = fdt_layout(blob)?;
    let table = collect_aliases(blob, &layout)?;

    let mut stdout_norm = [0u8; 256];
    let mut stdout_norm_len: Option<usize> = None;
    let mut raw_stdout = [0u8; 256];
    if let Some(n) =
        copy_chosen_prop_slice(blob, &mut raw_stdout, b"stdout-path").filter(|&n| n > 0)
    {
        let path_part = trim_nul(&raw_stdout[..n]);
        let path_part = if let Some(colon) = path_part.iter().position(|&b| b == b':') {
            &path_part[..colon]
        } else {
            path_part
        };
        if !path_part.is_empty()
            && let Some(rlen) = resolve_device_path_into(&table, path_part, &mut stdout_norm)
        {
            let mut wlen = rlen;
            path_normalize_in_place(&mut stdout_norm, &mut wlen);
            stdout_norm_len = Some(wlen);
        }
    }

    let mut path_buf = [0u8; 256];
    let mut count = 0usize;

    if let Some(wlen) = stdout_norm_len
        && let Some((base, clk)) = find_reg_clock_for_path(blob, &layout, &stdout_norm[..wlen])
    {
        push_candidate(out, &mut count, b"stdout-path", base, clk)?;
    }

    let mut order = [(0u32, 0usize); MAX_ALIASES];
    let mut n_order = 0usize;
    for i in 0..table.len {
        let nl = usize::from(table.name_lens[i]);
        let name = &table.names[i][..nl];
        if let Some(idx) = serial_alias_index(name).or_else(|| uart_alias_index(name)) {
            order[n_order] = (idx, i);
            n_order += 1;
        }
    }
    for i in 1..n_order {
        let k = order[i].0;
        let mut j = i;
        while j > 0 && order[j - 1].0 > k {
            order.swap(j - 1, j);
            j -= 1;
        }
    }

    let mut work = [0u8; 256];
    for k in 0..n_order {
        let ai = order[k].1;
        let nl = usize::from(table.name_lens[ai]);
        let name = &table.names[ai][..nl];
        let tl = usize::from(table.target_lens[ai]);
        let tgt = &table.targets[ai][..tl];
        let rlen = resolve_device_path_into(&table, tgt, &mut work)?;
        if rlen > path_buf.len() {
            return None;
        }
        path_buf[..rlen].copy_from_slice(&work[..rlen]);
        let mut wlen = rlen;
        path_normalize_in_place(&mut path_buf, &mut wlen);
        let full = &path_buf[..wlen];
        if let Some(sw) = stdout_norm_len
            && sw == wlen
            && full == &stdout_norm[..sw]
        {
            continue;
        }
        let Some((base, clk)) = find_reg_clock_for_path(blob, &layout, full) else {
            continue;
        };
        if base_already_listed(out, count, base) {
            continue;
        }
        push_candidate(out, &mut count, name, base, clk)?;
    }

    Some(count)
}

/// # Safety
/// `dtb` must be null or point to a valid FDT blob for the duration of the call.
#[allow(dead_code)] // `pi5-probe` binary only; tests use [`enumerate_uart_probe_targets`] on slices.
pub unsafe fn enumerate_uart_probe_targets_dtb(
    dtb: *const u8,
    out: &mut [UartCandidate],
) -> Option<usize> {
    let dtb = unsafe { dtb_effective_pointer(dtb) };
    if dtb.is_null() {
        return Some(0);
    }
    let tot = unsafe { read_totalsize(dtb)? };
    if tot > 16 * 1024 * 1024 {
        return None;
    }
    let blob = unsafe { core::slice::from_raw_parts(dtb, tot) };
    enumerate_uart_probe_targets(blob, out)
}

/// Parse the `@HEXADDR` unit-address suffix from a DT node path or alias-resolved path.
///
/// Examples: `b"/soc/serial@107d001000"` → `Some(0x107d001000)`, `b"serial0"` → `None`.
pub fn fdt_at_hex_addr(path: &[u8]) -> Option<u64> {
    let at = path.iter().rposition(|&b| b == b'@')?;
    let hex = &path[at + 1..];
    // Strip optional trailing `:baudrate` suffix (stdout-path can be `path:options`)
    let hex = if let Some(colon) = hex.iter().position(|&b| b == b':') {
        &hex[..colon]
    } else {
        hex
    };
    if hex.is_empty() {
        return None;
    }
    let mut val: u64 = 0;
    for &b in hex {
        let nibble = match b {
            b'0'..=b'9' => b - b'0',
            b'a'..=b'f' => b - b'a' + 10,
            b'A'..=b'F' => b - b'A' + 10,
            _ => return None,
        };
        val = val.checked_shl(4)?.checked_add(u64::from(nibble))?;
    }
    Some(val)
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
    #[cfg(board = "qemu_virt")]
    {
        let fallback = QEMU_VIRT_DTB_RAM_BASE as *const u8;
        if unsafe { fdt_magic_valid(fallback) } {
            return fallback;
        }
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

/// View the whole FDT blob as a byte slice (same size bound as [`copy_chosen_bootargs`]).
///
/// # Safety
/// `dtb` must be null or point to a valid FDT for the duration of the returned slice.
pub unsafe fn dtb_as_slice(dtb: *const u8) -> Option<&'static [u8]> {
    let dtb = unsafe { dtb_effective_pointer(dtb) };
    if dtb.is_null() {
        return None;
    }
    let tot = unsafe { read_totalsize(dtb)? };
    if tot > 16 * 1024 * 1024 {
        return None;
    }
    Some(unsafe { core::slice::from_raw_parts(dtb, tot) })
}

fn copy_chosen_bootargs_slice(blob: &[u8], buf: &mut [u8]) -> Option<usize> {
    copy_chosen_prop_slice(blob, buf, b"bootargs")
}

/// Linux ramdisk hand-off via DT `/chosen` (QEMU `-initrd`, Pi firmware when initrd is used):
/// `linux,initrd-start` and `linux,initrd-end` as physical addresses (FDT **big-endian**).
/// Each property is typically **8 bytes** (`u64` BE) or **4 bytes** (`u32` BE) on smaller cells.
///
/// Returns `(start, end)` with `end` **exclusive** (Linux convention: last byte + 1).
pub fn chosen_linux_initrd_bounds(blob: &[u8]) -> Option<(u64, u64)> {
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
    let mut start_prop: Option<&[u8]> = None;
    let mut end_prop: Option<&[u8]> = None;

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
                    {
                        let data = &blob[cur..data_end];
                        if pname == b"linux,initrd-start" {
                            start_prop = Some(data);
                        } else if pname == b"linux,initrd-end" {
                            end_prop = Some(data);
                        }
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

    let start = fdt_prop_phys_u64(start_prop?)?;
    let end = fdt_prop_phys_u64(end_prop?)?;
    (end > start).then_some((start, end))
}

fn fdt_prop_phys_u64(data: &[u8]) -> Option<u64> {
    match data.len() {
        8 => Some(u64::from_be_bytes(data.try_into().ok()?)),
        4 => Some(u64::from(u32::from_be_bytes(data.try_into().ok()?))),
        _ => None,
    }
}

/// Walk the FDT struct and copy the named property from `/chosen` into `buf`.
fn copy_chosen_prop_slice(blob: &[u8], buf: &mut [u8], prop_name: &[u8]) -> Option<usize> {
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
                        && pname == prop_name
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

/// PCIe host bridge window from a `pci-host-ecam-generic` node.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PciHost {
    pub ecam_base: u64,
    pub ecam_size: u64,
    pub bus_start: u8,
    pub bus_end: u8,
    /// First 32-bit MMIO `ranges` entry: CPU base, PCI base and size.
    pub mmio32_cpu: u64,
    pub mmio32_pci: u64,
    pub mmio32_size: u64,
}

/// One flattened `interrupt-map` row resolved to a GIC INTID (`32 + SPI`).
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct IntxEntry {
    pub unit_hi: u32,
    pub pin: u32,
    pub intid: u32,
}

/// PCI INTx routing: `interrupt-map-mask` (hi cell, pin) plus up to [`IntxMap::MAX`] rows.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct IntxMap {
    pub mask_hi: u32,
    pub mask_pin: u32,
    pub len: usize,
    pub rows: [IntxEntry; IntxMap::MAX],
}

impl IntxMap {
    pub const MAX: usize = 16;

    /// INTID for `devfn` (`dev << 3 | fn`) and pin `1..=4`, after masking.
    pub fn lookup(&self, devfn: u8, pin: u8) -> Option<u32> {
        let hi = (u32::from(devfn) << 8) & self.mask_hi;
        let pin = u32::from(pin) & self.mask_pin;
        self.rows[..self.len]
            .iter()
            .find(|r| r.unit_hi == hi && r.pin == pin)
            .map(|r| r.intid)
    }
}

/// `(offset, len)` of a property body inside the blob.
type Span = (usize, usize);

#[derive(Default)]
struct PciScan {
    root_ac: u32,
    root_sc: u32,
    /// `(phandle, #address-cells, #interrupt-cells)` of root children.
    parents: [(u32, u32, u32); 16],
    parents_len: usize,
    found: bool,
    ac: u32,
    sc: u32,
    ic: u32,
    reg: Option<Span>,
    bus_range: Option<Span>,
    ranges: Option<Span>,
    mask: Option<Span>,
    map: Option<Span>,
}

fn cells_at(blob: &[u8], off: usize, n: u32) -> Option<u64> {
    let mut v = 0u64;
    for i in 0..n as usize {
        v = (v << 32) | u64::from(be_u32(blob, off + 4 * i)?);
    }
    Some(v)
}

fn prop_u32(blob: &[u8], data: usize, len: usize) -> Option<u32> {
    if len == 4 { be_u32(blob, data) } else { None }
}

fn scan_pci(blob: &[u8]) -> Option<PciScan> {
    if be_u32(blob, 0)? != FDT_MAGIC {
        return None;
    }
    let l = fdt_layout(blob)?;
    let mut s = PciScan {
        root_ac: 2,
        root_sc: 1,
        sc: 2,
        ..PciScan::default()
    };
    let (mut cur, mut depth) = (l.struct_off, 0usize);
    // Properties of the current root child.
    let (mut phandle, mut ac, mut ic, mut pci) = (0u32, 0u32, 0u32, false);
    let mut cand = PciScan::default();
    while cur + 4 <= l.struct_end {
        let token = be_u32(blob, cur)?;
        cur += 4;
        match token {
            FDT_BEGIN_NODE => {
                let (_, next) = read_cstr(blob, cur, l.struct_end)?;
                cur = next;
                depth += 1;
                if depth == 2 {
                    (phandle, ac, ic, pci) = (0, 0, 0, false);
                    cand = PciScan {
                        ac: 3,
                        sc: 2,
                        ic: 1,
                        ..PciScan::default()
                    };
                }
            }
            FDT_END_NODE => {
                if depth == 2 {
                    if pci && !s.found {
                        s.found = true;
                        (s.ac, s.sc, s.ic) = (cand.ac, cand.sc, cand.ic);
                        (s.reg, s.bus_range, s.ranges) = (cand.reg, cand.bus_range, cand.ranges);
                        (s.mask, s.map) = (cand.mask, cand.map);
                    } else if phandle != 0 && s.parents_len < s.parents.len() {
                        s.parents[s.parents_len] = (phandle, ac, ic);
                        s.parents_len += 1;
                    }
                }
                depth = depth.checked_sub(1)?;
            }
            FDT_PROP => {
                let len = be_u32(blob, cur)? as usize;
                let nameoff = be_u32(blob, cur + 4)? as usize;
                let data = cur + 8;
                let end = data.checked_add(len)?;
                if end > l.struct_end {
                    return None;
                }
                let key = cstr_name_in_strings(blob, l.strings_off, l.strings_end, nameoff)?;
                let span = Some((data, len));
                match (depth, key) {
                    (1, b"#address-cells") => s.root_ac = prop_u32(blob, data, len)?,
                    (1, b"#size-cells") => s.root_sc = prop_u32(blob, data, len)?,
                    (2, b"phandle") => phandle = prop_u32(blob, data, len)?,
                    (2, b"#address-cells") => {
                        ac = prop_u32(blob, data, len)?;
                        cand.ac = ac;
                    }
                    (2, b"#interrupt-cells") => {
                        ic = prop_u32(blob, data, len)?;
                        cand.ic = ic;
                    }
                    (2, b"#size-cells") => cand.sc = prop_u32(blob, data, len)?,
                    (2, b"compatible") => {
                        pci |= blob[data..end]
                            .split(|b| *b == 0)
                            .any(|c| c == b"pci-host-ecam-generic");
                    }
                    (2, b"reg") => cand.reg = span,
                    (2, b"bus-range") => cand.bus_range = span,
                    (2, b"ranges") => cand.ranges = span,
                    (2, b"interrupt-map-mask") => cand.mask = span,
                    (2, b"interrupt-map") => cand.map = span,
                    _ => {}
                }
                cur = align4(end);
            }
            FDT_NOP => {}
            FDT_END => break,
            _ => return None,
        }
    }
    s.found.then_some(s)
}

/// PCIe ECAM window and first 32-bit MMIO range of the `pci-host-ecam-generic` node.
pub fn pci_host(blob: &[u8]) -> Option<PciHost> {
    let s = scan_pci(blob)?;
    let (reg, reg_len) = s.reg?;
    if reg_len < 4 * (s.root_ac + s.root_sc) as usize || s.ac != 3 {
        return None;
    }
    let ecam_base = cells_at(blob, reg, s.root_ac)?;
    let ecam_size = cells_at(blob, reg + 4 * s.root_ac as usize, s.root_sc)?;
    let (bus_start, bus_end) = match s.bus_range {
        Some((o, 8)) => (be_u32(blob, o)? as u8, be_u32(blob, o + 4)? as u8),
        _ => (0, 0xff),
    };
    let (ranges, ranges_len) = s.ranges?;
    let stride = 4 * (3 + s.root_ac + s.sc) as usize;
    let mut mmio = None;
    let mut off = ranges;
    while off + stride <= ranges + ranges_len {
        // phys.hi bits 25:24 = address space (2 = 32-bit memory).
        if (be_u32(blob, off)? >> 24) & 3 == 2 {
            mmio = Some(off);
            break;
        }
        off += stride;
    }
    let off = mmio?;
    Some(PciHost {
        ecam_base,
        ecam_size,
        bus_start,
        bus_end,
        mmio32_pci: cells_at(blob, off + 4, 2)?,
        mmio32_cpu: cells_at(blob, off + 12, s.root_ac)?,
        mmio32_size: cells_at(blob, off + 12 + 4 * s.root_ac as usize, s.sc)?,
    })
}

/// Parse `interrupt-map` of the PCIe host into SPI-only rows (`INTID = 32 + SPI`).
pub fn pci_intx_map(blob: &[u8]) -> Option<IntxMap> {
    let s = scan_pci(blob)?;
    let (mask, mask_len) = s.mask?;
    let (map, map_len) = s.map?;
    if mask_len != 16 || s.ac != 3 || s.ic != 1 {
        return None;
    }
    let mut out = IntxMap {
        mask_hi: be_u32(blob, mask)?,
        mask_pin: be_u32(blob, mask + 12)?,
        ..IntxMap::default()
    };
    let (mut off, end) = (map, map + map_len);
    while off + 20 <= end {
        let (hi, pin, ph) = (
            be_u32(blob, off)?,
            be_u32(blob, off + 12)?,
            be_u32(blob, off + 16)?,
        );
        let &(_, pac, pic) = s.parents[..s.parents_len].iter().find(|p| p.0 == ph)?;
        let spec = off + 20 + 4 * pac as usize;
        off = spec + 4 * pic as usize;
        if off > end || pic < 2 {
            return None;
        }
        // GIC specifier: <type number flags>; type 0 = SPI.
        if be_u32(blob, spec)? == 0 && out.len < IntxMap::MAX {
            out.rows[out.len] = IntxEntry {
                unit_hi: hi & out.mask_hi,
                pin: pin & out.mask_pin,
                intid: 32 + be_u32(blob, spec + 4)?,
            };
            out.len += 1;
        }
    }
    Some(out)
}

/// GIC INTID (SPI + 32) for `devfn` (`dev << 3 | fn`) and pin `1..=4` through `interrupt-map`.
pub fn pci_intx_spi(blob: &[u8], devfn: u8, pin: u8) -> Option<u32> {
    pci_intx_map(blob)?.lookup(devfn, pin)
}

/// One `dma-ranges` window: bus addresses `[bus, bus + size)` alias CPU `[cpu, cpu + size)`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DmaRange {
    pub bus: u64,
    pub cpu: u64,
    pub size: u64,
}

impl DmaRange {
    /// Bus address equals the physical address (no translation, any span).
    pub const IDENTITY: Self = Self {
        bus: 0,
        cpu: 0,
        size: u64::MAX,
    };

    /// Bus address for `[pa, pa + len)`, or `None` if the span leaves the window.
    pub fn to_bus(&self, pa: u64, len: u64) -> Option<u64> {
        let end = pa.checked_add(len)?;
        let window_end = self.cpu.checked_add(self.size)?;
        if pa < self.cpu || end > window_end {
            return None;
        }
        self.bus.checked_add(pa - self.cpu)
    }
}

/// First `dma-ranges` row of the root child `node_path` (`b"/soc"`; a `@unit` suffix matches).
/// An empty `dma-ranges;` means identity.
pub fn dma_range(blob: &[u8], node_path: &[u8]) -> Option<DmaRange> {
    let want = node_path.strip_prefix(b"/")?;
    if be_u32(blob, 0)? != FDT_MAGIC {
        return None;
    }
    let l = fdt_layout(blob)?;
    let (mut cur, mut depth) = (l.struct_off, 0usize);
    let (mut root_ac, mut ac, mut sc) = (2u32, 2u32, 1u32);
    let mut hit = false;
    let mut span: Option<Span> = None;
    while cur + 4 <= l.struct_end {
        let token = be_u32(blob, cur)?;
        cur += 4;
        match token {
            FDT_BEGIN_NODE => {
                let (name, next) = read_cstr(blob, cur, l.struct_end)?;
                cur = next;
                depth += 1;
                if depth == 2 {
                    hit = name == want
                        || name
                            .strip_prefix(want)
                            .is_some_and(|r| r.first() == Some(&b'@'));
                    (ac, sc, span) = (2, 1, None);
                }
            }
            FDT_END_NODE => {
                if depth == 2 && hit {
                    let (off, len) = span?;
                    if len == 0 {
                        return Some(DmaRange::IDENTITY);
                    }
                    let row = 4 * (ac + root_ac + sc) as usize;
                    if len < row {
                        return None;
                    }
                    return Some(DmaRange {
                        bus: cells_at(blob, off, ac)?,
                        cpu: cells_at(blob, off + 4 * ac as usize, root_ac)?,
                        size: cells_at(blob, off + 4 * (ac + root_ac) as usize, sc)?,
                    });
                }
                depth = depth.checked_sub(1)?;
            }
            FDT_PROP => {
                let len = be_u32(blob, cur)? as usize;
                let nameoff = be_u32(blob, cur + 4)? as usize;
                let data = cur + 8;
                let end = data.checked_add(len)?;
                if end > l.struct_end {
                    return None;
                }
                let key = cstr_name_in_strings(blob, l.strings_off, l.strings_end, nameoff)?;
                match (depth, key) {
                    (1, b"#address-cells") => root_ac = prop_u32(blob, data, len)?,
                    (2, b"#address-cells") => ac = prop_u32(blob, data, len)?,
                    (2, b"#size-cells") => sc = prop_u32(blob, data, len)?,
                    (2, b"dma-ranges") => span = Some((data, len)),
                    _ => {}
                }
                cur = align4(end);
            }
            FDT_NOP => {}
            FDT_END => break,
            _ => return None,
        }
    }
    None
}

/// 2 MiB blocks `[first, end)` that cover a boot blob of `len` bytes at `pa`.
/// `None` for an empty blob, an overflow, or a span past `limit`.
pub fn boot_blob_blocks(pa: u64, len: u64, limit: u64) -> Option<(u64, u64)> {
    const BLOCK: u64 = 2 << 20;
    let end = pa.checked_add(len).filter(|e| len != 0 && *e <= limit)?;
    Some((pa & !(BLOCK - 1), end.div_ceil(BLOCK) * BLOCK))
}

pub mod controller;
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

    fn strings_block(keys: &[&str]) -> (Vec<u8>, Vec<u32>) {
        let mut blob = Vec::new();
        let mut offs = Vec::new();
        for k in keys {
            offs.push(blob.len() as u32);
            blob.extend_from_slice(k.as_bytes());
            blob.push(0);
        }
        (blob, offs)
    }

    fn push_begin(v: &mut Vec<u8>, name: &str) {
        v.extend_from_slice(&be_u32_w(FDT_BEGIN_NODE));
        let start = v.len();
        v.extend_from_slice(name.as_bytes());
        v.push(0);
        while (v.len() - start) % 4 != 0 {
            v.push(0);
        }
    }

    fn push_prop(v: &mut Vec<u8>, nameoff: u32, data: &[u8]) {
        v.extend_from_slice(&be_u32_w(FDT_PROP));
        v.extend_from_slice(&be_u32_w(data.len() as u32));
        v.extend_from_slice(&be_u32_w(nameoff));
        v.extend_from_slice(data);
        while v.len() % 4 != 0 {
            v.push(0);
        }
    }

    fn push_end(v: &mut Vec<u8>) {
        v.extend_from_slice(&be_u32_w(FDT_END_NODE));
    }

    /// `/chosen` `stdout-path` = `serial10`, `/aliases`, two `uart@` nodes with `reg` + `clock-frequency`.
    fn dtb_uart_stdout_and_serial_aliases() -> Vec<u8> {
        let keys = [
            "chosen",
            "stdout-path",
            "aliases",
            "serial0",
            "serial10",
            "reg",
            "clock-frequency",
            "uart0",
        ];
        let (strings, o) = strings_block(&keys);
        let o_stdout = o[1];
        let o_s0 = o[3];
        let o_s10 = o[4];
        let o_reg = o[5];
        let o_clk = o[6];
        let o_uart0 = o[7];

        let reg1000: [u8; 16] = [0, 0, 0, 0, 0, 0, 0x10, 0, 0, 0, 0, 0, 0, 0, 0x01, 0];
        let reg2000: [u8; 16] = [0, 0, 0, 0, 0, 0, 0x20, 0, 0, 0, 0, 0, 0, 0, 0x01, 0];
        let clk48 = 48_000_000u32.to_be_bytes();

        let mut st = Vec::new();
        push_begin(&mut st, "");
        push_begin(&mut st, "chosen");
        push_prop(&mut st, o_stdout, b"serial10");
        push_end(&mut st);
        push_begin(&mut st, "aliases");
        push_prop(&mut st, o_s0, b"/uart@1000");
        push_prop(&mut st, o_s10, b"/uart@2000");
        push_prop(&mut st, o_uart0, b"serial0");
        push_end(&mut st);
        push_begin(&mut st, "uart@1000");
        push_prop(&mut st, o_reg, &reg1000);
        push_prop(&mut st, o_clk, &clk48);
        push_end(&mut st);
        push_begin(&mut st, "uart@2000");
        push_prop(&mut st, o_reg, &reg2000);
        push_end(&mut st);
        push_end(&mut st);
        st.extend_from_slice(&be_u32_w(FDT_END));

        let size_struct = st.len();
        let strings_len = strings.len();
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

        blob[off_struct..off_struct + size_struct].copy_from_slice(&st);
        blob[off_strings..off_strings + strings_len].copy_from_slice(&strings);

        blob
    }

    #[test]
    fn chosen_stdout_resolves_alias_chain() {
        let dtb = dtb_uart_stdout_and_serial_aliases();
        let mut out = [0u8; 128];
        let n = chosen_stdout_resolved_path(&dtb, &mut out).expect("resolve");
        assert_eq!(&out[..n], b"/uart@2000");
    }

    #[test]
    fn enumerate_stdout_then_serial_aliases_numeric_order() {
        let dtb = dtb_uart_stdout_and_serial_aliases();
        let mut buf: [UartCandidate; 8] = core::array::from_fn(|_| UartCandidate::default());
        let n = enumerate_uart_probe_targets(&dtb, &mut buf).expect("enumerate");
        assert_eq!(n, 2);
        assert_eq!(buf[0].base(), 0x2000);
        assert_eq!(buf[0].label_bytes(), b"stdout-path");
        assert_eq!(buf[0].clock_hz(), None);
        assert_eq!(buf[1].base(), 0x1000);
        assert_eq!(buf[1].label_bytes(), b"serial0");
        assert_eq!(buf[1].clock_hz(), Some(48_000_000));
    }

    #[test]
    fn pl011_divisors_match_lab_guesses() {
        assert_eq!(pl011_divisors_115200(9_216_000), (5, 0));
        assert_eq!(pl011_divisors_115200(48_000_000), (26, 3));
        assert_eq!(pl011_divisors_115200(50_000_000), (27, 8));
    }

    /// Pi 5 RP1 PL011 `reg = <0xc0 0x40030000 0x0 0x100>` → CPU physical `0x1c00030000`.
    fn dtb_rp1_style_uart_reg_stdout() -> Vec<u8> {
        let keys = ["chosen", "stdout-path", "aliases", "serial0", "reg"];
        let (strings, o) = strings_block(&keys);
        let o_stdout = o[1];
        let o_s0 = o[3];
        let o_reg = o[4];

        let reg_rp1: [u8; 16] = {
            let mut r = [0u8; 16];
            r[0..4].copy_from_slice(&0xc0u32.to_be_bytes());
            r[4..8].copy_from_slice(&0x4003_0000u32.to_be_bytes());
            r[8..12].copy_from_slice(&0u32.to_be_bytes());
            r[12..16].copy_from_slice(&0x100u32.to_be_bytes());
            r
        };

        let mut st = Vec::new();
        push_begin(&mut st, "");
        push_begin(&mut st, "chosen");
        push_prop(&mut st, o_stdout, b"serial0");
        push_end(&mut st);
        push_begin(&mut st, "aliases");
        push_prop(&mut st, o_s0, b"/rp1uart");
        push_end(&mut st);
        push_begin(&mut st, "rp1uart");
        push_prop(&mut st, o_reg, &reg_rp1);
        push_end(&mut st);
        push_end(&mut st);
        st.extend_from_slice(&be_u32_w(FDT_END));

        let size_struct = st.len();
        let strings_len = strings.len();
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

        blob[off_struct..off_struct + size_struct].copy_from_slice(&st);
        blob[off_strings..off_strings + strings_len].copy_from_slice(&strings);

        blob
    }

    #[test]
    fn rp1_reg_fixup_maps_pcie_view_to_cpu_phys() {
        assert_eq!(
            bcm2712_rp1_reg_encoded_to_cpu_phys(0xC0_4003_0000),
            0x1c0003_0000
        );
    }

    #[test]
    fn enumerate_rp1_reg_cells_maps_to_cpu_phys() {
        let dtb = dtb_rp1_style_uart_reg_stdout();
        let mut buf: [UartCandidate; 4] = core::array::from_fn(|_| UartCandidate::default());
        let n = enumerate_uart_probe_targets(&dtb, &mut buf).expect("enumerate");
        assert_eq!(n, 1);
        assert_eq!(buf[0].base(), 0x1c0003_0000);
        assert_eq!(buf[0].label_bytes(), b"stdout-path");
    }

    #[test]
    fn virt_reservations_and_limits() {
        let (strings, o) = strings_block(&[
            "#address-cells",
            "#size-cells",
            "reg",
            "linux,initrd-start",
            "linux,initrd-end",
        ]);
        let mut st = Vec::new();
        push_begin(&mut st, "");
        for k in 0..2 {
            push_prop(&mut st, o[k], &2u32.to_be_bytes());
        }
        push_begin(&mut st, "memory@40000000");
        push_prop(
            &mut st,
            o[2],
            &[0x40000000u64.to_be_bytes(), 0x08000000u64.to_be_bytes()].concat(),
        );
        push_end(&mut st);
        push_begin(&mut st, "reserved-memory");
        push_begin(&mut st, "carveout@42000000");
        push_prop(
            &mut st,
            o[2],
            &[0x42000000u64.to_be_bytes(), 4097u64.to_be_bytes()].concat(),
        );
        push_end(&mut st);
        push_end(&mut st);
        push_begin(&mut st, "chosen");
        push_prop(&mut st, o[3], &0x43000000u32.to_be_bytes());
        push_prop(&mut st, o[4], &0x43004000u32.to_be_bytes());
        push_end(&mut st);
        push_end(&mut st);
        st.extend_from_slice(&FDT_END.to_be_bytes());
        let mut b = Vec::new();
        for v in [
            FDT_MAGIC,
            (72 + st.len() + strings.len()) as u32,
            72,
            72 + st.len() as u32,
            40,
            17,
            16,
            0,
            strings.len() as u32,
            st.len() as u32,
        ] {
            b.extend_from_slice(&v.to_be_bytes());
        }
        for v in [0x41000000u64, 4096, 0, 0] {
            b.extend_from_slice(&v.to_be_bytes());
        }
        b.extend(st);
        b.extend(strings);
        let info = parse_bank(&b, false).unwrap();
        assert_eq!(info.bytes, 128 << 20);
        assert_eq!(
            &info.reserved[..3],
            &[
                (0x41000000, 0x41001000),
                (0x42000000, 0x42001001),
                (0x43000000, 0x43004000)
            ]
        );
        let at = b
            .windows(8)
            .position(|w| w == 0x08000000u64.to_be_bytes())
            .unwrap();
        b[at..at + 8].copy_from_slice(&(4u64 << 30).to_be_bytes());
        assert!(parse_bank(&b, false).is_none());
        b[at..at + 8].copy_from_slice(&0x08000000u64.to_be_bytes());
        b[40..48].copy_from_slice(&u64::MAX.to_be_bytes());
        assert!(parse_bank(&b, false).is_none());
        assert!(parse_bank(&b[..b.len() - 1], false).is_none());
    }
    #[test]
    fn bcm2711_low_bank() {
        let (strings, o) = strings_block(&["#address-cells", "#size-cells", "reg"]);
        let mut st = Vec::new();
        push_begin(&mut st, "");
        push_prop(&mut st, o[0], &2u32.to_be_bytes());
        push_prop(&mut st, o[1], &1u32.to_be_bytes());
        push_begin(&mut st, "memory@0");
        push_prop(&mut st, o[2], &[0, 0, 0, 0, 0, 0, 0, 0, 0x30, 0, 0, 0]);
        push_end(&mut st);
        push_end(&mut st);
        st.extend_from_slice(&FDT_END.to_be_bytes());
        let mut b = Vec::new();
        for v in [
            FDT_MAGIC,
            (56 + st.len() + strings.len()) as u32,
            56,
            56 + st.len() as u32,
            40,
            17,
            16,
            0,
            strings.len() as u32,
            st.len() as u32,
        ] {
            b.extend_from_slice(&v.to_be_bytes());
        }
        b.resize(56, 0);
        b.extend(st);
        b.extend(strings);
        assert_eq!(parse_bank(&b, true).unwrap().bytes, 768 << 20);
        assert!(parse_bank(&b, false).is_none());
    }
    fn minimal_dtb_chosen_initrd(start: u64, end: u64) -> Vec<u8> {
        let keys = ["linux,initrd-start", "linux,initrd-end"];
        let (strings, o) = strings_block(&keys);
        let o_s = o[0];
        let o_e = o[1];
        let sb = start.to_be_bytes();
        let eb = end.to_be_bytes();
        let mut st = Vec::new();
        push_begin(&mut st, "");
        push_begin(&mut st, "chosen");
        push_prop(&mut st, o_s, &sb);
        push_prop(&mut st, o_e, &eb);
        push_end(&mut st);
        push_end(&mut st);
        st.extend_from_slice(&be_u32_w(FDT_END));

        let size_struct = st.len();
        let strings_len = strings.len();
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

        blob[off_struct..off_struct + size_struct].copy_from_slice(&st);
        blob[off_strings..off_strings + strings_len].copy_from_slice(&strings);

        blob
    }

    fn assemble(st: &[u8], strings: &[u8]) -> Vec<u8> {
        let off_rsv = 40usize;
        let off_struct = align4(off_rsv + 16);
        let off_strings = off_struct + st.len();
        let totalsize = off_strings + strings.len();

        let mut blob = vec![0u8; totalsize];
        blob[0..4].copy_from_slice(&be_u32_w(FDT_MAGIC));
        blob[4..8].copy_from_slice(&(totalsize as u32).to_be_bytes());
        blob[8..12].copy_from_slice(&(off_struct as u32).to_be_bytes());
        blob[12..16].copy_from_slice(&(off_strings as u32).to_be_bytes());
        blob[16..20].copy_from_slice(&(off_rsv as u32).to_be_bytes());
        blob[20..24].copy_from_slice(&be_u32_w(17));
        blob[24..28].copy_from_slice(&be_u32_w(16));
        blob[32..36].copy_from_slice(&(strings.len() as u32).to_be_bytes());
        blob[36..40].copy_from_slice(&(st.len() as u32).to_be_bytes());
        blob[off_struct..off_struct + st.len()].copy_from_slice(st);
        blob[off_strings..].copy_from_slice(strings);
        blob
    }

    fn cells(v: &[u32]) -> Vec<u8> {
        v.iter().flat_map(|c| c.to_be_bytes()).collect()
    }

    /// QEMU `virt` DTB subset (values from `-machine dumpdtb`, QEMU 10.1): GICv3 + `pcie@10000000`.
    fn virt_pcie_dtb(ecam_base: u64, ecam_size: u64) -> Vec<u8> {
        let keys = [
            "#address-cells",
            "#size-cells",
            "#interrupt-cells",
            "phandle",
            "compatible",
            "reg",
            "bus-range",
            "ranges",
            "interrupt-map-mask",
            "interrupt-map",
        ];
        let (strings, o) = strings_block(&keys);
        let mut map = Vec::new();
        for slot in 0..4u32 {
            for pin in 1..=4u32 {
                let spi = 3 + (slot + pin - 1) % 4;
                map.extend(cells(&[slot << 11, 0, 0, pin, 0x8002, 0, 0, 0, spi, 4]));
            }
        }
        let mut st = Vec::new();
        push_begin(&mut st, "");
        push_prop(&mut st, o[0], &cells(&[2]));
        push_prop(&mut st, o[1], &cells(&[2]));
        push_begin(&mut st, "intc@8000000");
        push_prop(&mut st, o[3], &cells(&[0x8002]));
        push_prop(&mut st, o[0], &cells(&[2]));
        push_prop(&mut st, o[2], &cells(&[3]));
        push_end(&mut st);
        push_begin(&mut st, "pcie@10000000");
        push_prop(&mut st, o[4], b"pci-host-ecam-generic\0");
        push_prop(&mut st, o[0], &cells(&[3]));
        push_prop(&mut st, o[1], &cells(&[2]));
        push_prop(&mut st, o[2], &cells(&[1]));
        push_prop(
            &mut st,
            o[5],
            &cells(&[
                (ecam_base >> 32) as u32,
                ecam_base as u32,
                (ecam_size >> 32) as u32,
                ecam_size as u32,
            ]),
        );
        push_prop(&mut st, o[6], &cells(&[0, 0xff]));
        push_prop(
            &mut st,
            o[7],
            &cells(&[
                0x100_0000,
                0,
                0,
                0,
                0x3eff_0000,
                0,
                0x1_0000,
                0x200_0000,
                0,
                0x1000_0000,
                0,
                0x1000_0000,
                0,
                0x2eff_0000,
                0x300_0000,
                0x80,
                0,
                0x80,
                0,
                0x80,
                0,
            ]),
        );
        push_prop(&mut st, o[8], &cells(&[0x1800, 0, 0, 7]));
        push_prop(&mut st, o[9], &map);
        push_end(&mut st);
        push_end(&mut st);
        st.extend_from_slice(&be_u32_w(FDT_END));
        assemble(&st, &strings)
    }

    #[test]
    fn pci_host_reads_high_ecam_and_mmio32() {
        let dtb = virt_pcie_dtb(0x40_1000_0000, 0x1000_0000);

        let h = pci_host(&dtb).unwrap();

        assert_eq!(h.ecam_base, 0x40_1000_0000);
        assert_eq!(h.ecam_size, 0x1000_0000);
        assert_eq!((h.bus_start, h.bus_end), (0, 0xff));
        assert_eq!(h.mmio32_cpu, 0x1000_0000);
        assert_eq!(h.mmio32_size, 0x2eff_0000);
    }

    #[test]
    fn pci_host_reads_low_ecam() {
        let dtb = virt_pcie_dtb(0x3f00_0000, 0x100_0000);

        assert_eq!(pci_host(&dtb).unwrap().ecam_base, 0x3f00_0000);
    }

    #[test]
    fn pci_intx_follows_interrupt_map_swizzle() {
        let dtb = virt_pcie_dtb(0x40_1000_0000, 0x1000_0000);

        // virt: slot s, pin p (1..=4) -> SPI 3 + (s + p - 1) % 4 -> INTID 32 + SPI.
        assert_eq!(pci_intx_spi(&dtb, 0 << 3, 1), Some(32 + 3));
        assert_eq!(pci_intx_spi(&dtb, 1 << 3, 1), Some(32 + 4));
        assert_eq!(pci_intx_spi(&dtb, 2 << 3, 2), Some(32 + 6));
        assert_eq!(pci_intx_spi(&dtb, 1 << 3, 0), None);
    }

    #[test]
    fn pci_host_absent_returns_none() {
        assert_eq!(pci_host(&minimal_dtb_bootargs(b"x")), None);
    }

    /// Zero 2 W / `raspi3ap` shape: root 32-bit cells, `memory@0`, QEMU-style 32-bit initrd cells.
    fn zero_dtb(ram_bytes: u32, initrd: Option<(u32, u32)>) -> Vec<u8> {
        let keys = [
            "#address-cells",
            "#size-cells",
            "device_type",
            "reg",
            "linux,initrd-start",
            "linux,initrd-end",
        ];
        let (strings, o) = strings_block(&keys);
        let mut st = Vec::new();
        push_begin(&mut st, "");
        push_prop(&mut st, o[0], &cells(&[1]));
        push_prop(&mut st, o[1], &cells(&[1]));
        push_begin(&mut st, "memory@0");
        push_prop(&mut st, o[2], b"memory\0");
        push_prop(&mut st, o[3], &cells(&[0, ram_bytes]));
        push_end(&mut st);
        push_begin(&mut st, "chosen");
        if let Some((a, b)) = initrd {
            push_prop(&mut st, o[4], &cells(&[a]));
            push_prop(&mut st, o[5], &cells(&[b]));
        }
        push_end(&mut st);
        push_end(&mut st);
        st.extend_from_slice(&be_u32_w(FDT_END));
        assemble(&st, &strings)
    }

    #[test]
    fn boot_blob_blocks_cover_span() {
        let limit = 0x3f00_0000;

        assert_eq!(
            boot_blob_blocks(0x0820_0000, 0x1000, limit),
            Some((0x0820_0000, 0x0840_0000))
        );
        assert_eq!(
            boot_blob_blocks(0x083f_f000, 0x2000, limit),
            Some((0x0820_0000, 0x0860_0000))
        );
        assert_eq!(boot_blob_blocks(0x3eff_f000, 0x2000, limit), None);
        assert_eq!(boot_blob_blocks(0x0820_0000, 0, limit), None);
        assert_eq!(boot_blob_blocks(u64::MAX, 2, limit), None);
    }
    /// `zero_dtb` plus `/soc` with one `dma-ranges` row `<bus cpu size>` (all 32-bit cells).
    fn zero_dtb_with_soc_dma_ranges(bus: u32, cpu: u32, size: u32) -> Vec<u8> {
        let keys = ["#address-cells", "#size-cells", "dma-ranges"];
        let (strings, o) = strings_block(&keys);
        let mut st = Vec::new();
        push_begin(&mut st, "");
        push_prop(&mut st, o[0], &cells(&[1]));
        push_prop(&mut st, o[1], &cells(&[1]));
        push_begin(&mut st, "soc");
        push_prop(&mut st, o[0], &cells(&[1]));
        push_prop(&mut st, o[1], &cells(&[1]));
        push_prop(&mut st, o[2], &cells(&[bus, cpu, size]));
        push_end(&mut st);
        push_end(&mut st);
        st.extend_from_slice(&be_u32_w(FDT_END));
        assemble(&st, &strings)
    }

    #[test]
    fn bcm2837_dma_ranges_alias() {
        let dtb = zero_dtb_with_soc_dma_ranges(0xc000_0000, 0, 0x3f00_0000);

        let r = dma_range(&dtb, b"/soc").unwrap();

        assert_eq!(
            r,
            DmaRange {
                bus: 0xc000_0000,
                cpu: 0,
                size: 0x3f00_0000
            }
        );
        assert_eq!(r.to_bus(0x0100_0000, 4096), Some(0xc100_0000));
        assert_eq!(r.to_bus(0x3eff_f000, 0x2000), None);
    }

    #[test]
    fn identity_range_keeps_pa() {
        assert_eq!(
            DmaRange::IDENTITY.to_bus(0x4800_0000, 4096),
            Some(0x4800_0000)
        );
    }

    #[test]
    fn missing_dma_ranges_returns_none() {
        let dtb = zero_dtb(0x2000_0000, None);

        assert_eq!(dma_range(&dtb, b"/soc"), None);
    }

    #[test]
    fn zero_bank_at_zero_from_memory_node() {
        let dtb = zero_dtb(0x2000_0000, Some((0x0800_0000, 0x0810_0000)));

        let ram = parse_bank(&dtb, true).unwrap();

        assert_eq!(ram.bytes, 0x2000_0000);
        assert_eq!(ram.reserved[0], (0x0800_0000, 0x0810_0000));
    }

    #[test]
    fn zero_chosen_initrd_cells_32bit() {
        let dtb = zero_dtb(0x2000_0000, Some((0x0800_0000, 0x0810_0000)));

        assert_eq!(
            chosen_linux_initrd_bounds(&dtb),
            Some((0x0800_0000, 0x0810_0000))
        );
    }

    #[test]
    fn virt_bank_still_rejects_32bit_cells() {
        let dtb = zero_dtb(0x2000_0000, None);

        assert!(parse_bank(&dtb, false).is_none());
    }

    #[test]
    fn chosen_linux_initrd_bounds_reads_u64_pair() {
        let start = 0x4004_0000u64;
        let end = 0x4005_0000u64;
        let dtb = minimal_dtb_chosen_initrd(start, end);
        assert_eq!(chosen_linux_initrd_bounds(&dtb), Some((start, end)));
    }
}

/// Boot profile for virt: a single contiguous bank and fixed reservations.
/// Unsupported layouts fail closed rather than exposing unverified pages.
#[derive(Clone, Copy, Debug)]
pub struct VirtRam {
    pub bytes: u64,
    pub reserved: [(u64, u64); 64],
    count: usize,
}
impl VirtRam {
    fn reserve(&mut self, addr: u64, size: u64) -> Option<()> {
        if size != 0 {
            *self.reserved.get_mut(self.count)? = (addr, addr.checked_add(size)?);
            self.count += 1;
        }
        Some(())
    }
}
pub fn virt_ram(blob: &[u8]) -> Option<VirtRam> {
    parse_bank(blob, cfg!(any(board = "rpi4", board = "rpi_zero2w")))
}
fn parse_bank(blob: &[u8], pi: bool) -> Option<VirtRam> {
    if be_u32(blob, 0)? != FDT_MAGIC || be_u32(blob, 4)? as usize != blob.len() {
        return None;
    }
    let l = fdt_layout(blob)?;

    let bank = if pi { 0 } else { QEMU_VIRT_DTB_RAM_BASE };
    let mut ram = VirtRam {
        bytes: 0,
        reserved: [(0, 0); 64],
        count: 0,
    };
    let mut off = be_u32(blob, 16)? as usize;
    if off < 40 || off % 8 != 0 {
        return None;
    }
    loop {
        if off + 16 > l.struct_off {
            return None;
        }
        let (a, b) = (be_u64(blob, off)?, be_u64(blob, off + 8)?);
        if a == 0 && b == 0 {
            break;
        }
        ram.reserve(a, b)?;
        off += 16;
    }
    let mut cur = l.struct_off;
    let mut depth = 0usize;
    let (mut ac, mut sc) = (0, 0);
    let (mut mem, mut reserved, mut chosen) = (false, false, false);
    let (mut start, mut end) = (None, None);
    let mut reg = false;
    let mut root = false;
    while cur + 4 <= l.struct_end {
        let token = be_u32(blob, cur)?;
        cur += 4;
        match token {
            FDT_BEGIN_NODE => {
                let (name, next) = read_cstr(blob, cur, l.struct_end)?;
                cur = next;
                depth += 1;
                if depth == 1 {
                    if root || !name.is_empty() {
                        return None;
                    }
                    root = true;
                }
                if depth == 2 {
                    mem = name == b"memory" || name.starts_with(b"memory@");
                    reserved = name == b"reserved-memory";
                    chosen = name == b"chosen";
                    reg = false;
                }
                if reserved && depth == 3 {
                    reg = false;
                }
                if reserved && depth > 3 {
                    return None;
                }
            }
            FDT_END_NODE => {
                if ((mem && depth == 2) || (!pi && reserved && depth == 3)) && !reg {
                    return None;
                }
                if depth == 2 {
                    mem = false;
                    reserved = false;
                    chosen = false;
                }
                depth = depth.checked_sub(1)?;
            }
            FDT_PROP => {
                if depth == 0 {
                    return None;
                }
                let len = be_u32(blob, cur)? as usize;
                let key = cstr_name_in_strings(
                    blob,
                    l.strings_off,
                    l.strings_end,
                    be_u32(blob, cur + 4)? as usize,
                )?;
                cur += 8;
                if cur + len > l.struct_end {
                    return None;
                }
                let v = &blob[cur..cur + len];
                cur = align4(cur + len);
                if depth == 1 {
                    match key {
                        b"#address-cells" => ac = be_u32(v, 0)?,
                        b"#size-cells" => sc = be_u32(v, 0)?,
                        _ => {}
                    }
                }
                if chosen && depth == 2 {
                    match key {
                        b"linux,initrd-start" => {
                            if start.replace(fdt_prop_phys_u64(v)?).is_some() {
                                return None;
                            }
                        }
                        b"linux,initrd-end" => {
                            if end.replace(fdt_prop_phys_u64(v)?).is_some() {
                                return None;
                            }
                        }
                        _ => {}
                    }
                }
                if reserved && depth == 2 {
                    match key {
                        b"#address-cells" if be_u32(v, 0)? != ac => return None,
                        b"#size-cells" if be_u32(v, 0)? != sc => return None,
                        b"ranges" if !v.is_empty() => return None,
                        _ => {}
                    }
                }
                if mem && depth == 2 && key == b"status" && !matches!(trim_nul(v), b"ok" | b"okay")
                {
                    return None;
                }
                if key == b"reg" && ((mem && depth == 2) || (reserved && depth == 3)) {
                    let stride = 4 * (ac + sc) as usize;
                    if reg || len == 0 || len % stride != 0 {
                        return None;
                    }
                    reg = true;
                    for pair in v.chunks_exact(stride) {
                        let (a, n) = (cells_at(pair, 0, ac)?, cells_at(pair, 4 * ac as usize, sc)?);
                        if n == 0 {
                            return None;
                        }
                        if mem {
                            if pi && a >= 128 << 20 {
                                continue;
                            }
                            if ram.bytes != 0
                                || a != bank
                                || n < 16 << 20
                                || n > 3 << 30
                                || n % 4096 != 0
                            {
                                return None;
                            }
                            ram.bytes = n;
                        } else {
                            ram.reserve(a, n)?
                        }
                    }
                }
            }
            FDT_NOP => {}
            FDT_END => {
                let cells_ok = if pi {
                    matches!(ac, 1 | 2) && matches!(sc, 1 | 2)
                } else {
                    ac == 2 && sc == 2
                };
                if depth != 0 || !cells_ok || ram.bytes == 0 {
                    return None;
                }
                match (start, end) {
                    (Some(a), Some(b)) if a >= bank && a < b && b <= bank + ram.bytes => {
                        ram.reserve(a, b - a)?
                    }
                    (None, None) => {}
                    _ => return None,
                }
                return Some(ram);
            }
            _ => return None,
        }
    }
    None
}
