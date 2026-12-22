#![no_std]
//! USB host protocol logic shared by `usbd` and host tests. No MMIO, no SVC.

pub mod bot;
pub mod descriptor;
pub mod hc;
pub mod hub;
pub mod irq;
pub mod msc;
pub mod port;
pub mod session;
pub mod vfs_names;
pub mod xhci;

#[cfg(test)]
mod test {
    use crate::bot::{SECTOR0_MARK, sector0_matches};

    /// The crate exposes the BOT marker check without the `tempori` ABI.
    #[test]
    fn crate_exposes_bot_marker() {
        let mut sector = [0u8; 512];
        sector[..SECTOR0_MARK.len()].copy_from_slice(SECTOR0_MARK);

        assert!(sector0_matches(&sector));
    }
}
