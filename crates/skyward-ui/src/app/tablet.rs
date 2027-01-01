//! Regression cases from the sheng port, exercised through the common sidebar.
use super::*;
use super::testing::*;
use skyward_info::Charge;

fn sheng() -> skyward_config::DeviceConfig {
    skyward_config::DeviceConfig::parse(include_str!("../../../../devices/sheng.toml")).unwrap()
}

fn section(app: &mut App, screen: Screen) -> (f32, f32) {
    let sp = app.split.as_mut().expect("split panel");
    let (x, y) = sp.frame.as_ref().unwrap().hits.iter().find(|hit| hit.action == Action::Open(screen)).unwrap().rect.centre();
    if y - sp.scroll >= app.h as f32 {
        sp.scroll = sp.max_scroll(app.h);
    }
    (x, y - sp.scroll)
}

fn detail(width: u32) -> u32 {
    width - width / 3
}

#[test]
fn tablet_sidebar_opens_dual_boot_and_stays_there_while_switching() {
    let cfg = sheng();
    let (f, info) = (fonts(), info());
    let mut app = App::new(Screen::Home, 3048, 2032, 2.5);
    app.configure_device(&cfg);
    app.tick(0);
    let mut canvas = Canvas::new(3048, 2032);
    app.compose(&mut canvas, &f, &info, "12:00", 1000);
    app.state.dual_boot = true;
    app.refresh();
    app.compose(&mut canvas, &f, &info, "12:00", 1100);
    let (x, y) = section(&mut app, Screen::Systems);
    app.touch(Touch::Down(7, x, y), &f, 1200);
    let effects = app.touch(Touch::Up(7), &f, 1210);
    assert_eq!(app.screen(), Screen::Systems);
    assert!(effects.contains(&Effect::ReadSystems));
    app.state.systems_work = Some(SystemsWork::Switching(Who::Other));
    app.compose(&mut canvas, &f, &info, "12:00", 1300);
    let (x, y) = section(&mut app, Screen::Wipe);
    app.touch(Touch::Down(7, x, y), &f, 1400);
    assert!(app.touch(Touch::Up(7), &f, 1410).is_empty());
    assert_eq!(app.screen(), Screen::Systems);
    assert_eq!(app.state.systems_work, Some(SystemsWork::Switching(Who::Other)));
}

#[test]
fn tablet_rotation_can_compose_about_before_the_next_tick() {
    let cfg = sheng();
    let (f, info) = (fonts(), info());
    let mut app = App::new(Screen::Home, 3048, 2032, 2.5);
    app.configure_device(&cfg);
    app.tick(1000);
    let mut canvas = Canvas::new(3048, 2032);
    app.compose(&mut canvas, &f, &info, "12:00", 1000);
    for (w, h) in [(2032, 3048), (3048, 2032)] {
        app.resize(w, h);
        canvas = Canvas::new(w, h);
        // The runtime needs this snapshot before it starts the turn animation.
        app.compose(&mut canvas, &f, &info, "12:00", 1500);
        assert_eq!(app.screen(), Screen::About);
    }
}

#[test]
fn resizing_a_tablet_keeps_its_page_and_work_in_both_directions() {
    let cfg = sheng();
    let mut app = App::new(Screen::Home, 3048, 2032, 2.5);
    app.push(Screen::Installing);
    app.configure_device(&cfg);
    app.state.code = "123456".into();
    app.state.install = Install::Flashing { partition: "system".into(), stage: None };
    for (width, height) in [(2032, 3048), (3048, 2032), (2032, 3048)] {
        app.resize(width, height);
        assert!(app.split_active());
        assert_eq!(app.pane_w(), detail(width));
        assert_eq!(app.h, height);
        assert_eq!(app.screen(), Screen::Installing);
        assert_eq!(app.state.code, "123456");
        assert!(matches!(app.state.install, Install::Flashing { ref partition, .. } if partition == "system"));
        app.resize(width, height);
        assert_eq!(app.pane_w(), detail(width));
    }
}

#[test]
fn rotation_waits_for_release_and_obeys_the_switch_and_fastboot() {
    use crate::rotation::Rotation;
    let cfg = sheng();
    let mut app = App::new(Screen::Home, 3048, 2032, 2.5);
    app.configure_device(&cfg);
    let f = fonts();
    app.touch(Touch::Down(7, 10.0,10.0), &f, 1000);
    app.follow_rotation(Some(Rotation::Right));
    assert_eq!(app.rotation(), Rotation::Native);
    app.touch(Touch::Down(9, 900.0, 300.0), &f, 1005);
    app.touch(Touch::Up(7), &f, 1010);
    app.follow_rotation(None);
    assert_eq!(app.rotation(), Rotation::Native, "the second finger still rests on the glass");
    app.touch(Touch::Up(9), &f, 1020);
    app.follow_rotation(None);
    assert_eq!(app.rotation(), Rotation::Right);
    app.state.auto_rotate = false;
    app.follow_rotation(Some(Rotation::Left));
    assert_eq!(app.rotation(), Rotation::Right, "off keeps the current direction");
    app.state.auto_rotate = true;
    app.sleep(2000);
    assert!(!app.rotation_enabled());
    app.follow_rotation(Some(Rotation::Left));
    assert_eq!(app.rotation(), Rotation::Right);
    app.display_on = true;
    app.stack.push((Screen::Fastboot, 0.0, Focus::Unset));
    assert!(!app.rotation_enabled());
    assert_eq!(app.rotation(), Rotation::Native);
    app.follow_rotation(Some(Rotation::Left));
    assert_eq!(app.state.rotation, Rotation::Right);
    app.stack.pop();
    assert_eq!(app.rotation(), Rotation::Right);
}

#[test]
fn tablet_fastboot_stays_fullscreen_and_recovery_restores_the_sidebar() {
    let cfg = sheng();
    let mut app = App::new(Screen::Fastboot, 3048, 2032, 2.5);
    app.configure_device(&cfg);
    assert_eq!(app.w, 3048);
    assert_eq!(app.pane_w(), 3048);
    assert!(!app.split_active());
    let f = fonts();
    let i = info();
    let mut canvas = Canvas::new(3048, 2032);
    app.tick(1000);
    app.compose(&mut canvas, &f, &i, "12:00", 1000);
    app.enter_recovery();
    assert_eq!(app.pane_w(), detail(3048));
    assert!(app.split.is_some());
    assert!(app.split_active());
    assert_eq!(app.screen(), Screen::About);
    app.tick(1100);
    app.compose(&mut canvas, &f, &i, "12:00", 1100);
}

#[test]
fn tablet_navigation_stays_beside_details_and_hides_unsupported_vibration() {
    let cfg = sheng();
    let f = fonts();
    let i = info();
    let mut app = App::new(Screen::Home, 3048, 2032, 2.5);
    app.state.data = Data::Open;
    app.configure_device(&cfg);
    app.configure_device(&cfg);
    assert_eq!(app.pane_w(), detail(3048), "configuration does not shrink the detail pane twice");
    assert_eq!(app.screen(), Screen::About);
    app.tick(0);
    let mut canvas = Canvas::new(3048, 2032);
    app.compose(&mut canvas, &f, &i, "12:00", 0);
    let global = app.full_theme();
    let mut bar = Canvas::filled(3048, 100, global.pal.bg);
    widgets::status_bar(&mut bar, &global, &f, &app.bar("12:00", &i), global.pal.status);
    assert_eq!(canvas.crop(0, 0, 350, 100).data, bar.crop(0, 0, 350, 100).data,
        "the time uses the left edge of the physical display");
    let (x, y) = section(&mut app, Screen::Settings);
    app.touch(Touch::Down(7, x, y), &f, 1000);
    app.touch(Touch::Up(7), &f, 1010);
    assert_eq!(app.screen(), Screen::Settings);
    assert_eq!(app.sidebar_active(), Some(Screen::Settings));
    let frame = app.frame(&f, &i);
    assert!(!frame.back, "the section is selected from the fixed sidebar");
    assert!(frame.hits.iter().all(|h| !matches!(h.action,
        Action::Slider(Slider::Vibration) | Action::Toggle(Switch::Vibrate))));
    let track = frame.hits.iter().find(|h| h.action == Action::Slider(Slider::Brightness)).unwrap().rect;
    app.end_turn();
    app.compose(&mut canvas, &f, &i, "12:00", 1100);
    // Input coordinates include the sidebar offset; the original controls do not.
    // Inside the left cap, before the start of the knob's travel.
    let x = app.split.as_ref().unwrap().sidebar_w as f32 + track.x + track.h / 4.0;
    let cy = track.centre().1 - app.top().1;
    app.touch(Touch::Down(7, x, cy), &f, 1200);
    assert!(matches!(app.drag, Drag::Slider(Slider::Brightness, _)), "missed the visible track at {x}, {cy}");
    app.touch(Touch::Up(7), &f, 1210);
    assert!((app.state.brightness - 1.0/4095.0).abs() < 0.00001);
    assert!(search::find_available("vibr", Lang::En, |_| true, app.state.supports_vibration).is_empty());
    app.back(1300);
    assert_eq!(app.screen(), Screen::Settings, "back cannot expose the phone home menu");
    app.stack.push((Screen::Installing, 0.0, Focus::Unset));
    app.state.install = Install::Flashing { partition: "recovery".into(), stage: None };
    assert!(app.open_from_sidebar(Screen::Wipe, 1400).is_empty());
    assert_eq!(app.screen(), Screen::Installing, "sidebar navigation cannot leave partition writes");
}

#[test]
fn a_sidebar_touch_cannot_wake_the_tablet_or_open_a_page_just_after_power_wakes_it() {
    let cfg = sheng();
    let mut app = App::new(Screen::Home, 3048, 2032, 2.5);
    app.configure_device(&cfg);
    app.display_on = false;
    let f = fonts();
    app.touch(Touch::Down(7, 150.0, 1700.0), &f, 1000);
    assert!(!app.display_on, "only the power key wakes the dark panel");
    app.touch(Touch::Up(7), &f, 5000);
    press(&mut app, Key::Power, 6000);
    assert!(app.display_on);
    app.touch(Touch::Down(7, 150.0, 1700.0), &f, 6010);
    app.touch(Touch::Up(7), &f, 6020);
    assert_eq!(app.screen(), Screen::About);
}

#[test]
fn tablet_screen_off_fade_covers_the_sidebar_and_detail() {
    let cfg = sheng();
    let (f, i) = (fonts(), info());
    let mut app = App::new(Screen::Home, 3048, 2032, 2.5);
    app.configure_device(&cfg);
    app.tick(0);
    let mut canvas = Canvas::new(3048, 2032);
    app.compose(&mut canvas, &f, &i, "12:00", 1000);
    assert!(canvas.data.iter().any(|&v| v != 0));
    press(&mut app, Key::Power, 1100);
    app.tick(1465);
    app.compose(&mut canvas, &f, &i, "12:00", 1465);
    assert!(canvas.data.as_chunks::<4>().0.iter().all(|p| p[..3] == [0, 0, 0]),
        "both panes and the full-width status bar fade to black");
}

#[test]
fn tablet_charging_covers_both_panes_and_dismisses_without_selecting_a_section() {
    let cfg = sheng();
    let f = fonts();
    let i = DeviceInfo { battery: Some(battery_at(64, Charge::Charging)), ..info() };
    let mut app = App::new(Screen::Home, 3048, 2032, 2.5);
    app.configure_device(&cfg);
    app.tick(0);
    let mut canvas = Canvas::new(3048, 2032);
    app.compose(&mut canvas, &f, &i, "12:00", 1000);
    assert!(app.dither.is_some(), "the About page has a detail-width dither");
    let (x, y) = section(&mut app, Screen::Settings);
    app.plugged(1100, true);
    app.tick(2000);
    app.compose(&mut canvas, &f, &i, "12:00", 2000);
    let center_foot = ((canvas.h - 4) * canvas.w + canvas.w / 2) as usize * 4;
    assert!(canvas.data[center_foot + 2] > 40, "charging art spans the physical display");
    app.touch(Touch::Down(7, x, y), &f, 2010);
    app.touch(Touch::Up(7), &f, 2020);
    assert!(!app.charge_shown());
    assert_eq!(app.screen(), Screen::About, "dismissing the overlay does not press the sidebar beneath");
    app.tick(2400);
    app.compose(&mut canvas, &f, &i, "12:00", 2400);
    assert_eq!(app.pane_w(), detail(3048), "the detail pane keeps its own width after charging");
}

#[test]
fn tablet_portrait_is_opt_in_and_the_home_root_is_always_valid() {
    let mut app = App::new(Screen::Home, 2032, 3048, 2.5);
    assert!(!app.split_active());
    app.configure_device(&sheng());
    assert_eq!(app.screen(), Screen::About);
    assert!(app.split_active());
    assert_eq!(app.pane_w(), detail(2032));
    app.open_from_sidebar(Screen::Settings, 0);
    app.open_from_sidebar(Screen::Search, 1);
    app.state.search = "storage".into();
    app.split.as_mut().unwrap().key_pane = Pane::Detail;
    app.resize(3048, 2032);
    assert_eq!(app.focus_pane(), Pane::Detail);
    assert_eq!(app.state.search, "storage");
    app.back(2);
    assert_eq!(app.screen(), Screen::Settings);
    assert_eq!(app.focus_pane(), Pane::Sidebar);
    app.resize(1000, 2400);
    assert!(!app.split_active());
    assert_eq!(app.screen(), Screen::Settings);
    assert_eq!(app.pane_w(), 1000);
    app.back(3);
    assert_eq!(app.screen(), Screen::Home);
    app.resize(2032, 3048);
    assert_eq!(app.screen(), Screen::About);
    assert_eq!(app.stack.len(), 2);
    let mut phone = App::new(Screen::Home, 2032, 3048, 2.5);
    phone.configure_device(&skyward_config::DeviceConfig::parse(include_str!("../../../../devices/ishtar.toml")).unwrap());
    assert!(!phone.split_active());
    assert_eq!(phone.screen(), Screen::Home);
    assert!(phone.state.supports_vibration);
    assert!(!phone.rotation_enabled());
}

#[test]
fn tablet_crossing_the_divider_or_scrolling_does_not_select_a_section() {
    let (f, i) = (fonts(), info());
    let mut app = App::new(Screen::Home, 2032, 3048, 2.5);
    app.configure_device(&sheng());
    let mut canvas = Canvas::new(2032, 3048);
    app.compose(&mut canvas, &f, &i, "12:00", 0);
    let sw = app.split.as_ref().unwrap().sidebar_w as f32;
    let (x, y) = section(&mut app, Screen::Settings);
    for (id, start, end) in [(3, (x, y), (sw + 100.0, y)), (5, (sw + 100.0, y), (x, y)), (8, (x, y), (x, y - 180.0))] {
        app.touch(Touch::Down(id, start.0, start.1), &f, 200);
        app.touch(Touch::Move(id, end.0, end.1), &f, 240);
        app.touch(Touch::Up(id), &f, 250);
        assert_eq!(app.screen(), Screen::About);
        assert!(app.finger.is_none() && app.contacts.is_empty());
    }
    app.open_from_sidebar(Screen::Settings, 300);
    let (x, y) = spot(&mut app, &f, &i, Action::Open(Screen::Language));
    app.touch(Touch::Down(9, sw + x, y), &f, 400);
    app.touch(Touch::Move(9, sw - 30.0, y), &f, 450);
    app.touch(Touch::Move(9, sw + x, y), &f, 470);
    app.touch(Touch::Up(9), &f, 490);
    assert_eq!(app.screen(), Screen::Settings);
}

#[test]
fn tablet_resize_cancels_the_old_gesture_and_keeps_unsaved_text() {
    let (f, i) = (fonts(), info());
    let mut app = App::new(Screen::Home, 3048, 2032, 2.5);
    app.configure_device(&sheng());
    let mut canvas = Canvas::new(3048, 2032);
    app.compose(&mut canvas, &f, &i, "12:00", 0);
    let (x, y) = section(&mut app, Screen::Settings);
    app.touch(Touch::Down(5, x, y), &f, 10);
    app.resize(2032, 3048);
    assert!(app.touch(Touch::Up(5), &f, 20).is_empty());
    assert_eq!(app.screen(), Screen::About);
    app.text_opened(&f, "/tmp/note".into(), Ok(Some(b"draft".to_vec())), 30);
    app.state.editor.as_mut().unwrap().insert('a');
    let before = app.state.editor.as_ref().unwrap().text();
    app.resize(3048, 2032);
    let ed = app.state.editor.as_ref().unwrap();
    assert_eq!(ed.text(), before);
    assert!(ed.changed());
    assert_eq!(ed.cols() + ed.gutter(), app.editor_layout().cols);
    assert_eq!(app.screen(), Screen::Editor);
    app.compose(&mut canvas, &f, &i, "12:00", 100);
    app.open_from_sidebar(Screen::Wipe, 150);
    assert_eq!(app.screen(), Screen::Unsaved);
}

#[test]
fn tablet_resize_notifies_a_live_pty_once_and_keeps_its_contents() {
    let (f, i) = (fonts(), info());
    let mut app = App::new(Screen::Home, 3048, 2032, 2.5);
    app.configure_device(&sheng());
    app.open_from_sidebar(Screen::Settings, 0);
    app.open(Screen::Terminal);
    let (rows, cols) = app.term_size(&f);
    app.term_started(rows, cols);
    assert!(app.term_output(b"still here\x07").is_empty(), "no motor");
    let fx = app.resize(2032, 3048);
    let (new_rows, new_cols) = app.term_size(&f);
    assert_ne!((rows, cols), (new_rows, new_cols));
    assert_eq!(fx, Some(Effect::TermSize { rows: new_rows, cols: new_cols }));
    assert_eq!(app.resize(2032, 3048), None);
    assert!(app.term.as_ref().unwrap().screen().contents().contains("still here"));
    let mut out = Canvas::new(2032, 3048);
    app.compose(&mut out, &f, &i, "12:00", 500);
    assert!(!app.term_output(b"\x1b[6n").is_empty(), "the same shell still receives answers");
    app.term_ended(TermEnd::Exited(0));
    assert_eq!(app.resize(3048, 2032), None);
}

#[test]
fn tablet_turn_switch_and_low_brightness_are_persisted() {
    let mut app = App::new(Screen::Home, 2032, 3048, 2.5);
    app.configure_device(&sheng());
    app.open_from_sidebar(Screen::Settings, 100);
    let (f, i) = (fonts(), info());
    let (x, y) = spot(&mut app, &f, &i, Action::Toggle(Switch::AutoRotate));
    let x = x + app.split.as_ref().unwrap().sidebar_w as f32;
    app.touch(Touch::Down(18, x, y), &f, 110);
    app.follow_rotation(Some(crate::rotation::Rotation::Inverted));
    assert!(app.touch(Touch::Up(18), &f, 125).is_empty());
    app.follow_rotation(None);
    assert!(!app.state.auto_rotate);
    assert_eq!(app.rotation(), crate::rotation::Rotation::Native);
    let min = app.state.minimum_brightness;
    for n in 0..=100 {
        let pos = n as f32 / 100.0;
        assert!((slider_from(brightness_from(pos, min), min) - pos).abs() < 1e-4);
    }
    app.state.brightness = min;
    let mut next = App::new(Screen::Home, 2032, 3048, 2.5);
    next.take_settings(Some(&app.settings()), None);
    next.configure_device(&sheng());
    assert!(!next.state.auto_rotate);
    assert_eq!(next.state.brightness, min);
    assert!(press(&mut next, Key::Power, 2500).is_empty(), "the tablet has no motor to tick");
}

#[test]
fn tablet_classic_sidebar_preserves_order_and_shows_every_icon_on_sheng() {
    let (f, i) = (fonts(), info());
    let mut app = App::new(Screen::Home, 3048, 2032, 2.5);
    assert_eq!(app.split.as_ref().unwrap().sidebar_w, 960, "generic split before configuration");
    app.configure_device(&sheng());
    app.state.wlan = Some(Wlan::default());
    app.state.dual_boot = true;
    for (w, h, expected) in [(3048, 2032, 1016), (2032, 3048, 677), (3048, 2032, 1016)] {
        app.resize(w, h);
        app.compose(&mut Canvas::new(w, h), &f, &i, "12:00", 1000);
        let sp = app.split.as_ref().unwrap();
        assert_eq!(sp.sidebar_w, expected);
        let frame = sp.frame.as_ref().unwrap();
        assert!(frame.fold.is_none());
        let actions = frame.hits.iter().map(|hit| hit.action).collect::<Vec<_>>();
        assert_eq!(actions, [
            Screen::Search, Screen::About, Screen::Wlan, Screen::Install, Screen::Systems,
            Screen::Backup, Screen::Restore, Screen::Mount, Screen::Decrypt, Screen::Wipe,
            Screen::Advanced, Screen::Settings, Screen::Reboot,
        ].map(Action::Open));
        assert_eq!(frame.hits[0].rect, Rect::new(45.0, 370.0, expected as f32 - 90.0, 105.0));
        // The original card ends at y=2035, three pixels past the landscape
        // viewport. The entire 26 dp icon and label are visible before scrolling.
        assert!(frame.hits[1..].iter().all(|hit| hit.rect.h == 120.0 && hit.rect.centre().1 + 32.5 <= h as f32));
        let reboot = frame.hits.last().unwrap().rect;
        assert_eq!(reboot.y + reboot.h, 2035.0);
        assert!(reboot.y + reboot.h - sp.max_scroll(h) <= h as f32);
        assert_eq!(frame.hits[3].rect.y - frame.hits[2].rect.y, 150.0);
        assert_eq!(frame.hits[4].rect.y - frame.hits[3].rect.y, 120.0);
    }
}

#[test]
fn tablet_fixed_search_stays_visible_and_tappable_over_scrolled_rows() {
    let (f, i) = (fonts(), info());
    let mut app = App::new(Screen::Home, 2400, 1500, 2.5);
    app.configure_device(&sheng());
    app.state.wlan = Some(Wlan::default());
    app.state.dual_boot = true;
    let mut out = Canvas::new(2400, 1500);
    app.compose(&mut out, &f, &i, "12:00", 0);
    let header = out.crop(0, 100, 760, 395);
    let sp = app.split.as_mut().unwrap();
    sp.scroll = sp.max_scroll(1500);
    assert!(sp.scroll > 400.0);
    app.compose(&mut out, &f, &i, "12:00", 100);
    assert_eq!(out.crop(0, 100, 760, 395).data, header.data);
    app.touch(Touch::Down(1, 180.0, 310.0), &f, 200);
    app.touch(Touch::Up(1), &f, 215);
    assert_eq!(app.screen(), Screen::About, "rows hidden behind the title do not receive taps");
    app.touch(Touch::Down(1, 180.0, 420.0), &f, 300);
    app.touch(Touch::Up(1), &f, 315);
    assert_eq!(app.screen(), Screen::Search);
    app.back(400);
    assert_eq!(app.screen(), Screen::About);
}

#[test]
fn tablet_notices_remain_actionable_and_keys_reach_the_last_section() {
    let f = fonts();
    let i = DeviceInfo { snapshot: SnapshotState::Snapshotted, ..info() };
    let mut app = App::new(Screen::Home, 2400, 1500, 2.5);
    app.configure_device(&sheng());
    app.state.wlan = None;
    app.state.dual_boot = false;
    let mut out = Canvas::new(2400, 1500);
    app.compose(&mut out, &f, &i, "12:00", 0);
    let hits = &app.split.as_ref().unwrap().frame.as_ref().unwrap().hits;
    assert!(hits.iter().all(|h| !matches!(h.action, Action::Open(Screen::Wlan | Screen::Systems))));
    let (x, y) = section(&mut app, Screen::Update);
    app.touch(Touch::Down(0, x, y), &f, 100);
    app.tick(225);
    app.compose(&mut out, &f, &i, "12:00", 225);
    app.touch(Touch::Up(0), &f, 240);
    assert_eq!(app.screen(), Screen::Update);
    app.compose(&mut out, &f, &i, "12:00", 1000);
    press(&mut app, Key::VolumeDown, 1050);
    assert_eq!(app.lit().unwrap().stop, Stop::Hit(Action::Open(Screen::Search)));
    assert_eq!(app.lit().unwrap().group, Group::Fixed);
    for n in 1..=20 {
        press(&mut app, Key::VolumeDown, 1100 + 20 * n);
        if app.lit().unwrap().stop == Stop::Hit(Action::Open(Screen::Reboot)) { break; }
    }
    app.tick(3500);
    app.compose(&mut out, &f, &i, "12:00", 3500);
    let last = app.lit().unwrap();
    assert_eq!(last.stop, Stop::Hit(Action::Open(Screen::Reboot)));
    let scroll = app.split.as_ref().unwrap().scroll;
    assert!(scroll > 0.0 && last.rect.y + last.rect.h - scroll <= 1500.0);
    press(&mut app, Key::Power, 3600);
    assert_eq!(app.screen(), Screen::Reboot);
}
