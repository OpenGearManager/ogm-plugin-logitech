// SPDX-License-Identifier: MIT
//! Protocol layer against the simulated devices.

use std::sync::mpsc;
use std::time::Duration;

use ogm_hidpp::features::{self, dpi, led, macro_keys, onboard, per_key, report_rate};
use ogm_hidpp::sim::{SimDevice, SimReceiver, SimState};
use ogm_hidpp::{Bus, Device, Error, WIRED_DEVICE_INDEX};

#[test]
fn g502_features() {
    let sim = SimDevice::g502();
    let dev = Device::new(sim.transport(), WIRED_DEVICE_INDEX);

    assert_eq!(features::protocol_version(&dev).unwrap(), (4, 2));
    assert_eq!(
        features::device_name(&dev).unwrap(),
        "G502 Proteus Spectrum"
    );
    let list = features::list_features(&dev).unwrap();
    assert!(list.contains(&(features::ADJUSTABLE_DPI, 3)));
    assert!(!dev.has_feature(features::PER_KEY_LIGHTING).unwrap());

    assert_eq!(
        dpi::list(&dev, 0).unwrap(),
        dpi::DpiList::Range {
            min: 200,
            max: 12000,
            step: 50
        }
    );
    dpi::set(&dev, 0, 800).unwrap();
    assert_eq!(dpi::get(&dev, 0).unwrap(), (800, 1600));
    assert!(matches!(
        dpi::set(&dev, 0, 50),
        Err(Error::Device { code: 0x02 })
    ));

    assert_eq!(report_rate::list(&dev).unwrap(), vec![1, 2, 4, 8]);
    report_rate::set(&dev, 4).unwrap();
    assert_eq!(report_rate::get(&dev).unwrap(), 4);

    let info = led::info(&dev).unwrap();
    assert_eq!(info.zone_count, 2);
    let zone = led::zone_info(&dev, 1).unwrap();
    assert_eq!(led::location_name(zone.location), "Logo");
    let effects = led::zone_effects(&dev, &zone).unwrap();
    let breathing = effects
        .iter()
        .find(|e| e.effect_id == led::EFFECT_BREATHING)
        .unwrap();
    let effect = led::Effect::Breathing {
        rgb: [1, 2, 3],
        period_ms: 3000,
        brightness: 100,
    };
    led::set_zone_effect(&dev, 1, breathing.index, effect.params(), true).unwrap();
    assert_eq!(sim.state().zones[1].current, (3, effect.params(), true));

    assert_eq!(onboard::mode(&dev).unwrap(), onboard::MODE_ONBOARD);
}

#[test]
fn g910_keys_and_notifications() {
    let sim = SimDevice::g910();
    let dev = Device::new(sim.transport(), WIRED_DEVICE_INDEX);

    let keys: Vec<(u8, [u8; 3])> = (0x04..0x04 + 20).map(|c| (c, [c, 0, 0])).collect();
    per_key::set_keys(&dev, per_key::GROUP_KEYS, &keys).unwrap();
    per_key::set_keys(&dev, per_key::GROUP_LOGO, &[(1, [9, 9, 9])]).unwrap();
    per_key::commit(&dev).unwrap();
    {
        let st = sim.state();
        assert_eq!(st.per_key.len(), 21);
        assert_eq!(st.per_key[&(per_key::GROUP_KEYS, 0x10)], [0x10, 0, 0]);
        assert_eq!(st.commits, 1);
    }

    macro_keys::set_gkeys_software_control(&dev, true).unwrap();
    macro_keys::set_mkey_leds(&dev, 0b010).unwrap();
    assert!(sim.state().gkeys_software);
    assert_eq!(sim.state().mkey_leds, 2);

    let (tx, rx) = mpsc::channel();
    dev.on_notification(move |r| {
        let _ = tx.send((r.feature_index(), macro_keys::pressed_mask(&r.params)));
    });
    sim.notify(features::GKEYS, 0, &[0b100, 0]);
    let (idx, mask) = rx.recv_timeout(Duration::from_secs(2)).unwrap();
    assert_eq!(idx, sim.index_of(features::GKEYS).unwrap());
    assert_eq!(mask, 0b100);
}

#[test]
fn g915_rgb_effects_and_per_key_v2() {
    use features::{per_key_v2, rgb};
    let sim = SimDevice::g915(&[1, 4, 104, 210]);
    let dev = Device::new(sim.transport(), WIRED_DEVICE_INDEX);

    let info = rgb::info(&dev).unwrap();
    assert_eq!(info.zone_count, 2);
    let zone = rgb::zone_info(&dev, 1).unwrap();
    assert_eq!((zone.location, zone.num_effects), (2, 3));
    let effects = rgb::zone_effects(&dev, &zone).unwrap();
    assert_eq!(effects[2].effect_id, led::EFFECT_BREATHING);
    rgb::set_zone_effect(&dev, 1, 1, led::Effect::Static { rgb: [1, 2, 3] }.params()).unwrap();
    rgb::set_software_control(&dev, true).unwrap();

    assert_eq!(per_key_v2::keys(&dev).unwrap(), [1, 4, 104, 210]);
    per_key_v2::set_keys(&dev, &[(1, [9, 9, 9])]).unwrap();
    per_key_v2::frame_end(&dev).unwrap();

    let st = sim.state();
    let sent = |feature: u16, function: u8| -> Vec<Vec<u8>> {
        st.log
            .iter()
            .filter(|(f, n, _)| (*f, *n) == (feature, function))
            .map(|(.., p)| p.clone())
            .collect()
    };
    assert_eq!(
        sent(features::RGB_EFFECTS, 1)[0][..13],
        [1, 1, 1, 2, 3, 0, 0, 0, 0, 0, 0, 0, 1]
    );
    assert_eq!(sent(features::RGB_EFFECTS, 5)[0][..3], rgb::SW_TAKE);
    assert_eq!(sent(features::PER_KEY_LIGHTING_V2, 1)[0][..4], [1, 9, 9, 9]);
    assert_eq!(sent(features::PER_KEY_LIGHTING_V2, 7)[0][0], 0);
}

#[test]
fn backlight2() {
    use features::backlight;
    let mut s = SimState::basic("MX Keys", 0, &[features::BACKLIGHT2]);
    s.versions = vec![(features::BACKLIGHT2, 3)];
    s.canned = vec![
        (
            (features::BACKLIGHT2, 0, vec![]),
            vec![1, 0x18, 0x28, 0, 0, 2, 12, 0, 6, 0, 60, 0],
        ),
        ((features::BACKLIGHT2, 2, vec![]), vec![8]),
    ];
    let sim = SimDevice::new(s, WIRED_DEVICE_INDEX);
    let dev = Device::new(sim.transport(), WIRED_DEVICE_INDEX);
    assert_eq!(
        features::feature_version(&dev, features::BACKLIGHT2).unwrap(),
        Some(3)
    );
    assert_eq!(
        features::feature_version(&dev, features::RGB_EFFECTS).unwrap(),
        None
    );
    let mut b = backlight::get(&dev).unwrap();
    assert!(b.enabled);
    assert_eq!(b.mode(), 3);
    assert_eq!(b.level, 2);
    assert_eq!(backlight::level_count(&dev).unwrap(), 8);
    b.level = 5;
    backlight::set(&dev, &b).unwrap();
    let st = sim.state();
    let (.., p) = st
        .log
        .iter()
        .find(|(f, n, _)| (*f, *n) == (features::BACKLIGHT2, 1))
        .unwrap();
    assert_eq!(p[..10], [1, 0x18, 0xff, 5, 12, 0, 6, 0, 60, 0]);
}

#[test]
fn unplug_fails_requests() {
    let sim = SimDevice::g502();
    let dev = Device::new(sim.transport(), WIRED_DEVICE_INDEX);
    features::device_name(&dev).unwrap();
    sim.unplug();
    std::thread::sleep(Duration::from_millis(150));
    assert!(dev.is_disconnected());
    assert!(matches!(dpi::get(&dev, 0), Err(Error::Disconnected)));
}

#[test]
fn receiver_with_two_devices() {
    let mut mouse = SimState::basic("MX Master 3S", 3, &[features::UNIFIED_BATTERY]);
    mouse.unit_id = [1, 2, 3, 4];
    mouse.battery = vec![85, 8, 1, 1];
    let keyboard = SimState::basic("MX Keys", 0, &[features::BATTERY_STATUS]);
    let receiver = SimReceiver::new(vec![mouse, keyboard]);
    let bus = Bus::new(receiver.transport());

    // The receiver itself speaks HID++ 1.0; an empty slot is an error, not a timeout.
    let quick = |i: u8| bus.device(i).with_timeout(Duration::from_millis(500));
    assert_eq!(
        features::protocol_version(&quick(WIRED_DEVICE_INDEX)).unwrap(),
        (1, 0)
    );
    assert!(matches!(
        features::protocol_version(&quick(3)),
        Err(Error::Device { code: 0x08 })
    ));

    let (m, k) = (bus.device(1), bus.device(2));
    assert_eq!(features::device_name(&m).unwrap(), "MX Master 3S");
    assert_eq!(features::device_name(&k).unwrap(), "MX Keys");
    assert_eq!(
        features::device_kind(&m).unwrap(),
        features::DeviceKind::Mouse
    );
    assert_eq!(
        features::device_ids(&m).unwrap().unit_id,
        Some([1, 2, 3, 4])
    );
    assert_eq!(features::device_ids(&k).unwrap().unit_id, None);
    let f = features::battery::feature(&m).unwrap().unwrap();
    let b = features::battery::read(&m, f).unwrap();
    assert_eq!((b.percent, b.charging), (85, true));

    // Notifications reach only the device they are from.
    let (tx, rx) = mpsc::channel();
    k.on_notification(move |r| tx.send(r.params[0]).unwrap());
    receiver
        .device(1)
        .notify(features::UNIFIED_BATTERY, 0, &[10]);
    receiver
        .device(2)
        .notify(features::BATTERY_STATUS, 0, &[42]);
    assert_eq!(rx.recv_timeout(Duration::from_secs(2)).unwrap(), 42);
    assert!(rx.try_recv().is_err());
}
