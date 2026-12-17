//! CPU0-side adapter to the common checked ELF/MMU substrate.
use crate::space::{SP, Space};
use kernel::bsp::aspace;
pub struct BareImage(Space, u64);
#[cfg(feature = "smp")]
impl BareImage {
    pub fn load(image: &[u8], id: usize, pa: usize) -> Result<Self, i64> {
        let mut args = [0; 256];
        args[..8].copy_from_slice(&(id as u64).to_le_bytes());
        args[8..16].copy_from_slice(&(aspace::USER_GIB4_BASE + (49 << 21)).to_le_bytes());
        let (space, pc) = Space::load(image, &args, &[0; 256], 0)?;
        unsafe {
            aspace::bare_link(space.0.root, pa + 8192, pa, true);
        }
        Ok(Self(space, pc))
    }
    // Four translation tables plus one frame per private leaf (Space::drop).
    pub fn pinned_pages(&self) -> usize {
        let Self(space, _) = self;
        4 + (0..512)
            .filter(|&k| unsafe { aspace::private_frame(space.0.root, k, false).is_some() })
            .count()
    }
    pub fn launch(&self) -> [u64; 3] {
        [self.0.0.root, self.1, SP]
    }
}
