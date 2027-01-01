//! An installer may receive several packages during one rescue session.
//! Recheck the firmware before each write, but move off the installed
//! system just once. A partially failed release cannot be retried as success.

use anyhow::{Context, Result, ensure};

pub struct Detach {
    check: Box<dyn Fn() -> Result<()> + Send>,
    state: State,
}

enum State {
    Mounted(Box<dyn FnOnce() -> Result<()> + Send>),
    Released,
    Failed,
}

impl Detach {
    pub fn new(check: impl Fn() -> Result<()> + Send + 'static, release: impl FnOnce() -> Result<()> + Send + 'static) -> Self {
        Self { check: Box::new(check), state: State::Mounted(Box::new(release)) }
    }

    /// An image in a physical slot does not require releasing super, but
    /// cannot proceed with stale or missing firmware isolation either.
    pub fn check(&self) -> Result<()> {
        ensure!(!matches!(self.state, State::Failed), "partition release already failed in this session");
        (self.check)().context("check firmware isolation before writing")
    }

    pub fn release(&mut self) -> Result<()> {
        self.check()?;
        if matches!(self.state, State::Released) {
            return Ok(());
        }
        let State::Mounted(release) = std::mem::replace(&mut self.state, State::Failed) else {
            unreachable!("checked the release state");
        };
        release().context("move off the installed system")?;
        self.state = State::Released;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, atomic::{AtomicBool, AtomicUsize, Ordering}};

    #[test]
    fn failed_release_stays_blocked_across_rescue_packages() {
        let mut gate = Detach::new(|| Ok(()), || anyhow::bail!("partition still held"));
        assert!(gate.release().is_err());
        assert!(gate.release().is_err());
        assert!(gate.check().is_err());
    }

    #[test]
    fn every_package_rechecks_isolation_but_only_one_detaches() {
        let ready = Arc::new(AtomicBool::new(false));
        let allowed = ready.clone();
        let count = Arc::new(AtomicUsize::new(0));
        let releases = count.clone();
        let mut gate = Detach::new(move || {
            ensure!(allowed.load(Ordering::SeqCst), "firmware unavailable");
            Ok(())
        }, move || {
            releases.fetch_add(1, Ordering::SeqCst);
            Ok(())
        });
        assert!(gate.check().is_err());
        assert!(gate.release().is_err());
        assert_eq!(count.load(Ordering::SeqCst), 0);
        ready.store(true, Ordering::SeqCst);
        gate.release().unwrap();
        gate.release().unwrap();
        ready.store(false, Ordering::SeqCst);
        assert!(gate.release().is_err());
        assert_eq!(count.load(Ordering::SeqCst), 1);
    }
}
