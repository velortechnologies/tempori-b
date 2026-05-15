//! Read-only **POSIX ustar** linear scan: no heap, reject GNU/PAX extended headers (`rtos/meetings/usermode-1`).

const BLOCK: usize = 512;
const TMAGIC: &[u8] = b"ustar\0";
const TMAGIC_ALT: &[u8] = b"ustar ";
const TVERSION: &[u8] = b"00";

/// Normalized path must match **exactly** (e.g. `/sbin/init`).
pub fn find_ustar_file_payload<'a>(
    blob: &'a [u8],
    want_path: &[u8],
) -> Result<Option<&'a [u8]>, &'static str> {
    let mut off = 0usize;
    while off <= blob.len() {
        if off == blob.len() {
            return Ok(None);
        }
        let hdr_end = off.checked_add(BLOCK).ok_or("tar: offset overflow")?;
        if hdr_end > blob.len() {
            return Err("tar: truncated header");
        }
        let hdr = &blob[off..hdr_end];
        if hdr.iter().all(|&b| b == 0) {
            return Ok(None);
        }
        validate_ustar_header(hdr)?;
        let size = parse_octal_field(&hdr[124..136]).ok_or("tar: bad size field")?;
        let typeflag = hdr[156];
        let path = full_path_from_header(hdr)?;
        let data_start = hdr_end;
        let data_len = usize::try_from(size).map_err(|_| "tar: size too large")?;
        let padded = data_len
            .checked_add(BLOCK - 1)
            .ok_or("tar: size overflow")?
            / BLOCK
            * BLOCK;
        let data_end = data_start
            .checked_add(padded)
            .ok_or("tar: data end overflow")?;
        if data_end > blob.len() {
            return Err("tar: truncated file body");
        }
        let payload = &blob[data_start..data_start + data_len];
        let is_reg = typeflag == 0 || typeflag == b'0';
        if is_reg && path.as_slice() == want_path {
            return Ok(Some(payload));
        }
        off = data_end;
    }
    Ok(None)
}

struct PathBuf {
    bytes: [u8; 256],
    len: usize,
}

impl PathBuf {
    fn as_slice(&self) -> &[u8] {
        &self.bytes[..self.len]
    }
}

fn trim_nul_space(mut s: &[u8]) -> &[u8] {
    while let Some((&l, r)) = s.split_last() {
        if l == 0 || l == b' ' {
            s = r;
        } else {
            break;
        }
    }
    s
}

fn full_path_from_header(hdr: &[u8]) -> Result<PathBuf, &'static str> {
    let name = trim_nul_space(&hdr[0..100]);
    let prefix = trim_nul_space(&hdr[345..500]);
    let mut out = PathBuf {
        bytes: [0u8; 256],
        len: 0,
    };
    if prefix.is_empty() {
        if name.is_empty() {
            return Err("tar: empty path");
        }
        if name[0] == b'/' {
            out.len = name.len().min(out.bytes.len());
            out.bytes[..out.len].copy_from_slice(&name[..out.len]);
        } else {
            if 1 + name.len() > out.bytes.len() {
                return Err("tar: path too long");
            }
            out.bytes[0] = b'/';
            out.bytes[1..1 + name.len()].copy_from_slice(name);
            out.len = 1 + name.len();
        }
    } else {
        let need = 1 + prefix.len() + 1 + name.len();
        if need > out.bytes.len() {
            return Err("tar: path too long");
        }
        out.bytes[0] = b'/';
        let mut w = 1usize;
        out.bytes[w..w + prefix.len()].copy_from_slice(prefix);
        w += prefix.len();
        out.bytes[w] = b'/';
        w += 1;
        if !name.is_empty() {
            out.bytes[w..w + name.len()].copy_from_slice(name);
            w += name.len();
        }
        out.len = w;
    }
    Ok(out)
}

fn validate_ustar_header(hdr: &[u8]) -> Result<(), &'static str> {
    let magic = &hdr[257..263];
    if magic != TMAGIC && magic != TMAGIC_ALT {
        return Err("tar: not ustar (magic)");
    }
    if &hdr[263..265] != TVERSION {
        return Err("tar: bad ustar version");
    }
    let tf = hdr[156];
    match tf {
        0 | b'0' | b'5' | b'1' | b'2' => {}
        b'L' | b'K' | b'x' | b'g' | b'X' => return Err("tar: extended/long header not supported"),
        _ => return Err("tar: unsupported typeflag"),
    }
    verify_checksum(hdr)?;
    Ok(())
}

fn parse_octal_field(field: &[u8]) -> Option<u64> {
    let mut acc: u64 = 0;
    let mut any = false;
    for &b in field {
        if b == 0 || b == b' ' {
            continue;
        }
        if !(b'0'..=b'7').contains(&b) {
            return None;
        }
        any = true;
        acc = acc.checked_mul(8)?.checked_add(u64::from(b - b'0'))?;
    }
    any.then_some(acc)
}

fn verify_checksum(hdr: &[u8]) -> Result<(), &'static str> {
    let stored = parse_octal_field(&hdr[148..156]).ok_or("tar: bad checksum field")?;
    let mut sum: u64 = 0;
    for (i, &b) in hdr.iter().enumerate() {
        let v = if (148..156).contains(&i) {
            u64::from(b' ')
        } else {
            u64::from(b)
        };
        sum = sum.wrapping_add(v);
    }
    if sum != stored {
        return Err("tar: checksum mismatch");
    }
    Ok(())
}

#[cfg(test)]
fn tar_fixture_write_octal(dst: &mut [u8], val: u64) {
    let s = format!("{val:o}\0");
    let b = s.as_bytes();
    let n = b.len().min(dst.len());
    dst[..n].copy_from_slice(&b[..n]);
}

#[cfg(test)]
fn tar_fixture_write_checksum(blk: &mut [u8; BLOCK]) {
    blk[148..156].fill(b' ');
    let mut sum = 0u64;
    for &x in blk.iter() {
        sum = sum.wrapping_add(u64::from(x));
    }
    let t = format!("{sum:06o}\0 ");
    let tb = t.as_bytes();
    let n = tb.len().min(8);
    blk[148..148 + n].copy_from_slice(&tb[..n]);
}

/// Single-file ustar with `sbin/init` → `/sbin/init` (host tests + usermode-1 integration).
#[cfg(test)]
pub(crate) fn tar_fixture_sbin_init(payload: &[u8]) -> Vec<u8> {
    let mut blk = [0u8; BLOCK];
    let path_name = b"sbin/init";
    let name_len = path_name.len().min(100);
    blk[0..name_len].copy_from_slice(&path_name[..name_len]);
    tar_fixture_write_octal(&mut blk[124..136], payload.len() as u64);
    blk[156] = b'0';
    blk[257..263].copy_from_slice(TMAGIC);
    blk[263..265].copy_from_slice(TVERSION);
    tar_fixture_write_checksum(&mut blk);
    let mut out = Vec::new();
    out.extend_from_slice(&blk);
    out.extend_from_slice(payload);
    let pad = (BLOCK - (payload.len() % BLOCK)) % BLOCK;
    out.extend(core::iter::repeat(0u8).take(pad));
    out.extend_from_slice(&[0u8; BLOCK]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_octal(dst: &mut [u8], val: u64) {
        let s = format!("{val:o}\0");
        let b = s.as_bytes();
        let n = b.len().min(dst.len());
        dst[..n].copy_from_slice(&b[..n]);
    }

    fn ustar_write_checksum(blk: &mut [u8; BLOCK]) {
        blk[148..156].fill(b' ');
        let mut sum = 0u64;
        for &x in blk.iter() {
            sum = sum.wrapping_add(u64::from(x));
        }
        let t = format!("{sum:06o}\0 ");
        let tb = t.as_bytes();
        let n = tb.len().min(8);
        blk[148..148 + n].copy_from_slice(&tb[..n]);
    }

    fn build_tar_one_file(path_name: &[u8], prefix: &[u8], payload: &[u8]) -> Vec<u8> {
        let mut blk = [0u8; BLOCK];
        let name_len = path_name.len().min(100);
        blk[0..name_len].copy_from_slice(&path_name[..name_len]);
        let pre_len = prefix.len().min(155);
        blk[345..345 + pre_len].copy_from_slice(&prefix[..pre_len]);
        write_octal(&mut blk[124..136], payload.len() as u64);
        blk[156] = b'0';
        blk[257..263].copy_from_slice(TMAGIC);
        blk[263..265].copy_from_slice(TVERSION);
        ustar_write_checksum(&mut blk);
        let mut out = Vec::new();
        out.extend_from_slice(&blk);
        out.extend_from_slice(payload);
        let pad = (BLOCK - (payload.len() % BLOCK)) % BLOCK;
        out.extend(core::iter::repeat(0u8).take(pad));
        out.extend_from_slice(&[0u8; BLOCK]);
        out
    }

    #[test]
    fn finds_sbin_init() {
        let elf = crate::elf_aarch64::synth_elf_exec();
        let tar = super::tar_fixture_sbin_init(&elf);
        let got = find_ustar_file_payload(&tar, b"/sbin/init")
            .expect("scan")
            .expect("found");
        assert_eq!(got, elf.as_slice());
    }

    #[test]
    fn missing_file() {
        let tar = build_tar_one_file(b"other", b"", b"x");
        assert!(
            find_ustar_file_payload(&tar, b"/sbin/init")
                .expect("scan")
                .is_none()
        );
    }

    #[test]
    fn truncated_blob() {
        let elf = crate::elf_aarch64::synth_elf_exec();
        let mut tar = super::tar_fixture_sbin_init(&elf);
        // Header (512) + padded payload (512) + zero block — cut inside padded span.
        tar.truncate(512 + 200);
        assert_eq!(
            find_ustar_file_payload(&tar, b"/sbin/init"),
            Err("tar: truncated file body")
        );
    }

    #[test]
    fn pax_type_rejected() {
        let mut tar = build_tar_one_file(b"sbin/init", b"", b"hi");
        tar[156] = b'x';
        assert_eq!(
            find_ustar_file_payload(&tar, b"/sbin/init"),
            Err("tar: extended/long header not supported")
        );
    }
}
