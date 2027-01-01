//! The sysfs entry can precede both driver firmware readiness and the
//! interface's registration. Both waits share a single deadline.
use anyhow::{Result, ensure};

pub fn wait(
    name: &str,
    mut present: impl FnMut() -> bool,
    mut up: impl FnMut() -> Result<()>,
    mut expired: impl FnMut() -> bool,
    mut pause: impl FnMut(),
) -> Result<()> {
    while !present() {
        ensure!(!expired(), "timed out waiting for the driver to create {name}");
        pause();
    }
    loop {
        match up() {
            Ok(()) => return Ok(()),
            Err(e) if !still_coming_up(&e) || expired() => return Err(e),
            Err(_) => pause(),
        }
    }
}

/// Whether what was answered says the interface is there but not ready to
/// be taken up yet: busy, from the driver, or no such device, from the
/// kernel that is still putting it on its list.
pub fn still_coming_up(e: &anyhow::Error) -> bool {
    e.chain().filter_map(|c| c.downcast_ref::<std::io::Error>()).any(|io| matches!(io.raw_os_error(), Some(libc::EBUSY | libc::ENODEV)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Context;
    use std::cell::Cell;

    #[test]
    fn an_interface_not_ready_yet_is_waited_for_and_any_other_failure_is_told() {
        let answered = |code: i32| Err::<(), _>(std::io::Error::from_raw_os_error(code)).context("read how wlan0 stands").unwrap_err();
        assert!(still_coming_up(&answered(libc::EBUSY)), "the driver is still handing the chip its firmware");
        assert!(still_coming_up(&answered(libc::ENODEV)), "the kernel is still putting the interface on its list");
        assert!(!still_coming_up(&answered(libc::EPERM)));
    }

    #[test]
    fn delayed_creation_and_cold_start_share_the_timeout_and_allow_reconnect() {
        let elapsed = Cell::new(0);
        let pause = || elapsed.set(elapsed.get() + 1);
        let mut responses = [libc::ENODEV, libc::EBUSY].into_iter();
        wait("wlan0", || elapsed.get() >= 2, || match responses.next() {
            Some(code) => Err(std::io::Error::from_raw_os_error(code).into()),
            None => Ok(()),
        }, || elapsed.get() >= 6, pause).unwrap();
        assert_eq!(elapsed.get(), 4);
        wait("wlan0", || true, || Ok(()), || false, || panic!("reconnect without delay")).unwrap();
        assert!(wait("wlan0", || false, || panic!("no device"), || elapsed.get() >= 6, pause).is_err());
        assert_eq!(elapsed.get(), 6);
        assert!(wait("wlan0", || true, || Err(std::io::Error::from_raw_os_error(libc::EBUSY).into()),
            || true, || panic!("timeout reached")).is_err());
    }
}
