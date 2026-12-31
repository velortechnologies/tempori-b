//! Canonical `/bird/dev` and `/bird/sys` path strings for USB.
//! `usbd` registers `sda` through `usbinit`; vfsd serves the `sys` tree from live values.
//! See `docs/usb-vfs.md`.

/// First Mass Storage LUN. A typed endpoint, opened through the registry.
pub const DEV_SDA: &str = "/bird/dev/sda";

/// USB introspection root under sysfs.
pub const SYS_USB: &str = "/bird/sys/usb";

/// Host-controller directory.
pub const SYS_USB_CONTROLLERS: &str = "/bird/sys/usb/controllers";

/// First controller. Reads `xhci` or `dwc2`.
pub const SYS_USB_CONTROLLER0: &str = "/bird/sys/usb/controllers/0";

/// Directory of the storage device. The entry is `usb1-<port>` or `usb1-<port>.<hub port>`.
pub const SYS_USB_DEVICES: &str = "/bird/sys/usb/devices";

/// Name prefix of an entry in `SYS_USB_DEVICES`.
pub const DEVICE_PREFIX: &str = "usb1-";

/// Number leaves under a device entry.
pub const DEVICE_LEAVES: &[&str] = &["blocks", "block_len"];

/// All fixed USB VFS paths (for tests and docs).
pub const ALL: &[&str] = &[
    DEV_SDA,
    SYS_USB,
    SYS_USB_CONTROLLERS,
    SYS_USB_CONTROLLER0,
    SYS_USB_DEVICES,
];

#[cfg(test)]
mod test {
    use super::{
        ALL, DEV_SDA, DEVICE_LEAVES, DEVICE_PREFIX, SYS_USB_CONTROLLER0, SYS_USB_CONTROLLERS,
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
    }

    #[test]
    fn docs_usb_vfs_names_device_entries() {
        let doc = include_str!("../../docs/usb-vfs.md");
        assert!(doc.contains(DEVICE_PREFIX));
        for leaf in DEVICE_LEAVES {
            assert!(doc.contains(leaf), "docs/usb-vfs.md missing {leaf}");
        }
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
