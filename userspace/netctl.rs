//! Management bridge: only PID 0 forwards control words to netd.
use tempori::{
    dynamic::{recv, send_until},
    process::{Pid, now, signal},
};
pub fn request(pid: Pid, cmd: u64, extra: &[u64]) -> Result<u64, u64> {
    let end = now() + 800_000_000;
    send_until(pid, cmd, end)?;
    signal(pid, 16)?;
    for &v in extra {
        send_until(pid, v, end)?;
    }
    recv(pid, end)
}
pub fn attach(pid: Pid, wifi: bool, nic: Pid, app: Pid, dhcp: Pid) -> Result<(), u64> {
    let r = request(pid, 10 << 56 | (wifi as u64) << 48, &[nic, app, dhcp])?;
    if r == 0 {
        Ok(())
    } else {
        Err(r.wrapping_neg())
    }
}
#[derive(Default)]
pub struct Bridge {
    buf: [u8; 12],
    used: usize,
}
impl Bridge {
    pub fn call(&mut self, pid: Pid, cmd: u64) -> u64 {
        let (word, extra) = match cmd {
            92 => {
                self.used = 0;
                self.buf.fill(0);
                return 0;
            }
            144..=159 if self.used < 24 => {
                let b = &mut self.buf[self.used / 2];
                *b = (*b << 4) | (cmd & 15) as u8;
                self.used += 1;
                return 0;
            }
            93 if self.used == 24 => {
                self.used = 25;
                let b = self.buf;
                if !(1..=4).contains(&b[0]) || b[1] > 1 || b[2] > 32 {
                    return u64::MAX;
                }
                (
                    (b[0] as u64) << 56
                        | (b[1] as u64) << 48
                        | (b[2] as u64) << 40
                        | u32::from_be_bytes(b[4..8].try_into().unwrap()) as u64,
                    u32::from_be_bytes(b[8..].try_into().unwrap()) as u64,
                )
            }
            180 => (20 << 56, 0),
            181..=254 => {
                let n = cmd - 181;
                let k = n % 37;
                let (op, idx) = if k < 5 {
                    (21 + k, 0)
                } else {
                    (26 + (k - 5) / 8, (k - 5) % 8)
                };
                (op << 56 | (n / 37) << 48 | idx << 40, 0)
            }
            _ => return u64::MAX,
        };
        request(
            pid,
            word,
            if word >> 56 == 3 {
                core::slice::from_ref(&extra)
            } else {
                &[]
            },
        )
        .unwrap_or(u64::MAX)
    }
}
