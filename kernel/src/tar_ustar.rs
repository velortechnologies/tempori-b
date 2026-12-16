//! Read-only **POSIX ustar** linear scan: no heap, reject GNU/PAX extended headers (`rtos/meetings/usermode-1`).

const BLOCK: usize = 512;
const TMAGIC: &[u8] = b"ustar\0";
const TMAGIC_ALT: &[u8] = b"ustar ";
const TVERSION: &[u8] = b"00";

/// Walk the entire image, borrowing names and contents directly from the archive.
pub(crate) fn walk<'a>(
    blob: &'a [u8],
    mut visit: impl FnMut(&'a [u8], &'a [u8], Option<&'a [u8]>) -> Result<(), &'static str>,
) -> Result<(), &'static str> {
    let mut off = 0usize;
    loop {
        let hdr_end = off.checked_add(BLOCK).ok_or("tar: offset overflow")?;
        if hdr_end > blob.len() {
            return Err("tar: truncated header");
        }
        let hdr = &blob[off..hdr_end];
        if hdr.iter().all(|&b| b == 0) {
            return if blob[off..].iter().all(|&b| b == 0) {
                Ok(())
            } else {
                Err("tar: data after end marker")
            };
        }
        validate_ustar_header(hdr)?;
        let size = parse_octal_field(&hdr[124..136]).ok_or("tar: bad size field")?;
        let typeflag = hdr[156];
        let prefix = field(&hdr[345..500])?;
        let name = field(&hdr[..100])?;
        if name.is_empty() {
            return Err("tar: empty path");
        }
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
        let data = match typeflag {
            0 | b'0' => Some(payload),
            b'5' if payload.is_empty() => None,
            b'5' => return Err("tar: directory with data"),
            _ => return Err("tar: links not supported"),
        };
        visit(prefix, name, data)?;
        off = data_end;
    }
}

fn field(bytes: &[u8]) -> Result<&[u8], &'static str> {
    let n = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    if bytes[n..].iter().any(|&b| b != 0) {
        return Err("tar: malformed path field");
    }
    Ok(&bytes[..n])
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

    use crate::ramfs::{MAX_NODES, RamFs};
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
        let got = RamFs::mount(&tar).unwrap().read(b"/sbin/init").unwrap();
        assert_eq!(got.as_ptr(), tar[BLOCK..].as_ptr());
        assert_eq!(got, elf.as_slice());
    }

    #[test]
    fn missing_file() {
        let tar = build_tar_one_file(b"other", b"", b"x");
        assert_eq!(
            RamFs::mount(&tar).unwrap().read(b"/sbin/init"),
            Err("ramfs: not found")
        );
    }

    #[test]
    fn truncated_blob() {
        let elf = crate::elf_aarch64::synth_elf_exec();
        let mut tar = super::tar_fixture_sbin_init(&elf);
        // Header (512) + padded payload (512) + zero block — cut inside padded span.
        tar.truncate(512 + 200);
        assert_eq!(
            RamFs::mount(&tar).map(|_| ()),
            Err("tar: truncated file body")
        );
    }

    #[test]
    fn pax_type_rejected() {
        let mut tar = build_tar_one_file(b"sbin/init", b"", b"hi");
        tar[156] = b'x';
        assert_eq!(
            RamFs::mount(&tar).map(|_| ()),
            Err("tar: extended/long header not supported")
        );
    }

    fn join(mut a: Vec<u8>, b: Vec<u8>) -> Vec<u8> {
        a.truncate(a.len() - BLOCK);
        a.extend(b);
        a
    }

    #[test]
    fn tree_and_empty_file() {
        let tar = join(
            build_tar_one_file(b"bsh", b"bin", b""),
            build_tar_one_file(b"./bin/tool", b"", b"hello"),
        );
        let fs = RamFs::mount(&tar).unwrap();
        let root: Vec<_> = fs.read_dir(b"/").unwrap().collect();
        assert_eq!(root.len(), 1);
        assert!(root[0].is_dir);
        assert_eq!(root[0].name, b"bin");
        let files: Vec<_> = fs.read_dir(b"//bin/./").unwrap().collect();
        assert_eq!(files.len(), 2);
        assert!(!files[0].is_dir);
        assert_eq!(files[1].size, 5);
        assert_eq!(fs.read(b"/bin/bsh"), Ok(&b""[..]));
        assert_eq!(fs.read(b"/bin/tool"), Ok(&b"hello"[..]));
        assert!(fs.read_dir(b"/bin/tool").is_err());
        for path in [
            b"/bin".as_slice(),
            b"bin/tool",
            b"/bin/tool/",
            b"/bin/../tool",
            b"/bin/tool\0",
        ] {
            assert!(fs.read(path).is_err());
        }
    }

    #[test]
    fn directories_and_links() {
        let mut tar = build_tar_one_file(b"empty/", b"", b"");
        for flag in [b'5', b'1', b'2'] {
            tar[156] = flag;
            ustar_write_checksum((&mut tar[..BLOCK]).try_into().unwrap());
            if flag == b'5' {
                assert_eq!(
                    RamFs::mount(&tar)
                        .unwrap()
                        .read_dir(b"/empty")
                        .unwrap()
                        .count(),
                    0
                );
            } else {
                assert!(RamFs::mount(&tar).is_err());
            }
        }
    }

    #[test]
    fn collisions_and_traversal() {
        for name in [b"./a".as_slice(), b"a/b", b"../bad", b"b/../bad"] {
            let tar = join(
                build_tar_one_file(b"a", b"", b"1"),
                build_tar_one_file(name, b"", b"2"),
            );
            assert!(RamFs::mount(&tar).is_err());
        }
        assert!(
            RamFs::mount(&join(
                build_tar_one_file(b"a/b", b"", b""),
                build_tar_one_file(b"a", b"", b"")
            ))
            .is_err()
        );
    }

    #[test]
    fn validate_after_init() {
        let mut tar = join(
            tar_fixture_sbin_init(b"ok"),
            build_tar_one_file(b"file", b"", b"x"),
        );
        tar[2 * BLOCK] ^= 1;
        assert!(RamFs::mount(&tar).is_err());
    }

    #[test]
    fn bounded_node_count() {
        let mut tar = vec![0; BLOCK];
        for i in 1..MAX_NODES {
            tar = join(tar, build_tar_one_file(i.to_string().as_bytes(), b"", b""));
        }
        assert_eq!(
            RamFs::mount(&tar).unwrap().read_dir(b"/").unwrap().count(),
            MAX_NODES - 1
        );
        let full = join(tar, build_tar_one_file(b"extra", b"", b""));
        assert_eq!(RamFs::mount(&full).err(), Some("ramfs: node limit"));
    }
}
