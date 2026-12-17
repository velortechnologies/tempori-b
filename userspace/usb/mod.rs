//! Shared USB Host Controller API and Mass Storage (BOT/SCSI) types for EL0.
//! Backends (`dwc2`, `xhci`) implement [`hc::HostController`]; `usbd` owns
//! the live controller. Class drivers talk to `usbd` over IPC/SHM later.
#![allow(dead_code)]

pub mod bot;
pub mod hc;
pub mod hub;
pub mod vfs_names;
pub mod xhci;

pub use bot::{
    BotStatus, CBW_SIGNATURE, CSW_SIGNATURE, Cbw, Csw, READ10_OPCODE, SECTOR_SIZE, SECTOR0_MARK,
    SECTOR1_MARK, ScsiOpcode, sector0_matches,
};
pub use hc::{
    Completion, DIR_DEVICE_TO_HOST, DIR_HOST_TO_DEVICE, DeviceAddress, Endpoint, HostController,
    PortId, SetupPacket, Speed, TransferStatus,
};
pub use hub::{
    CLASS_HUB, DESCRIPTOR_TYPE_HUB, HubDescriptor, HubRequest, PortFeature, PortStatus,
    port_change, port_status,
};
