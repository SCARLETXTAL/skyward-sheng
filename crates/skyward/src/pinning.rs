//! Keep the identity of the files used by recovery services all the way
//! from /proc to mlock. A loop-backed library belongs to the partition
//! that supplies its bundle, even if no service has mapped it yet.
use anyhow::{Context, Result, ensure};
use skyward_block::loopdev::Opened;
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File, Metadata};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

type Device = (u32, u32);
type Identity = (Device, u64);

fn identity(meta: &Metadata) -> Identity {
    ((libc::major(meta.dev()) as u32, libc::minor(meta.dev()) as u32), meta.ino())
}

/// Recheck the process immediately before reading its mappings. PID reuse
/// or a replaced executable must not silently select another program.
pub fn same_executable(expected: &Path, running: &Path) -> Result<()> {
    let actual = fs::metadata(running).with_context(|| format!("stat {}", running.display()))?;
    match fs::metadata(expected) {
        Ok(meta) => ensure!(identity(&meta) == identity(&actual), "service executable identity changed: {}", expected.display()),
        // After lazy detach the old name can exist only through /proc.
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            ensure!(fs::read_link(running)? == expected, "service executable no longer matches {}", expected.display());
        }
        Err(e) => return Err(e).with_context(|| format!("stat {}", expected.display())),
    }
    Ok(())
}

pub struct Sources {
    owners: BTreeMap<Device, BTreeSet<PathBuf>>,
    pub busy: BTreeSet<PathBuf>,
}

impl Sources {
    pub fn new(mounts: impl IntoIterator<Item = (Device, PathBuf)>, bundles: &[Opened],
               points: impl Fn(Device) -> Result<Vec<PathBuf>>) -> Result<Self> {
        let mut owners: BTreeMap<Device, BTreeSet<PathBuf>> = BTreeMap::new();
        let mut places = Vec::new();
        for (device, point) in mounts {
            places.push((point.clone(), device));
            owners.entry(device).or_default().insert(point);
        }
        for bundle in bundles {
            places.extend(points(bundle.device)?.into_iter().map(|p| (p, bundle.device)));
        }
        // Resolve the deepest component prefix, including mounts of other
        // loops. A bind alias may also be identifiable by stat alone.
        places.sort_by_key(|(p, _)| std::cmp::Reverse(p.components().count()));
        let mut links = Vec::new();
        for bundle in bundles {
            if let Some((_, dev)) = places.iter().find(|(at, _)| bundle.file.starts_with(at)) {
                links.push((*dev, bundle.device));
            }
            if let Ok(meta) = fs::metadata(&bundle.file) {
                links.push((identity(&meta).0, bundle.device));
            }
        }
        // A nested bundle can appear first in /sys/block.
        let mut busy = BTreeSet::new();
        loop {
            let mut changed = false;
            for &(parent, child) in &links {
                let Some(sources) = owners.get(&parent).cloned() else { continue };
                busy.extend(sources.iter().cloned());
                let known = owners.entry(child).or_default();
                let before = known.len();
                known.extend(sources);
                changed |= known.len() != before;
            }
            if !changed { break; }
        }
        Ok(Self { owners, busy })
    }

    pub fn tracks(&self, device: Device) -> bool {
        self.owners.contains_key(&device)
    }

    pub fn mark(&mut self, device: Device) -> Result<()> {
        self.busy.extend(self.owners.get(&device).context("untracked service file")?.iter().cloned());
        Ok(())
    }
}

#[derive(Default)]
pub struct Handles(pub BTreeMap<Identity, (File, PathBuf)>);

impl Handles {
    /// Some page-size compatibility mappings have synthetic endpoints. A
    /// missing map_files entry must still pass require() via the process root.
    pub fn observe(&mut self, path: &Path, sources: &Sources, mapping: bool) -> Result<()> {
        let meta = match fs::metadata(path) {
            Ok(meta) => meta,
            Err(e) if mapping && e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e).with_context(|| format!("stat {}", path.display())),
        };
        let id = identity(&meta);
        if meta.is_file() && sources.tracks(id.0) {
            self.require(path, id)?;
        }
        Ok(())
    }

    pub fn require(&mut self, path: &Path, expected: Identity) -> Result<()> {
        if self.0.contains_key(&expected) { return Ok(()); }
        let file = File::options().read(true).custom_flags(libc::O_NONBLOCK).open(path)
            .with_context(|| format!("open service file {}", path.display()))?;
        let meta = file.metadata().with_context(|| format!("stat {}", path.display()))?;
        ensure!(meta.is_file() && identity(&meta) == expected, "mapped file identity changed: {}", path.display());
        self.0.insert(expected, (file, path.to_owned()));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::FileExt;

    #[test]
    fn opened_nested_bundles_pin_the_deepest_real_partition_even_without_maps() {
        let mounts = [((1, 1), "/vendor".into()), ((1, 2), "/vendor/odm".into()), ((1, 3), "/product".into())];
        let bundles = [
            Opened { device: (7, 8), file: "/apex/libraries/more.apex".into() },
            Opened { device: (7, 4), file: "/vendor/odm/lib/vndk.apex".into() },
            Opened { device: (7, 7), file: "/vendor_dlkm/other.apex".into() },
            Opened { device: (7, 9), file: "/skyward/firmware-memory/image".into() },
        ];
        let mut sources = Sources::new(mounts, &bundles, |d| Ok(if d == (7, 4) { vec!["/apex/libraries".into()] } else { vec![] })).unwrap();
        assert!(sources.tracks((7, 8)));
        assert!(!sources.tracks((7, 7)));
        assert!(!sources.tracks((7, 9)));
        assert_eq!(sources.busy, BTreeSet::from([PathBuf::from("/vendor/odm")]));
        sources.mark((7, 8)).unwrap();
        sources.mark((1, 3)).unwrap();
        assert_eq!(sources.busy.len(), 2);
        assert!(sources.mark((7, 9)).is_err());
    }

    #[test]
    fn open_descriptors_survive_replacement_but_new_files_cannot_substitute() {
        let dir = tempfile::tempdir().unwrap();
        let name = dir.path().join("lib.so");
        fs::write(&name, b"old").unwrap();
        let original = File::open(&name).unwrap();
        let id = identity(&original.metadata().unwrap());
        let sources = Sources::new([(id.0, dir.path().to_owned())], &[], |_| unreachable!()).unwrap();
        let mut handles = Handles::default();
        let fd = PathBuf::from(format!("/proc/self/fd/{}", original.as_raw_fd()));
        handles.observe(&fd, &sources, false).unwrap();
        same_executable(&name, &fd).unwrap();
        fs::remove_file(&name).unwrap();
        fs::write(&name, b"new").unwrap();
        assert!(same_executable(&name, &fd).is_err());
        let mut other = Handles::default();
        assert!(other.require(&name, id).unwrap_err().to_string().contains("identity changed"));
        let next = identity(&fs::metadata(&name).unwrap());
        assert!(other.require(&name, ((7, u32::MAX), next.1)).is_err());
        drop(original);
        handles.require(&name, id).unwrap();
        let mut bytes = [0; 3];
        handles.0[&id].0.read_exact_at(&mut bytes, 0).unwrap();
        assert_eq!(&bytes, b"old");
        assert_eq!(handles.0.len(), 1);
        let missing = dir.path().join("synthetic-map");
        other.observe(&missing, &sources, true).unwrap();
        assert!(other.observe(&missing, &sources, false).is_err());
        assert!(other.require(&missing, id).is_err());
        other.require(&name, next).unwrap();
    }
}
