pub const HELP:&[u8]=b"ecat-ctl [-i N] scan | list | state [init|preop|safeop] | status POS | sdo-read POS IDX SUB | sdo-write POS IDX SUB HEXBYTES | cycle [expire|detach]\r\n";
fn num(b: &[u8]) -> Option<u16> {
    let s = core::str::from_utf8(b).ok()?;
    if let Some(h) = s.strip_prefix("0x") {
        u16::from_str_radix(h, 16).ok()
    } else {
        s.parse().ok()
    }
}
pub fn parse(line: &[u8]) -> Option<[u8; 12]> {
    let mut words = line
        .split(|b| b.is_ascii_whitespace())
        .filter(|s| !s.is_empty());
    let mut b = [0u8; 12];
    let mut cmd = words.next()?;
    if cmd == b"-i" {
        let id = num(words.next()?)?;
        if id > 9 {
            return None;
        }
        b[0] = id as u8;
        cmd = words.next()?
    }
    b[1] = match cmd {
        b"cycle" => match words.next() {
            None => 10,
            Some(b"expire") => 11,
            Some(b"detach") => 12,
            _ => return None,
        },
        b"scan" => 1,
        b"list" => 2,
        b"state" => match words.next() {
            None => 3,
            Some(b"init") => 4,
            Some(b"preop") => 5,
            Some(b"safeop") => 6,
            _ => return None,
        },
        b"status" => 7,
        b"sdo-read" => 8,
        b"sdo-write" => 9,
        _ => return None,
    };
    if (7..=9).contains(&b[1]) {
        let p = num(words.next()?)?;
        if p >= 255 {
            return None;
        }
        b[2] = p as u8
    }
    if (8..=9).contains(&b[1]) {
        b[3..5].copy_from_slice(&num(words.next()?)?.to_le_bytes());
        b[5] = u8::try_from(num(words.next()?)?).ok()?;
        if b[1] == 9 {
            let raw = words.next()?;
            let data = raw.strip_prefix(b"0x").unwrap_or(raw);
            if !(2..=8).contains(&data.len())
                || data.len() % 2 != 0
                || !data.iter().all(u8::is_ascii_hexdigit)
            {
                return None;
            }
            b[6] = (data.len() / 2) as u8;
            for (i, pair) in data.chunks(2).enumerate() {
                b[8 + i] = u8::from_str_radix(core::str::from_utf8(pair).ok()?, 16).ok()?
            }
        }
    }
    if words.next().is_some() {
        None
    } else {
        Some(b)
    }
}
#[cfg(test)]
#[test]
fn cli() {
    for x in [
        "state op",
        "state 8",
        "state safeop op",
        "-i 10 scan",
        "sdo-write 0 1 0 f",
        "sdo-write 0 1 0 1234567890",
        "status 255",
        "sdo-read 1 0x10000 0",
    ] {
        assert!(parse(x.as_bytes()).is_none())
    }
    assert_eq!(
        parse(b"-i 3 sdo-write 0 0x1234 1 78563412"),
        Some([3, 9, 0, 52, 18, 1, 4, 0, 120, 86, 52, 18])
    );
}
