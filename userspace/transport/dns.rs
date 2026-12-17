//! One IN A question, bounded compression traversal and CNAME following.
pub fn query(id: u16, name: &[u8], out: &mut [u8]) -> Option<usize> {
    let name = name.strip_suffix(b".").unwrap_or(name);
    if name.len() > 253 {
        return None;
    }
    out.get_mut(..12)?.fill(0);
    out[..2].copy_from_slice(&id.to_be_bytes());
    out[2] = 1;
    out[5] = 1;
    let mut i = 12;
    for part in name.split(|b| *b == b'.') {
        if !(1..=63).contains(&part.len())
            || part[0] == b'-'
            || part.last() == Some(&b'-')
            || !part.iter().all(|c| c.is_ascii_alphanumeric() || *c == b'-')
        {
            return None;
        }
        *out.get_mut(i)? = part.len() as u8;
        i += 1;
        out.get_mut(i..i + part.len())?.copy_from_slice(part);
        i += part.len();
    }
    out.get_mut(i..i + 5)?.copy_from_slice(&[0, 0, 1, 0, 1]);
    Some(i + 5)
}
fn word(p: &[u8], i: usize) -> Option<usize> {
    Some(u16::from_be_bytes(p.get(i..i + 2)?.try_into().ok()?) as usize)
}
fn name(p: &[u8], cursor: &mut usize, out: &mut [u8; 255]) -> Option<usize> {
    let mut i = *cursor;
    let mut resume = None;
    let mut n = 0;
    for _ in 0..144 {
        let len = *p.get(i)? as usize;
        if len >= 192 {
            let at = word(p, i)? & 0x3fff;
            if at >= i || at < 12 {
                return None;
            }
            resume.get_or_insert(i + 2);
            i = at;
            continue;
        }
        if len > 63 {
            return None;
        }
        out.get_mut(n..n + len + 1)?
            .copy_from_slice(p.get(i..i + len + 1)?);
        n += len + 1;
        i += len + 1;
        if len == 0 {
            *cursor = resume.unwrap_or(i);
            return Some(n);
        }
    }
    None
}
pub fn negative(q: &[u8], p: &[u8]) -> bool {
    q.len() >= 17
        && p.len() >= q.len()
        && p[..2] == q[..2]
        && p[2] & 0xf8 == 0x80
        && p[4..6] == [0, 1]
        && p[12..q.len()].eq_ignore_ascii_case(&q[12..])
        && (p[3] & 15 != 0 || p[2] & 2 != 0 || p[6..8] == [0, 0])
}
pub fn answer(q: &[u8], p: &[u8]) -> Option<[u8; 4]> {
    if p.get(..2)? != q.get(..2)? || word(p, 2)? & 0xfa0f != 0x8000 || word(p, 4)? != 1 {
        return None;
    }
    let count = word(p, 6)?;
    if count > 64 {
        return None;
    }
    let mut target = [0; 255];
    let mut owner = [0; 255];
    let mut i = 12;
    let mut len = name(p, &mut i, &mut target)?;
    if !target[..len].eq_ignore_ascii_case(q.get(12..q.len().checked_sub(4)?)?)
        || p.get(i..i + 4)? != [0, 1, 0, 1]
    {
        return None;
    }
    let start = i + 4;
    for _ in 0..9 {
        i = start;
        let mut alias = false;
        for _ in 0..count {
            let n = name(p, &mut i, &mut owner)?;
            let kind = word(p, i)?;
            let class = word(p, i + 2)?;
            let size = word(p, i + 8)?;
            i += 10;
            let data = p.get(i..i + size)?;
            if class == 1 && target[..len].eq_ignore_ascii_case(&owner[..n]) {
                if kind == 1 {
                    return data.try_into().ok();
                }
                if kind == 5 {
                    let end = i + size;
                    len = name(p, &mut i, &mut target)?;
                    if i != end {
                        return None;
                    }
                    alias = true;
                    break;
                }
            }
            i += size;
        }
        if !alias {
            return None;
        }
    }
    None
}
#[test]
fn matching() {
    let mut q = [0; 300];
    let n = query(17, b"bird.test.", &mut q).unwrap();
    let mut p = q;
    p[2] = 0x81;
    p[7] = 1;
    p[n..n + 16].copy_from_slice(&[192, 12, 0, 1, 0, 1, 0, 0, 0, 1, 0, 4, 10, 0, 2, 2]);
    assert_eq!(answer(&q[..n], &p), Some([10, 0, 2, 2]));
    for i in 0..n + 16 {
        assert_eq!(answer(&q[..n], &p[..i]), None);
    }
    for k in [0, 13, n + 1] {
        let mut f = p;
        f[k] ^= 1;
        assert!(answer(&q[..n], &f).is_none());
    }
    p[n + 1] = n as u8;
    assert!(answer(&q[..n], &p).is_none());
    assert!(query(1, b"bad..test", &mut q).is_none());
}

#[test]
fn alias_and_negative() {
    let mut q = [0; 300];
    let n = query(44, b"bird.test", &mut q).unwrap();
    let mut p = q;
    p[2] = 0x81;
    p[3] = 0x83;
    assert!(negative(&q[..n], &p));
    p[13] ^= 1;
    assert!(!negative(&q[..n], &p));
    p[13] ^= 1;
    p[3] = 0x80;
    p[7] = 2;
    p[n..n + 16].copy_from_slice(&[192, 12, 0, 5, 0, 1, 0, 0, 0, 1, 0, 4, 1, b'x', 192, 17]);
    p[n + 16..n + 32].copy_from_slice(&[
        192,
        (n + 12) as u8,
        0,
        1,
        0,
        1,
        0,
        0,
        0,
        1,
        0,
        4,
        10,
        0,
        2,
        2,
    ]);
    assert_eq!(answer(&q[..n], &p), Some([10, 0, 2, 2]));
    p[2] |= 2;
    assert_eq!(answer(&q[..n], &p), None);
}
