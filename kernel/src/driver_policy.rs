//! QEMU virt v1: closed device catalogue, no caller-selected physical addresses.
pub const UART: u64 = 1;
pub const FW: u64 = 2;
pub const PAGE: usize = 4096;
pub fn grant(
    issuer: usize,
    child: u64,
    held: bool,
    device: u64,
    occupied: bool,
) -> Result<(), u64> {
    if issuer != 0 || child == 0 || !held {
        return Err(8);
    }
    if !matches!(device, UART | FW | VIRTIO) {
        return Err(3);
    }
    if occupied {
        return Err(2);
    }
    Ok(())
}
pub fn span(pages: u64, offset: u64, len: u64) -> Result<usize, u64> {
    if !(1..=64).contains(&pages)
        || !(1..=4).contains(&len)
        || offset
            .checked_add(len)
            .is_none_or(|end| end > pages * PAGE as u64)
    {
        return Err(3);
    }
    Ok(offset as usize)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounds() {
        for (n, o, l) in [
            (0, 0, 1),
            (65, 0, 4),
            (1, u64::MAX, 2),
            (1, 4093, 4),
            (1, 0, 0),
            (1, 0, 5),
        ] {
            assert_eq!(span(n, o, l), Err(3))
        }
        assert_eq!(span(2, 4094, 4), Ok(4094));
        assert_eq!(span(64, 64 * 4096 - 4, 4), Ok(64 * 4096 - 4));
    }
    #[test]
    fn closed_catalogue() {
        assert_eq!(grant(1, 17, true, UART, false), Err(8));
        assert_eq!(grant(0, 0, true, UART, false), Err(8));
        assert_eq!(grant(0, 17, false, FW, false), Err(8));
        assert_eq!(grant(0, 17, true, 0x9040000, false), Err(3));
        assert_eq!(grant(0, 17, true, FW, true), Err(2));
        assert_eq!(grant(0, 17, true, UART, false), Ok(()))
    }
}

/// Fixed DMA slots in the coherent packet arena, beyond the IPC control page.
pub const VIRTIO: u64 = 3;
pub const DEPTH: usize = 8;
pub const STRIDE: usize = 2048;
pub fn dma_slot(q: u64, id: u64, len: u64) -> Result<usize, u64> {
    if q > 1 || id >= DEPTH as u64 || !(1..=STRIDE as u64).contains(&len) {
        return Err(3);
    }
    Ok(PAGE + (q as usize * DEPTH + id as usize) * STRIDE)
}
#[test]
fn dma_bounds() {
    for (q, id, n) in [
        (0, 8, 1),
        (2, 0, 1),
        (1, u64::MAX, 1),
        (0, 0, 0),
        (0, 1, 2049),
        (1, 1, u64::MAX),
    ] {
        assert_eq!(dma_slot(q, id, n), Err(3))
    }
    assert_eq!(dma_slot(1, 7, 2048).unwrap() + 2048, 9 * PAGE);
}
