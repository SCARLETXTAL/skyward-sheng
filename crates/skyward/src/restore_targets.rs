//! Images belong to the active slot at restore time. The source slot is
//! metadata only. EFS is shared and restricted to the device configuration.

use anyhow::{Result, ensure};
use skyward_backup::Part;
use skyward_vab::Slot;
use std::collections::BTreeSet;

/// The slot's partitions that start the phone and check what it starts, in
/// the order a backup takes them: those the phone has.
pub const BOOT: [&str; 8] = ["boot", "init_boot", "vendor_boot", "dtbo", "vbmeta", "vbmeta_system", "vbmeta_vendor", "recovery"];

pub fn validate<'a>(source: &str, items: impl Iterator<Item = (Part, &'a str)>, efs: &[String]) -> Result<()> {
    ensure!(Slot::from_suffix(source).is_some(), "unknown backup slot {source:?}");
    let mut physical = BTreeSet::new();
    for (part, name) in items {
        match part {
            Part::Boot => ensure!(BOOT.contains(&name), "not a boot partition: {name:?}"),
            Part::Efs => ensure!(efs.iter().any(|allowed| allowed == name), "not a configured calibration partition: {name:?}"),
            _ => continue,
        }
        ensure!(physical.insert(name), "repeated backup partition {name:?}");
    }
    Ok(())
}

pub fn physical(part: Part, name: &str, active: Slot) -> String {
    match part {
        Part::Efs => name.to_owned(),
        _ => format!("{name}{}", active.suffix()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sheng_restores_boot_to_the_active_slot_and_only_persist_unslotted() {
        let cfg = skyward_config::DeviceConfig::parse(include_str!("../../../devices/sheng.toml")).unwrap();
        let entries = [(Part::Boot, "boot"), (Part::Efs, "persist")];
        validate("_b", entries.into_iter(), &cfg.backup.efs).unwrap();
        assert_eq!(physical(Part::Boot, "boot", Slot::A), "boot_a");
        assert_eq!(physical(Part::Boot, "init_boot", Slot::B), "init_boot_b");
        assert_eq!(physical(Part::Efs, "persist", Slot::B), "persist");
        assert!(validate("_c", entries.into_iter(), &cfg.backup.efs).is_err());
        for bad in [(Part::Efs, "modemst1"), (Part::Efs, "../boot_a"), (Part::Boot, "boot_b"), (Part::Boot, "modem")] {
            assert!(validate("_a", [bad].into_iter(), &cfg.backup.efs).is_err());
        }
        assert!(validate("_a", [entries[0]; 2].into_iter(), &cfg.backup.efs).is_err());
    }
}
