//! Shared USB Host Controller API and Mass Storage (BOT/SCSI) types for EL0.
//! Backends (`dwc2`, `xhci`) implement [`hc::HostController`]; `usbd` owns
//! the live controller. Class drivers talk to `usbd` over IPC/SHM later.
#![allow(dead_code)]

pub mod bot;
pub mod hc;
pub mod hub;
pub mod vfs_names;
pub mod xhci;
