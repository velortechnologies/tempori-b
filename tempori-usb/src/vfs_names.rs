//! Canonical `/bird/dev` and `/bird/sys` path strings for USB (sketch).
//! vfsd `Sys` lists `/bird/sys/usb/…` stubs; `sda` REGISTER is still pending —
//! see `docs/usb-vfs.md`.

/// First Mass Storage LUN block node (BOT READ target for smoke).
pub const DEV_SDA: &str = "/bird/dev/sda";

/// USB introspection root under sysfs.
pub const SYS_USB: &str = "/bird/sys/usb";

/// Host-controller directory (one node per bound backend later).
pub const SYS_USB_CONTROLLERS: &str = "/bird/sys/usb/controllers";

/// First controller (qemu-xhci or DWC2 catalogue).
pub const SYS_USB_CONTROLLER0: &str = "/bird/sys/usb/controllers/0";

/// Enumerated device tree (addressed devices + hub ports).
pub const SYS_USB_DEVICES: &str = "/bird/sys/usb/devices";

/// Root hub under controller 0 (ports are children once hub enum works).
pub const SYS_USB_ROOT_HUB: &str = "/bird/sys/usb/devices/usb1";

/// First downstream hub (QEMU `usb-hub` when `USB_HUB=1`).
pub const SYS_USB_HUB0: &str = "/bird/sys/usb/devices/usb1-1";

/// Mass Storage function under the first hub port / root port.
pub const SYS_USB_MSD0: &str = "/bird/sys/usb/devices/usb1-1.1";

/// All documented USB VFS paths (for tests and future registry wiring).
pub const ALL: &[&str] = &[
    DEV_SDA,
    SYS_USB,
    SYS_USB_CONTROLLERS,
    SYS_USB_CONTROLLER0,
    SYS_USB_DEVICES,
    SYS_USB_ROOT_HUB,
    SYS_USB_HUB0,
    SYS_USB_MSD0,
];

#[cfg(test)]
mod test {
    use super::{
        ALL, DEV_SDA, SYS_USB_CONTROLLER0, SYS_USB_CONTROLLERS, SYS_USB_DEVICES, SYS_USB_MSD0,
        SYS_USB_ROOT_HUB,
    };

    #[test]
    fn paths_are_absolute_bird() {
        for p in ALL {
            assert!(p.starts_with("/bird/"), "{p}");
            assert!(!p.ends_with('/'), "{p}");
            assert!(!p.contains("//"), "{p}");
        }
    }

    #[test]
    fn storage_dev_and_sys_usb_roots() {
        assert_eq!(DEV_SDA, "/bird/dev/sda");
        assert!(SYS_USB_CONTROLLER0.starts_with(SYS_USB_CONTROLLERS));
        assert!(SYS_USB_ROOT_HUB.starts_with(SYS_USB_DEVICES));
        assert!(SYS_USB_MSD0.starts_with(SYS_USB_DEVICES));
    }

    #[test]
    fn all_unique() {
        for (i, a) in ALL.iter().enumerate() {
            for (j, b) in ALL.iter().enumerate() {
                if i != j {
                    assert_ne!(a, b);
                }
            }
        }
    }

    #[test]
    fn docs_usb_vfs_lists_all_paths() {
        let doc = include_str!("../../docs/usb-vfs.md");
        for p in ALL {
            assert!(doc.contains(p), "docs/usb-vfs.md missing {p}");
        }
    }
}
