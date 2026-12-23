#![no_std]
//! Local bindings for native Temporis AArch64 EL0.
//! Heap calls are for scheduled tasks only; the boot shell has a separate ABI.
#[cfg(all(target_arch = "aarch64", target_os = "none"))]
#[path = "tempori.rs"]
mod abi;
#[cfg(all(target_arch = "aarch64", target_os = "none"))]
pub use abi::*;

#[cfg(test)]
#[path = "netd/ether.rs"]
mod ether;
#[cfg(test)]
mod line;
#[cfg(test)]
mod link;

#[cfg(test)]
mod socket;

#[cfg(test)]
mod bare;

#[cfg(test)]
mod block;

#[cfg(test)]
mod devfs;

#[cfg(test)]
#[path = "ethercatd/coe.rs"]
mod coe;
#[cfg(test)]
mod ec_cli;
#[cfg(test)]
#[path = "ethercatd/frame.rs"]
mod ec_frame;
#[cfg(test)]
mod ethercat;
#[cfg(test)]
#[path = "cyw43455/protocol.rs"]
mod sdio_protocol;



#[cfg(test)]
#[path = "ethercatd/cycle.rs"]
mod cycle;

#[cfg(test)]
#[path = "dhcpd/dhcp.rs"]
mod dhcp;
#[cfg(test)]
mod lease;

#[cfg(test)]
#[path="netd/routes.rs"]
mod routes;

#[cfg(test)]
#[path = "ethercatd/sim.rs"]
mod ec_sim;

#[cfg(test)]
mod syscall_doc;
