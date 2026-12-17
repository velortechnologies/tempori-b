// QEMU-only second Ethernet transport. Real netd + dhcpd; deterministic peer.
use super::*;
use tempori::{
    link::{HEAD, Link},
    shm::{Access, create},
};
pub fn run(stack: Pid) -> ! {
    let h = create(9).unwrap();
    let p = h.map(Access::ReadWrite).unwrap();
    let l = unsafe { Link::new(p) };
    unsafe { core::ptr::copy_nonoverlapping([2u8, 3, 4, 5, 6, 7].as_ptr(), p.add(1024), 6) }
    h.send_to(stack, Access::ReadWrite).unwrap();
    for step in 0..8 {
        assert_eq!(recv(stack, now() + 1_000_000_000), Ok(1));
        let (id, n) = l.pop(true).unwrap();
        // Idle link ticks: T1 expires, first server is silent, then T2.
        if matches!(step, 2 | 3 | 5) {
            if step == 3 {
                assert_eq!(n, 342);
                let tx = unsafe { core::slice::from_raw_parts(l.slot(true, id).add(HEAD), n) };
                assert_eq!(&tx[..6], &[4; 6]);
                assert_eq!(&tx[30..34], &[10, 90, 1, 1]);
                assert_eq!(&tx[54..58], &[10, 90, 0, 15]);
            } else {
                assert_eq!(n, 0);
            }
            let _ = wait_signal(1, now() + 1_050_000_000);
            l.push(false, 0, 0).unwrap();
            send(stack, 1).unwrap();
            continue;
        }
        if step == 7 {
            assert_eq!(n, 0);
            send(0, 1).unwrap();
            recv(0, u64::MAX).unwrap();
            send(stack, 2).unwrap();
            assert_eq!(recv(stack, now() + 1_000_000_000), Ok(1));
            let (_, n) = l.pop(true).unwrap();
            assert_eq!(n, 342);

            send(0, 2).unwrap();
            wait_signal(1, u64::MAX).unwrap();
            exit(0)
        }
        assert_eq!(n, 342);
        let f = unsafe { core::slice::from_raw_parts_mut(l.slot(false, 0).add(HEAD), n) };
        unsafe { core::ptr::copy_nonoverlapping(l.slot(true, id).add(HEAD), f.as_mut_ptr(), n) }
        assert_eq!(f[284], if step == 0 { 1 } else { 3 });
        if step >= 4 {
            assert_eq!(&f[26..30], &[10, 90, 0, 15]);
            assert_eq!(&f[54..58], &[10, 90, 0, 15]);
            assert_eq!(&f[..6], if step == 4 { &[255; 6] } else { &[6; 6] });
            assert_eq!(
                &f[30..34],
                if step == 4 {
                    &[255; 4]
                } else {
                    &[10, 90, 1, 2]
                }
            );
            assert_eq!(&f[285..294], &[55, 6, 1, 3, 6, 51, 58, 59, 255]);
        }
        f[..6].fill(255);
        f[6..12].fill(if step >= 4 { 6 } else { 4 });
        f[34..38].copy_from_slice(&[0, 67, 0, 68]);
        f[42] = 2;
        f[58..62].copy_from_slice(&[10, 90, 0, 15]);
        f[282..310].copy_from_slice(&[
            53,
            1,
            if step == 0 { 2 } else { 5 },
            54,
            4,
            10,
            90,
            1,
            1,
            1,
            4,
            255,
            255,
            254,
            0,
            3,
            4,
            10,
            90,
            1,
            1,
            51,
            4,
            0,
            0,
            1,
            0,
            255,
        ]);
        if step >= 4 {
            f[290] = 2;
        }
        f[309..322].copy_from_slice(&[58, 4, 0, 0, 0, 1, 59, 4, 0, 0, 0, 2, 255]);
        l.push(false, 0, n).unwrap();
        send(stack, 1).unwrap();
    }
    exit(159)
}
