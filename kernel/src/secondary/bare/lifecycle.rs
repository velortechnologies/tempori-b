//! CPU0 is the sole writer of the slots. No dynamic supervisor runs in
//! the boot shell profile. Never recycle ACTIVE before acquiring completion.
use super::*;
use kernel::ramfs::RamFs;
struct Image {
    elf: BareImage,
    pa: usize,
    path: [u8; 256],
    len: usize,
}
impl Drop for Image {
    fn drop(&mut self) {
        unsafe { crate::ram::give(self.pa, 3) }
    }
}
fn build(fs: &RamFs<'_>, id: usize, path: &[u8]) -> Result<Image, i64> {
    if path.first() != Some(&b'/') || path.len() > 255 || path.contains(&0) {
        return Err(-22);
    }
    let bytes = fs.read(path).map_err(|_| -2i64)?;
    let pa = crate::ram::take(3).ok_or(-12i64)?;
    unsafe { ptr::write_bytes(pa as *mut u8, 0, 12288) }
    let elf = match BareImage::load(bytes, id, pa) {
        Ok(e) => e,
        Err(e) => {
            unsafe { crate::ram::give(pa, 3) };
            return Err(e);
        }
    };
    let mut name = [0; 256];
    name[..path.len()].copy_from_slice(path);
    Ok(Image {
        elf,
        pa,
        path: name,
        len: path.len(),
    })
}
static mut ACTIVE: [Option<Image>; MAX_CPUS] = [const { None }; MAX_CPUS];
static mut NEXT: [Option<Image>; MAX_CPUS] = [const { None }; MAX_CPUS];
type Words = [AtomicU64; MAX_CPUS];
const fn words() -> Words {
    [const { AtomicU64::new(0) }; MAX_CPUS]
}
static LOCK: Words = words();
static STATE: Words = words();
static STAGED: Words = words();
const RUN: u64 = 1;
const FAILED: u64 = 5;
pub(super) fn boot(id: usize, path: &[u8], fs: &RamFs<'_>, locked: bool) {
    let image = build(fs, id, path).expect("bare boot ELF");
    LOCK[id].store(locked as u64, Release);
    publish(id, image)
}
fn publish(id: usize, image: Image) {
    let pa = image.pa;
    unsafe { ACTIVE[id] = Some(image) }
    BASES[id].store(pa as u64, Release);
    DONE[id].store(0, Release);
    STATE[id].store(RUN, Release);
    unsafe { asm!("dsb ishst", "sev", options(nostack)) }
}
pub(super) fn run_loop(id: usize) -> ! {
    loop {
        while STATE[id].load(Acquire) != RUN {
            unsafe { asm!("wfe", options(nostack)) }
        }
        let result = unsafe { (&*ptr::addr_of!(ACTIVE[id])).as_ref().unwrap().elf.run() };
        let code = if quiet(id) { result } else { 4 };
        DONE[id].store(code, Release);
        STATE[id].store(code + 1, Release);
        if code == 4 {
            park()
        }
    }
}
pub(crate) fn pinned_pages() -> usize {
    let mut count = 0;
    for i in 1..MAX_CPUS {
        for slot in unsafe { [&*ptr::addr_of!(ACTIVE[i]), &*ptr::addr_of!(NEXT[i])] } {
            if let Some(img) = slot {
                count += 3 + img.elf.pinned_pages()
            }
        }
    }
    count
}
pub(super) fn metric(id: usize, key: u64) -> u64 {
    if id >= MAX_CPUS {
        return 0;
    }
    match key {
        14 => LOCK[id].load(Acquire),
        15 => STAGED[id].load(Acquire),
        _ => match STATE[id].load(Acquire) {
            0 if STAGED[id].load(Acquire) != 0 => 6,
            value => value,
        },
    }
}
fn stop(id: usize) -> Result<(), i64> {
    if STATE[id].load(Acquire) != RUN {
        return Ok(());
    }
    let pa = base(id).ok_or(-5i64)?;
    unsafe { (&*(pa as *const AtomicU64).add(6)).store(1, Release) }
    let end = time::monotonic_ns() + 250_000_000;
    while STATE[id].load(Acquire) == RUN {
        if time::monotonic_ns() >= end {
            return Err(-110);
        }
        core::hint::spin_loop()
    }
    if STATE[id].load(Acquire) != 2 {
        return Err(-5);
    }
    Ok(())
}
fn change(fs: &RamFs<'_>, id: usize, op: u64, path: &[u8]) -> Result<i64, i64> {
    if id == 0
        || id >= MAX_CPUS
        || REPORTS[id].role.load(Acquire) != 4
        || ONLINE[id].load(Acquire) == 0
    {
        return Err(-22);
    }
    if op == 0 {
        return Ok((metric(id, 7) | (metric(id, 14) << 8) | (metric(id, 15) << 9)) as i64);
    }
    if LOCK[id].load(Acquire) != 0 {
        return Err(-1);
    }
    if STATE[id].load(Acquire) == FAILED {
        return Err(-5);
    }
    match op {
        1 => {
            let img = build(fs, id, path)?;
            unsafe { NEXT[id] = Some(img) }
            STAGED[id].store(1, Release);
        }
        2 | 4 => {
            if op == 2 && STATE[id].load(Acquire) == RUN {
                return Err(-16);
            }
            // Rebuild private data, stack and channels on every cold restart.
            let fresh = if STAGED[id].load(Acquire) == 0 {
                let old = unsafe { (&*ptr::addr_of!(ACTIVE[id])).as_ref() }.ok_or(-2i64)?;
                Some(build(fs, id, &old.path[..old.len])?)
            } else {
                None
            };
            if op == 4 {
                stop(id)?
            }
            if STATE[id].load(Acquire) == FAILED {
                return Err(-5);
            }
            let image = fresh
                .unwrap_or_else(|| unsafe { (&mut *ptr::addr_of_mut!(NEXT[id])).take().unwrap() });
            STAGED[id].store(0, Release);
            publish(id, image);
        }
        3 => stop(id)?,
        _ => return Err(-22),
    }
    Ok(0)
}
pub(crate) fn control(fs: &RamFs<'_>, id: usize, op: u64, path: &[u8]) -> i64 {
    change(fs, id, op, path).unwrap_or_else(|e| e)
}
