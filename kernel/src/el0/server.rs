//! Single CPU0 synchronous endpoint. Persistent address space, fresh entry
//! per request. No client pointers cross the address-space switch.
use super::*;
pub(super) struct Server {
    space: Space,
    pc: u64,
    pub next: Cell<u64>,
    alive: Cell<bool>,
}
impl Server {
    pub fn start(fs: &RamFs<'_>) -> Option<Self> {
        let image = fs.read(b"/sbin/vfsd").ok()?;
        let (space, pc) = Space::load(image, &[0; 256], &[0; 256], 0).ok()?;
        let s = Self {
            space,
            pc,
            next: Cell::new(3),
            alive: Cell::new(true),
        };
        if s.request(fs, mmu::default_kernel_ttbr0(), [0; 6], &mut [0; 256]) != 0 {
            return None;
        }
        Some(s)
    }
    fn request(&self, fs: &RamFs<'_>, restore: u64, header: [u64; 6], buf: &mut [u8; 256]) -> i64 {
        if !self.alive.get() {
            return -5;
        }
        let slot = self.space.0;
        let ctx = Context {
            fs,
            slot,
            child: false,
            cwd: Cell::default(),
            sdk_path: Cell::new([0; 256]),
            server: None,
            identity: 2,
            console_tool: b"",
            can_manage_bare: false,
            reply: Cell::new(None),
        };
        let mut metadata = [0u8; 256];
        for (i, v) in header.iter().enumerate() {
            metadata[i * 8..i * 8 + 8].copy_from_slice(&v.to_le_bytes())
        }
        slot.transfer(SP, buf.as_mut_ptr(), 256, true).unwrap();
        slot.transfer(SP + 256, metadata.as_mut_ptr(), 256, true)
            .unwrap();
        let status = unsafe { launch(&ctx, self.pc, restore) };
        if status != 0 || ctx.reply.get().is_none() {
            self.alive.set(false);
            return -5;
        }
        slot.transfer(SP, buf.as_mut_ptr(), 256, false).unwrap();
        ctx.reply.get().unwrap()
    }
    pub fn rpc(&self, ctx: &Context<'_>, r: &[u64; 20]) -> u64 {
        let mut buf = [0; 256];
        if let Err(e) = copy_in(ctx.slot, r[0], r[1], &mut buf) {
            return e;
        }
        let cap = r[4].min(256);
        let result = self.request(
            ctx.fs,
            ctx.slot.root,
            [r[8], r[1], r[2], cap, ctx.identity, self.next.get()],
            &mut buf,
        );
        if result <= 0 {
            return result as u64;
        }
        let n = if r[8] == crate::sysno::VFS_READ_DIR {
            result & !65536
        } else {
            result
        };
        if n > cap as i64 {
            return (-5i64) as u64;
        }
        copy_out(ctx.slot, r[3], cap, &buf[..n as usize]).map_or_else(|e| e, |_| result as u64)
    }
}
