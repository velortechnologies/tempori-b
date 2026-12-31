//! Serial log helpers shared by the `usbd` backends.

use tempori::{line::Line, write};
use tempori_usb::descriptor::MsdInterface;
use tempori_usb::msc::{Error, XferError};

/// Prints the parsed mass-storage layout: `usbd: msd if=0 in=0x81 out=0x02 mps=512`.
pub fn log_msd(msd: &MsdInterface) {
    let mut line = Line::new(b"usbd: msd if=")
        .dec(msd.interface.into())
        .text(b" in=0x")
        .hex(msd.bulk_in.address.into(), 2)
        .text(b" out=0x")
        .hex(msd.bulk_out.address.into(), 2)
        .text(b" mps=")
        .dec(msd.bulk_in.max_packet.into());
    write(line.bytes());
}

/// Prints the name of a storage error.
pub fn log_msc_error(e: Error) {
    let name: &[u8] = match e {
        Error::Transport(XferError::Stall) => b"transport-stall",
        Error::Transport(XferError::Timeout) => b"transport-timeout",
        Error::Transport(XferError::Device) => b"transport-device",
        Error::InvalidCsw => b"invalid-csw",
        Error::PhaseError => b"phase-error",
        Error::Check(_) => b"check-condition",
        Error::NotReady => b"not-ready",
        Error::BadLength => b"bad-length",
        Error::OutOfRange => b"out-of-range",
        Error::Protected => b"protected",
        Error::ShortTransfer => b"short-transfer",
    };
    write(Line::new(b"usbd: msc error ").text(name).bytes());
}
