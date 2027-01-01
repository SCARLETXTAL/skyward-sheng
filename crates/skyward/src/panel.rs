//! The part of the input path shared by the Android event loop and host tests.

use anyhow::{Context, Result};
use skyward_config::Touch as Controller;
use skyward_ui::app::Touch;
use std::collections::BTreeSet;

/// Evdev's ranges are inclusive. Map in normalized coordinates before scaling
/// to the native panel, so even an inverted corner is a valid pixel.
pub fn point(
    touch: &Controller,
    ranges: ((i32, i32), (i32, i32)),
    size: (f32, f32),
    raw: (i32, i32),
) -> (f32, f32) {
    let normalized = |p: i32, (lo, hi): (i32, i32)| {
        ((p as f64 - lo as f64) / (hi as f64 - lo as f64).max(1.0)).clamp(0.0, 1.0) as f32
    };
    let (x, y) = touch.map(normalized(raw.0, ranges.0), normalized(raw.1, ranges.1));
    let pixel = |v: f32, extent: f32| (v * extent).min((extent - 1.0).max(0.0));
    (pixel(x, size.0), pixel(y, size.1))
}

pub fn ignored(touch: &Controller, name: Option<&str>) -> bool {
    touch.ignored_devices.iter().any(|pen| Some(pen.as_str()) == name)
}

/// Both the initial probe and a delayed wake use exactly these writes.
pub fn configure(touch: &Controller, mut logged: impl FnMut(&str) -> Result<()>) -> Result<()> {
    for write in &touch.writes {
        std::fs::write(&write.path, &write.value).with_context(|| format!("configure touchscreen at {}", write.path))?;
        logged(&format!("wrote {} to {} for the touchscreen", write.value, write.path))?;
    }
    Ok(())
}

/// A contact begun on the two moving snapshots must never release on the
/// new page. A second finger cannot end the first one's suppression.
#[derive(Default)]
pub struct TurnTouches(BTreeSet<u32>);

impl TurnTouches {
    pub fn busy(&self) -> bool {
        !self.0.is_empty()
    }

    pub fn suppress(&mut self, touch: Touch, turning: bool) -> bool {
        if !turning && !self.busy() {
            return false;
        }
        match touch {
            Touch::Down(id, ..) | Touch::Move(id, ..) => { self.0.insert(id); }
            Touch::Up(id) => { self.0.remove(&id); }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use skyward_ui::rotation::Rotation;
    use skyward_ui::slots::Slots;

    fn sheng() -> Controller {
        skyward_config::DeviceConfig::parse(include_str!("../../../devices/sheng.toml")).unwrap().touch
    }

    #[test]
    fn controller_then_rotation_preserves_slots_and_corners() {
        let touch = sheng();
        let mut slots = Slots::new(2);
        let place = |x, y| point(&touch, ((10, 2010), (-50, 2950)), (3048.0, 2032.0), (x, y));
        for (slot, x, y) in [(0, 10, -50), (1, 2010, 2950)] {
            slots.select(slot);
            slots.contact(101 + slot as i32);
            slots.x(x);
            slots.y(y);
        }
        let events = slots.report(place);
        assert_eq!(events, [Touch::Down(0, 0.0, 2031.0), Touch::Down(1, 3047.0, 0.0)]);
        assert_eq!(Rotation::Right.touch(events[0], 3048, 2032), Touch::Down(0, 2031.0, 3047.0));
        assert_eq!(Rotation::Right.touch(events[1], 3048, 2032), Touch::Down(1, 0.0, 0.0));
        assert_eq!(place(510, 2200), (2286.0, 1524.0));
        assert_eq!(place(-100, 9999), (3047.0, 2031.0));
        assert_eq!(point(&Controller::default(), ((0, 10), (0, 20)), (100.0, 200.0), (5, 10)), (50.0, 100.0));
        assert!(ignored(&touch, Some("NVTCapacitivePenM80p")));
        assert!(!ignored(&touch, Some("NVTCapacitiveTouchScreen")));
        assert!(!ignored(&touch, None));
    }

    #[test]
    fn turning_swallows_the_whole_gesture_including_late_releases() {
        let mut fingers = TurnTouches::default();
        for id in [4, 2] {
            assert!(fingers.suppress(Touch::Down(id, 10.0, 20.0), true));
        }
        assert!(fingers.suppress(Touch::Up(4), false));
        assert!(fingers.busy());
        assert!(fingers.suppress(Touch::Move(2, 1.0, 2.0), false));
        assert!(fingers.suppress(Touch::Up(2), false));
        assert!(!fingers.busy());
        assert!(!fingers.suppress(Touch::Down(2, 5.0, 6.0), false));
    }

    #[test]
    fn wake_replays_volatile_setup_and_reports_a_missing_node() {
        let dir = tempfile::tempdir().unwrap();
        let node = dir.path().join("reset");
        let mut touch = sheng();
        touch.writes[0].path = node.display().to_string();
        let mut log = Vec::new();
        for _ in 0..2 {
            std::fs::write(&node, "0").unwrap();
            configure(&touch, |line| { log.push(line.to_owned()); Ok(()) }).unwrap();
            assert_eq!(std::fs::read(&node).unwrap(), b"1");
        }
        assert_eq!(log.len(), 2);
        touch.writes[0].path = dir.path().join("missing/reset").display().to_string();
        let error = configure(&touch, |_| panic!("never report success on failure")).unwrap_err();
        assert!(error.to_string().contains("missing/reset"));
    }
}
