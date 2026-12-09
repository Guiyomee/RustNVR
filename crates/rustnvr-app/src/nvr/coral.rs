//! Google Corals seen by this process: USB ones in `/sys/bus/usb/devices`
//! (`1a6e:089a` before their first use, `18d1:9302` after: both must reach
//! a container or LXC) and PCIe ones as `/dev/apex_N` (gasket driver), with
//! whether RustNVR may open them.

use rustnvr_api::CoralView;
use std::path::Path;

/// USB identifiers of the Coral USB Accelerator: before its first use, then
/// once started by libedgetpu.
const USB_IDS: [(&str, &str, bool); 2] = [("1a6e", "089a", false), ("18d1", "9302", true)];

/// The Corals under `sys` (`/sys`) and `dev` (`/dev`).
pub(super) fn scan(sys: &Path, dev: &Path) -> Vec<CoralView> {
    let mut found = Vec::new();
    let read = |p: &Path| std::fs::read_to_string(p).map(|s| s.trim().to_owned()).ok();
    if let Ok(entries) = std::fs::read_dir(sys.join("bus/usb/devices")) {
        let mut entries: Vec<_> = entries.flatten().map(|e| e.path()).collect();
        entries.sort();
        for device in entries {
            let (Some(vendor), Some(product)) = (
                read(&device.join("idVendor")),
                read(&device.join("idProduct")),
            ) else {
                continue;
            };
            let Some(&(_, _, initialized)) = USB_IDS
                .iter()
                .find(|(v, p, _)| *v == vendor && *p == product)
            else {
                continue;
            };
            let node = match (
                read(&device.join("busnum")).and_then(|b| b.parse::<u16>().ok()),
                read(&device.join("devnum")).and_then(|d| d.parse::<u16>().ok()),
            ) {
                (Some(bus), Some(num)) => dev.join(format!("bus/usb/{bus:03}/{num:03}")),
                _ => continue,
            };
            found.push(CoralView {
                bus: "usb".to_owned(),
                accessible: openable(&node),
                path: node.display().to_string(),
                initialized,
            });
        }
    }
    if let Ok(entries) = std::fs::read_dir(dev) {
        let mut apex: Vec<_> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.file_name()
                    .is_some_and(|n| n.to_string_lossy().starts_with("apex_"))
            })
            .collect();
        apex.sort();
        for node in apex {
            found.push(CoralView {
                bus: "pci".to_owned(),
                accessible: openable(&node),
                path: node.display().to_string(),
                initialized: true,
            });
        }
    }
    found
}

/// Whether this process may open `node` for reading and writing.
fn openable(node: &Path) -> bool {
    std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(node)
        .is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_usb_and_pcie_corals() {
        let root = tempfile::tempdir().expect("dir");
        let (sys, dev) = (root.path().join("sys"), root.path().join("dev"));
        let usb = |name: &str, vendor: &str, product: &str, bus: &str, num: &str| {
            let d = sys.join("bus/usb/devices").join(name);
            std::fs::create_dir_all(&d).expect("dir");
            for (file, value) in [
                ("idVendor", vendor),
                ("idProduct", product),
                ("busnum", bus),
                ("devnum", num),
            ] {
                std::fs::write(d.join(file), format!("{value}\n")).expect("write");
            }
        };
        usb("2-1", "18d1", "9302", "2", "3");
        usb("1-4", "1a6e", "089a", "1", "12");
        usb("1-2", "046d", "c52b", "1", "2"); // a keyboard
        std::fs::create_dir_all(dev.join("bus/usb/002")).expect("dir");
        std::fs::write(dev.join("bus/usb/002/003"), b"").expect("node");
        std::fs::write(dev.join("apex_0"), b"").expect("node");
        let found = scan(&sys, &dev);
        assert_eq!(found.len(), 3, "{found:?}");
        // Sorted by sysfs name: 1-4 then 2-1, then PCIe.
        assert_eq!(found[0].bus, "usb");
        assert!(!found[0].initialized);
        assert!(found[0].path.ends_with("bus/usb/001/012"));
        assert!(!found[0].accessible, "no device node");
        assert!(found[1].initialized && found[1].accessible);
        assert_eq!(found[2].bus, "pci");
        assert!(found[2].path.ends_with("apex_0"));
        assert!(scan(&root.path().join("none"), &root.path().join("none")).is_empty());
    }
}
