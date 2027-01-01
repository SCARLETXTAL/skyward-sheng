//! Read a local fastboot package without mounting filesystems, expanding
//! super.img on disk, or communicating with a device. This host tool is
//! intentionally specific to the sheng 306 factory layout.

use anyhow::{Context, Result, ensure};
use fs_core::BlockRead;
use fs_erofs::{FileType, Filesystem};
use sha2::{Digest, Sha256};
use skyward_config::DeviceConfig;
use skyward_install::image::{Expanded, Layout};
use skyward_lp::{Extent, Partition};
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

struct Super {
    file: Mutex<File>,
    layout: Layout,
}

impl Super {
    fn read(&self, at: u64, data: &mut [u8]) -> io::Result<()> {
        let mut file = self.file.lock().map_err(|_| io::Error::other("image reader failed"))?;
        let mut image = Expanded::new(&mut *file, &self.layout);
        image.seek(SeekFrom::Start(at))?;
        image.read_exact(data)
    }
}

struct Logical {
    image: Arc<Super>,
    partition: Partition,
}

impl BlockRead for Logical {
    fn size_bytes(&self) -> u64 {
        self.partition.bytes()
    }

    fn read_at(&self, mut offset: u64, mut buf: &mut [u8]) -> fs_core::Result<()> {
        for extent in &self.partition.extents {
            if buf.is_empty() { break; }
            let length = extent.sectors() * 512;
            if offset >= length {
                offset -= length;
                continue;
            }
            let n = (length - offset).min(buf.len() as u64) as usize;
            let (now, rest) = buf.split_at_mut(n);
            match *extent {
                Extent::Linear { device: 0, sector, .. } => {
                    self.image.read(sector * 512 + offset, now).map_err(fs_core::Error::Io)?;
                }
                Extent::Zero { .. } => now.fill(0),
                _ => return Err(fs_core::Error::Io(io::Error::other("external super extent"))),
            }
            offset = 0;
            buf = rest;
        }
        if !buf.is_empty() {
            return Err(fs_core::Error::Io(io::ErrorKind::UnexpectedEof.into()));
        }
        Ok(())
    }
}

fn contents(volume: &Filesystem, path: &str) -> Result<Vec<u8>> {
    let node = volume.lookup_path(path).with_context(|| format!("find {path}"))?;
    ensure!(node.file_type() == FileType::RegularFile && node.size > 0 && node.size < 128 << 20, "invalid file {path}");
    let mut bytes = vec![0; node.size as usize];
    volume.read_file(&node, 0, &mut bytes).with_context(|| format!("read {path}"))?;
    Ok(bytes)
}

fn main() -> Result<()> {
    let dir = PathBuf::from(std::env::args_os().nth(1).context("expected the fastboot package's images directory")?);
    let cfg = DeviceConfig::parse(include_str!("../../../devices/sheng.toml"))?;
    let stock = cfg.stock.as_ref().context("no stock baseline")?;
    let recovery = fs::read(dir.join("recovery.img"))?;
    let hash = hex::encode(Sha256::digest(&recovery));
    ensure!(hash == stock.recovery, "wrong recovery.img for {}", stock.version);
    println!("{} {} recovery.img {hash}", cfg.device.codename, stock.version);
    let mut file = File::open(dir.join("super.img"))?;
    let bytes = file.metadata()?.len();
    let layout = Layout::read(&mut file, bytes)?;
    println!("super.img encoded={bytes} decoded={} sparse={}", layout.size, layout.sparse);
    let image = Arc::new(Super { file: Mutex::new(file), layout });
    // The populated factory partitions carry the _a suffix. This is
    // independent of whichever slot is active on a particular tablet.
    let metadata = skyward_lp::read_with(|at, n| {
        let mut data = vec![0; n];
        image.read(at, &mut data)?;
        Ok(data)
    }, 0)?;
    let mut volumes = BTreeMap::new();
    for name in ["vendor", "odm", "system_ext", "vendor_dlkm"] {
        let part = metadata.partition(&format!("{name}_a")).with_context(|| format!("find {name}_a"))?;
        println!("{} {} bytes, {} extent(s)", part.name, part.bytes(), part.extents.len());
        let volume = Filesystem::open(Arc::new(Logical { image: image.clone(), partition: part.clone() }))
            .with_context(|| format!("read {name} EROFS"))?;
        volumes.insert(name, volume);
    }
    let odm = String::from_utf8(contents(&volumes["odm"], "etc/build.prop")?)?;
    let vendor = String::from_utf8(contents(&volumes["vendor"], "build.prop")?)?;
    let props: BTreeMap<_, _> = odm.lines().chain(vendor.lines()).filter_map(|s| s.split_once('=')).collect();
    for (key, expected) in [
        ("ro.product.odm.device", cfg.device.codename.clone()),
        ("ro.sf.lcd_density", cfg.display.density.to_string()),
        ("ro.odm.build.version.incremental", stock.version.clone()),
        ("ro.vendor.build.version.incremental", stock.version.clone()),
    ] {
        let actual = props.get(key).with_context(|| format!("missing {key}"))?;
        ensure!(*actual == expected, "{key} is {actual} instead of {expected}");
        println!("{key}={actual}");
    }
    let wlan = cfg.wlan.as_ref().context("missing WLAN configuration")?;
    for path in cfg.services.iter().map(|s| &s.path).chain([&wlan.supplicant]) {
        let (top, within) = path.trim_start_matches("/mnt/").trim_start_matches('/').split_once('/').context("service path")?;
        let volume = volumes.get(top).with_context(|| format!("missing {top} volume"))?;
        let bytes = contents(volume, within).with_context(|| format!("service {path}"))?;
        ensure!(bytes.starts_with(b"\x7fELF"), "not ELF: {path}");
        println!("ELF {} {path} {}", bytes.len(), hex::encode(Sha256::digest(&bytes)));
    }
    for fw in wlan.firmware.iter().filter(|fw| fw.partition.is_none() && !fw.optional) {
        let path = fw.path.strip_prefix("/vendor/").context("expected vendor WLAN firmware")?;
        let bytes = contents(&volumes["vendor"], path)?;
        println!("WLAN {} /vendor/{path} {}", bytes.len(), hex::encode(Sha256::digest(&bytes)));
    }
    let dlkm = &volumes["vendor_dlkm"];
    let deps = String::from_utf8(contents(dlkm, "lib/modules/modules.dep")?)?;
    for module in cfg.modules.load.iter().chain(&wlan.modules) {
        let wanted = format!("{module}.ko");
        let entry = deps.lines().filter_map(|s| s.split_once(':')).map(|(name, _)| name)
            .find(|name| name.rsplit('/').next() == Some(&wanted))
            .with_context(|| format!("missing {wanted} in vendor_dlkm modules.dep"))?;
        let bytes = contents(dlkm, &format!("lib/modules/{}", entry.rsplit('/').next().unwrap()))?;
        ensure!(bytes.starts_with(b"\x7fELF"), "invalid module {entry}");
        println!("module {} {entry} {}", bytes.len(), hex::encode(Sha256::digest(&bytes)));
    }
    println!("PASS: local sheng package matches the configured panel, service programs, supplicant, WLAN file and drivers");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn logical_reads_cross_zero_and_discontiguous_extents_without_expanding_super() {
        let mut file = tempfile::tempfile().unwrap();
        file.write_all(&[b'A'; 512]).unwrap();
        file.write_all(&[b'B'; 512]).unwrap();
        let image = Arc::new(Super { file: Mutex::new(file), layout: Layout::whole(1024) });
        let partition = Partition {
            name: "test_a".into(),
            attributes: 0,
            group: 0,
            extents: vec![
                Extent::Linear { sectors: 1, device: 0, sector: 1 },
                Extent::Zero { sectors: 1 },
                Extent::Linear { sectors: 1, device: 0, sector: 0 },
            ],
        };
        let reader = Logical { image, partition };
        let mut buf = [0xff; 516];
        reader.read_at(510, &mut buf).unwrap();
        assert_eq!(&buf[..2], b"BB");
        assert_eq!(&buf[2..514], &[0; 512]);
        assert_eq!(&buf[514..], b"AA");
        assert!(reader.read_at(reader.size_bytes() - 1, &mut buf).is_err());
    }
}
