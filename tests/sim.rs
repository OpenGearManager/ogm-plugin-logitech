// SPDX-License-Identifier: MIT
//! The plugin end to end (through the plugin host) against simulated HID++ devices.

use std::io;
use std::sync::Arc;
use std::time::Duration;

use ogm_hid::HidInfo;
use ogm_hidpp::features;
use ogm_hidpp::sim::{SimDevice, SimReceiver, SimState};
use ogm_plugin_api::schema::{DeviceClass, LightCaps, PartKind};
use ogm_plugin_api::{Event, Values};
use ogm_plugin_host::PluginHost;
use ogm_plugin_logitech::{Backend, HIDPP_USAGE_PAGE, HIDPP_USAGE_PAGE_KEYBOARD, LogitechPlugin};
use serde_json::json;

struct SimBackend {
    g502: Arc<SimDevice>,
    g910: Arc<SimDevice>,
    /// 0x8071 / 0x8081 keyboard, not in the model table.
    g915: Arc<SimDevice>,
    /// A model the plugin has no entry for.
    unknown: Arc<SimDevice>,
    receiver: Arc<SimReceiver>,
}

fn iface(path: &str, pid: u16, usage_page: u16) -> HidInfo {
    iface_usage(path, pid, usage_page, 1)
}

fn iface_usage(path: &str, pid: u16, usage_page: u16, usage: u16) -> HidInfo {
    HidInfo {
        path: path.into(),
        vendor_id: 0x046d,
        product_id: pid,
        serial: None,
        product: None,
        usage_page,
        usage,
        interface: 1,
    }
}

impl Backend for SimBackend {
    fn enumerate(&self) -> io::Result<Vec<HidInfo>> {
        Ok(vec![
            iface("sim/g502", 0xc332, HIDPP_USAGE_PAGE),
            iface("sim/g502-mouse", 0xc332, 0x0001), // regular mouse interface: ignored
            // G keyboards expose HID++ on page 0xFF43 (long + very long collections).
            iface_usage("sim/g910", 0xc335, HIDPP_USAGE_PAGE_KEYBOARD, 0x0602),
            iface_usage("sim/g910", 0xc335, HIDPP_USAGE_PAGE_KEYBOARD, 0x0604),
            iface_usage("sim/g915", 0xc33e, HIDPP_USAGE_PAGE_KEYBOARD, 0x0602),
            iface("sim/unknown", 0xc999, HIDPP_USAGE_PAGE),
            iface("sim/receiver", 0xc548, HIDPP_USAGE_PAGE),
            iface("sim/broken", 0xc998, HIDPP_USAGE_PAGE), // cannot be opened: skipped
        ])
    }

    fn open(&self, interfaces: &[HidInfo]) -> io::Result<Box<dyn ogm_hidpp::Transport>> {
        match interfaces[0].path.as_str() {
            "sim/g502" => Ok(self.g502.transport()),
            "sim/g910" => Ok(self.g910.transport()),
            "sim/g915" => Ok(self.g915.transport()),
            "sim/unknown" => Ok(self.unknown.transport()),
            "sim/receiver" => Ok(self.receiver.transport()),
            p => Err(io::Error::new(io::ErrorKind::NotFound, p.to_owned())),
        }
    }
}

/// A wireless mouse like the MX Master 3S: battery and DPI, nothing the table knows.
fn mx_master() -> SimState {
    let mut s = SimState::basic(
        "MX Master 3S",
        3,
        &[
            features::UNIFIED_BATTERY,
            features::ADJUSTABLE_DPI,
            features::HIRES_WHEEL,
            features::SMART_SHIFT,
            features::THUMB_WHEEL,
            features::REPROG_CONTROLS_V4,
            features::CHANGE_HOST,
            0x6501,
        ],
    );
    let wheel = features::HIRES_WHEEL;
    let buttons = features::REPROG_CONTROLS_V4;
    s.canned = vec![
        ((wheel, 0, vec![]), vec![8, 0x0c]), // multiplier 8, invert + ratchet
        ((wheel, 1, vec![]), vec![0x00]),    // low resolution, not inverted
        ((features::SMART_SHIFT, 0, vec![]), vec![2, 20, 20]),
        ((features::THUMB_WHEEL, 1, vec![]), vec![0, 0]),
        ((features::CHANGE_HOST, 0, vec![]), vec![3, 0]),
        ((buttons, 0, vec![]), vec![4]),
        // cid, task, flags: left (mouse), back and gesture (divertable), a virtual one.
        ((buttons, 1, vec![0]), vec![0, 0x50, 0, 0x38, 0x01]),
        ((buttons, 1, vec![1]), vec![0, 0x53, 0, 0x3c, 0x31]),
        ((buttons, 1, vec![2]), vec![0, 0xc3, 0, 0x9c, 0x31]),
        ((buttons, 1, vec![3]), vec![0, 0xd7, 0, 0xb4, 0xa0]),
    ];
    s.unit_id = [0xde, 0xad, 0xbe, 0xef];
    s.battery = vec![85, 8, 0, 0];
    (s.dpi, s.dpi_default) = (1000, 1000);
    for v in [200u16, 0xE000 + 50, 8000, 0] {
        s.dpi_list.extend_from_slice(&v.to_be_bytes());
    }
    s
}

fn setup_all() -> (PluginHost, Arc<SimBackend>) {
    let mut keyboard = SimState::basic(
        "MX Keys",
        0,
        &[
            features::BATTERY_STATUS,
            features::NEW_FN_INVERSION,
            features::BACKLIGHT2,
        ],
    );
    keyboard.battery = vec![40, 30, 1];
    keyboard.versions = vec![(features::BACKLIGHT2, 3)];
    keyboard.canned = vec![
        ((features::NEW_FN_INVERSION, 0, vec![]), vec![1, 0]),
        // Enabled, automatic mode (options 0x08), automatic + manual supported, level 2,
        // delays 60 s, 30 s, 300 s (5 s units, little-endian).
        (
            (features::BACKLIGHT2, 0, vec![]),
            vec![1, 0x08, 0x28, 0, 0, 2, 12, 0, 6, 0, 60, 0],
        ),
        ((features::BACKLIGHT2, 2, vec![]), vec![8]),
    ];
    // 8 kHz mouse: the extended report rate feature, 1000 Hz now.
    let mut pro = SimState::basic(
        "G Pro Gaming Mouse",
        3,
        &[features::EXTENDED_REPORT_RATE, features::ONBOARD_PROFILES],
    );
    pro.canned = vec![
        (
            (features::EXTENDED_REPORT_RATE, 1, vec![]),
            vec![0x00, 0x7f],
        ),
        ((features::EXTENDED_REPORT_RATE, 2, vec![]), vec![3]),
    ];
    let backend = Arc::new(SimBackend {
        g502: SimDevice::g502(),
        g910: SimDevice::g910(),
        // A, W, S, D, F1, left Ctrl, G1, logo.
        g915: SimDevice::g915(&[1, 23, 19, 4, 55, 104, 180, 210]),
        unknown: SimDevice::new(pro, ogm_hidpp::WIRED_DEVICE_INDEX),
        receiver: SimReceiver::new(vec![mx_master(), keyboard]),
    });
    let mut host = PluginHost::new();
    host.register(Arc::new(LogitechPlugin::with_backend(backend.clone())))
        .unwrap();
    (host, backend)
}

fn setup() -> (PluginHost, Arc<SimDevice>, Arc<SimDevice>) {
    let (host, backend) = setup_all();
    (host, backend.g502.clone(), backend.g910.clone())
}

async fn open(host: &PluginHost, model: &str) -> Arc<ogm_plugin_host::HostedDevice> {
    let devices = host.discover().await;
    let info = devices
        .iter()
        .find(|d| d.model == model)
        .unwrap_or_else(|| panic!("no {model} in {devices:?}"));
    host.open(&info.id).await.unwrap()
}

/// Devices nobody listed: found by what they are, named by themselves, built from the
/// features they report; behind a receiver each paired device is its own device.
#[tokio::test(flavor = "multi_thread")]
async fn unknown_devices_and_receivers() {
    let (host, backend) = setup_all();
    let devices = host.discover().await;
    let ids: Vec<&str> = devices.iter().map(|d| d.id.as_str()).collect();
    assert_eq!(
        ids,
        [
            "logitech:g-pro-gaming-mouse:0",
            "logitech:g502-proteus-spectrum:0",
            "logitech:g910-orion-spectrum:0",
            "logitech:g915:0",
            "logitech:mx-keys:c548-2",
            "logitech:mx-master-3s:deadbeef",
        ]
    );
    // Scanning again finds the same devices (links stay open).
    assert_eq!(host.discover().await, devices);

    let pro = open(&host, "g-pro-gaming-mouse").await;
    let d = pro.descriptor().await;
    assert_eq!(d.class, DeviceClass::Mouse);
    assert!(d.setting("pointer.report_rate").is_some());
    assert!(d.setting("pointer.dpi").is_none());
    let now = pro.get(&[]).await.unwrap();
    assert_eq!(now["pointer.report_rate"], json!("1000"));
    assert_eq!(now["profiles.mode"], json!("onboard"));
    let mut v = Values::new();
    v.insert("pointer.report_rate".into(), json!("8000"));
    v.insert("profiles.mode".into(), json!("host"));
    assert!(pro.apply(&v).await.unwrap().failed.is_empty());
    {
        let st = backend.unknown.state();
        assert_eq!(st.onboard_mode, 2);
        let set = st
            .log
            .iter()
            .rev()
            .find(|(f, n, _)| (*f, *n) == (features::EXTENDED_REPORT_RATE, 3));
        assert_eq!(set.unwrap().2[0], 6);
    }

    let mx = open(&host, "mx-master-3s").await;
    assert_eq!(mx.info().name, "MX Master 3S");
    let d = mx.descriptor().await;
    assert_eq!(d.class, DeviceClass::Mouse);
    let caps: Vec<&str> = d.capabilities.iter().map(|c| c.id.as_str()).collect();
    assert_eq!(
        caps,
        [
            "ogm.pointer.dpi",
            "ogm.pointer.wheel",
            "ogm.battery",
            "ogm.controls"
        ]
    );
    let state = mx.read_state().await.unwrap();
    assert_eq!(state["battery_level"], json!(85));
    assert_eq!(state["charging"], json!(false));
    // What it has and we do not handle yet is named.
    assert_eq!(state["unsupported_features"], json!("0x6501"));
    assert_eq!(state["host"], json!(1));

    // Wheel settings start from what the mouse has, and keep the other mode bits.
    let now = mx.get(&[]).await.unwrap();
    assert_eq!(now["wheel.smart_shift"], json!(20));
    assert_eq!(now["wheel.high_resolution"], json!(false));
    let mut v = Values::new();
    v.insert("wheel.high_resolution".into(), json!(true));
    v.insert("wheel.smart_shift".into(), json!(50));
    v.insert("wheel.thumb_invert".into(), json!(true));
    v.insert("buttons.button_0053".into(), json!(true));
    assert!(mx.apply(&v).await.unwrap().failed.is_empty());
    let sent = |feature: u16, function: u8| {
        let st = backend.receiver.device(1).state();
        st.log
            .iter()
            .rev()
            .find(|(f, n, _)| *f == feature && *n == function)
            .map(|(_, _, p)| {
                // Short reports carry 3 parameter bytes.
                let mut p = p.clone();
                p.resize(5, 0);
                p
            })
            .unwrap_or_else(|| panic!("{feature:#06x} function {function} not called"))
    };
    assert_eq!(sent(features::HIRES_WHEEL, 2)[0], 0x02);
    assert_eq!(sent(features::SMART_SHIFT, 1)[..2], [0, 0xff]); // 50 = always ratchet
    assert_eq!(sent(features::THUMB_WHEEL, 2)[..2], [0, 1]);
    assert_eq!(sent(features::REPROG_CONTROLS_V4, 3), [0, 0x53, 0x03, 0, 0]);

    // Divertable buttons are controls; the left button and virtual ones are not offered.
    let ids: Vec<&str> = d.controls.iter().map(|c| c.id.as_str()).collect();
    assert_eq!(ids, ["button_0053", "button_00c3"]);
    assert_eq!(
        d.control("button_0053").unwrap().label.to_string(),
        "Back button"
    );
    let mut events = host.subscribe();
    let mouse = backend.receiver.device(1);
    mouse.notify(features::REPROG_CONTROLS_V4, 0, &[0, 0x53]);
    mouse.notify(features::REPROG_CONTROLS_V4, 0, &[]);
    let mut phases = Vec::new();
    while phases.len() < 2 {
        match tokio::time::timeout(Duration::from_secs(3), events.recv()).await {
            Ok(Ok(Event::Input { payload, .. })) => {
                assert_eq!(payload["control"], json!("button_0053"));
                phases.push(payload["phase"].clone());
            }
            Ok(Ok(_)) => {}
            other => panic!("no button event: {other:?}"),
        }
    }
    assert_eq!(phases, [json!("down"), json!("up")]);

    // Switching host: host 2 is index 1 on the wire.
    mx.invoke("switch_host", json!({"host": "2"}))
        .await
        .unwrap();
    assert_eq!(sent(features::CHANGE_HOST, 1)[0], 1);
    assert!(
        mx.invoke("switch_host", json!({"host": "9"}))
            .await
            .is_err()
    );

    // Settings go to the right device behind the receiver.
    let mut v = Values::new();
    v.insert("pointer.dpi".into(), json!(1600));
    assert!(mx.apply(&v).await.unwrap().failed.is_empty());
    assert_eq!(backend.receiver.device(1).state().dpi, 1600);

    // The keyboard reports its battery by itself when it changes.
    let keys = open(&host, "mx-keys").await;
    assert_eq!(keys.descriptor().await.class, DeviceClass::Keyboard);
    assert_eq!(keys.read_state().await.unwrap()["charging"], json!(true));
    assert_eq!(
        keys.get(&[]).await.unwrap()["keyboard.fn_swap"],
        json!(true)
    );
    // Backlight (0x1982): read as reported, written as one request with every field.
    let d = keys.descriptor().await;
    let modes: Vec<String> = match &d.setting("keyboard.backlight").unwrap().kind {
        ogm_plugin_api::schema::Kind::Enum { options } => {
            options.iter().map(|o| o.value.to_string()).collect()
        }
        other => panic!("{other:?}"),
    };
    assert_eq!(modes, ["off", "auto", "manual"]);
    let now = keys.get(&[]).await.unwrap();
    assert_eq!(now["keyboard.backlight"], json!("auto"));
    assert_eq!(now["keyboard.backlight_level"], json!(2));
    assert_eq!(now["keyboard.backlight_hands_in"], json!(30));
    let mut v = Values::new();
    v.insert("keyboard.backlight".into(), json!("manual"));
    v.insert("keyboard.backlight_level".into(), json!(6));
    v.insert("keyboard.backlight_powered".into(), json!(125));
    let report = keys.apply(&v).await.unwrap();
    assert!(report.failed.is_empty(), "{report:?}");
    {
        let st = backend.receiver.device(2).state();
        let (.., p) = st
            .log
            .iter()
            .rev()
            .find(|(f, n, _)| (*f, *n) == (features::BACKLIGHT2, 1))
            .unwrap();
        // Enabled, manual (3 << 3), effect unchanged, level 6, delays 12, 6, 25 units.
        assert_eq!(p[..10], [1, 0x18, 0xff, 6, 12, 0, 6, 0, 25, 0]);
    }
    let mut v = Values::new();
    v.insert("keyboard.backlight".into(), json!("off"));
    assert!(keys.apply(&v).await.unwrap().failed.is_empty());
    {
        let st = backend.receiver.device(2).state();
        let (.., p) = st
            .log
            .iter()
            .rev()
            .find(|(f, n, _)| (*f, *n) == (features::BACKLIGHT2, 1))
            .unwrap();
        // Off keeps the mode; the level is sent only in manual mode.
        assert_eq!(p[..4], [0, 0x08, 0xff, 0]);
    }
    let mut events = host.subscribe();
    backend
        .receiver
        .device(2)
        .notify(features::BATTERY_STATUS, 0, &[35, 30, 0]);
    loop {
        match tokio::time::timeout(Duration::from_secs(3), events.recv()).await {
            Ok(Ok(Event::StateChanged { device, values })) => {
                assert_eq!(device.as_str(), "logitech:mx-keys:c548-2");
                assert_eq!(values["battery_level"], json!(35));
                assert_eq!(values["charging"], json!(false));
                break;
            }
            Ok(Ok(_)) => {}
            other => panic!("no battery event: {other:?}"),
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn g502_mouse() {
    let (host, sim, _) = setup();
    // Opening runs descriptor + capability conformance checks in the host.
    let dev = open(&host, "g502-proteus-spectrum").await;
    let d = dev.descriptor().await;
    assert_eq!(d.class, DeviceClass::Mouse);
    let caps: Vec<&str> = d.capabilities.iter().map(|c| c.id.as_str()).collect();
    assert_eq!(
        caps,
        [
            "ogm.pointer.dpi",
            "ogm.pointer.report_rate",
            "ogm.lighting.zone",
            "ogm.lighting.zone"
        ]
    );
    assert!(d.setting("lighting.logo.mode").is_some());
    assert!(d.setting("lighting.primary.color").is_some());

    let current = dev.get(&["pointer.dpi".into()]).await.unwrap();
    assert_eq!(current["pointer.dpi"], json!(1600));

    let mut v = Values::new();
    v.insert("pointer.dpi".into(), json!(800));
    v.insert("pointer.report_rate".into(), json!("250"));
    v.insert("lighting.logo.mode".into(), json!("breathing"));
    v.insert("lighting.logo.color".into(), json!("#102030"));
    v.insert("lighting.logo.period".into(), json!(3000));
    let report = dev.apply(&v).await.unwrap();
    assert!(report.failed.is_empty(), "{report:?}");
    assert_eq!(report.applied.len(), 5);
    {
        let st = sim.state();
        assert_eq!(st.dpi, 800);
        assert_eq!(st.rate_ms, 4);
        let (index, params, persist) = st.zones[1].current;
        assert_eq!(st.zones[1].effects[index as usize], 0x0A);
        assert_eq!(params[..5], [0x10, 0x20, 0x30, 0x0B, 0xB8]);
        assert!(persist);
    }

    // Invalid DPI step is rejected by the host before reaching the device.
    let mut bad = Values::new();
    bad.insert("pointer.dpi".into(), json!(825));
    assert!(dev.apply(&bad).await.is_err());

    let state = dev.read_state().await.unwrap();
    assert_eq!(state["onboard_mode"], json!("onboard"));
}

#[tokio::test(flavor = "multi_thread")]
async fn g910_keyboard() {
    let (host, _, sim) = setup();
    let mut events = host.subscribe();
    let dev = open(&host, "g910-orion-spectrum").await;
    let d = dev.descriptor().await;
    assert_eq!(d.class, DeviceClass::Keyboard);
    assert!(d.setting("lighting.keys.mode").is_some());
    assert!(d.setting("lighting.per_key.colors").is_some());
    assert!(d.layout("keyboard").unwrap().keys.len() > 100);

    let mut v = Values::new();
    v.insert("lighting.keys.mode".into(), json!("static"));
    v.insert("lighting.keys.color".into(), json!("#0000ff"));
    v.insert(
        "lighting.per_key.colors".into(),
        json!({"w": "#ff0000", "a": "#ff0000", "s": "#ff0000", "d": "#ff0000", "g1": "#00ff00", "logo": "#ffffff"}),
    );
    v.insert("controls.gkeys_software".into(), json!(true));
    let report = dev.apply(&v).await.unwrap();
    assert!(report.failed.is_empty(), "{report:?}");
    {
        let st = sim.state();
        assert_eq!(st.zones[0].current.1[..3], [0, 0, 255]);
        assert_eq!(st.per_key[&(0x01, 0x1a)], [255, 0, 0]); // W
        assert_eq!(st.per_key[&(0x04, 0x01)], [0, 255, 0]); // G1
        assert_eq!(st.per_key[&(0x10, 0x01)], [255, 255, 255]); // logo
        assert_eq!(st.commits, 1);
        assert!(st.gkeys_software);
    }

    // The ISO-only keys are there until the shape is known, and are written by HID usage.
    assert_eq!(
        dev.get(&["lighting.per_key.physical_layout".into()])
            .await
            .unwrap()["lighting.per_key.physical_layout"],
        json!("auto")
    );
    let has = |d: &ogm_plugin_api::DeviceDescriptor, id: &str| {
        d.layout("keyboard")
            .unwrap()
            .keys
            .iter()
            .any(|k| k.id == id)
    };
    assert!(has(&d, "intl_backslash") && has(&d, "non_us_hash") && has(&d, "backslash"));
    let mut v = Values::new();
    v.insert(
        "lighting.per_key.colors".into(),
        json!({"intl_backslash": "#010203", "non_us_hash": "#040506"}),
    );
    assert!(dev.apply(&v).await.unwrap().failed.is_empty());
    assert_eq!(sim.state().per_key[&(0x01, 0x64)], [1, 2, 3]);
    assert_eq!(sim.state().per_key[&(0x01, 0x32)], [4, 5, 6]);
    // Choosing a shape changes the keys offered, and clients are told.
    for (shape, iso_key, ansi_key) in [("iso", true, false), ("ansi", false, true)] {
        let mut v = Values::new();
        v.insert("lighting.per_key.physical_layout".into(), json!(shape));
        assert!(dev.apply(&v).await.unwrap().failed.is_empty());
        // What the core does on `DescriptorChanged`.
        dev.refresh_descriptor().await.unwrap();
        let d = dev.descriptor().await;
        assert_eq!(has(&d, "intl_backslash"), iso_key, "{shape}");
        assert_eq!(has(&d, "backslash"), ansi_key, "{shape}");
    }
    loop {
        match tokio::time::timeout(Duration::from_secs(3), events.recv()).await {
            Ok(Ok(Event::DescriptorChanged { .. })) => break,
            Ok(Ok(_)) => {}
            other => panic!("no descriptor change: {other:?}"),
        }
    }

    // The diagnostics dump lists every feature the device has.
    let dump = dev
        .invoke("diagnostics", serde_json::Value::Null)
        .await
        .unwrap();
    assert_eq!(dump["protocol"], json!("4.2"));
    assert_eq!(dump["name"], json!("G910 Orion Spectrum"));
    let listed: Vec<&str> = dump["features"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["id"].as_str().unwrap())
        .collect();
    assert!(
        listed.contains(&"0x8080") && listed.contains(&"0x8010"),
        "{listed:?}"
    );
    assert!(
        dump["probes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p["feature"] == "0x8070")
    );

    // G-keys are controls with a press part; those with per-key lighting also a light.
    let g1 = d.control("g1").unwrap();
    assert_eq!(g1.layout.as_deref(), Some("macro_keys"));
    assert!(g1.has(PartKind::Press));
    assert_eq!(g1.light_caps(), Some(&LightCaps::Rgb));
    assert!(d.control("m1").unwrap().light_caps().is_none());
    assert!(d.capabilities.iter().any(|c| c.id == "ogm.controls"));
    assert!(
        d.capabilities
            .iter()
            .any(|c| c.id == "ogm.lighting.per_key")
    );

    // G3 down, then up.
    sim.notify(features::GKEYS, 0, &[0b100, 0]);
    sim.notify(features::GKEYS, 0, &[0, 0]);
    let mut seen = Vec::new();
    while seen.len() < 2 {
        match tokio::time::timeout(Duration::from_secs(3), events.recv()).await {
            Ok(Ok(Event::Input { event, payload, .. })) => seen.push((event, payload)),
            Ok(Ok(_)) => {}
            other => panic!("no key event: {other:?}"),
        }
    }
    let press = |phase: &str| {
        (
            "control".to_string(),
            json!({"control": "g3", "part": "press", "gesture": "press", "phase": phase}),
        )
    };
    assert_eq!(seen, [press("down"), press("up")]);
}

#[tokio::test(flavor = "multi_thread")]
async fn g910_key_lights() {
    let (host, _, sim) = setup();
    let dev = open(&host, "g910-orion-spectrum").await;
    const G1: (u8, u8) = (0x04, 0x01);
    const G2: (u8, u8) = (0x04, 0x02);
    let light = |control: &str, args: serde_json::Value| {
        let dev = dev.clone();
        let mut args = args;
        args["control"] = json!(control);
        async move { dev.invoke("control.light", args).await }
    };
    let key = |k: (u8, u8)| sim.state().per_key.get(&k).copied();

    let mut v = Values::new();
    v.insert(
        "lighting.per_key.colors".into(),
        json!({"g1": "#00ff00", "w": "#ff0000"}),
    );
    assert!(dev.apply(&v).await.unwrap().failed.is_empty());
    assert_eq!(key(G1), Some([0, 255, 0]));

    // Lit over the configured colour.
    light("g1", json!({"color": "#ff8000"})).await.unwrap();
    assert_eq!(key(G1), Some([255, 128, 0]));
    // Not saved, and it stays on top when the settings are applied again.
    assert!(
        !dev.get(&[])
            .await
            .unwrap()
            .values()
            .any(|v| v.to_string().contains("ff8000"))
    );
    let mut v = Values::new();
    v.insert(
        "lighting.per_key.colors".into(),
        json!({"g1": "#0000ff", "w": "#ff0000"}),
    );
    assert!(dev.apply(&v).await.unwrap().failed.is_empty());
    assert_eq!(key(G1), Some([255, 128, 0]));
    // A new keys effect rewrites the frame; the light is written again after it.
    let commits = sim.state().commits;
    let mut v = Values::new();
    v.insert("lighting.keys.mode".into(), json!("static"));
    v.insert("lighting.keys.color".into(), json!("#ffffff"));
    assert!(dev.apply(&v).await.unwrap().failed.is_empty());
    assert_eq!(sim.state().commits, commits + 1);
    assert_eq!(key(G1), Some([255, 128, 0]));

    // A level lights an rgb light white.
    light("g2", json!({"level": 1})).await.unwrap();
    assert_eq!(key(G2), Some([255, 255, 255]));

    // Released: back to the configured colour.
    light("g1", json!({})).await.unwrap();
    assert_eq!(key(G1), Some([0, 0, 255]));
    // G2 has no configured colour: the frame is rewritten (effect, configured colours) and
    // what is still lit stays.
    light("g1", json!({"color": "#123456"})).await.unwrap();
    light("g2", json!({})).await.unwrap();
    assert_eq!(key(G1), Some([0x12, 0x34, 0x56]));
    assert_eq!(key((0x01, 0x1a)), Some([255, 0, 0])); // W

    // M-keys have no light; unknown controls and bad colours fail.
    assert!(light("m1", json!({"color": "#ffffff"})).await.is_err());
    assert!(light("nope", json!({"color": "#ffffff"})).await.is_err());
    assert!(light("g1", json!({"color": "red"})).await.is_err());
}

/// RGB effects (0x8071) and per-key lighting v2 (0x8081): the same settings as 0x8070 /
/// 0x8080 keyboards, other bytes on the wire.
#[tokio::test(flavor = "multi_thread")]
async fn g915_keyboard() {
    let (host, backend) = setup_all();
    let sim = backend.g915.clone();
    // Opening runs descriptor + capability conformance checks in the host.
    let dev = open(&host, "g915").await;
    let d = dev.descriptor().await;
    assert_eq!(d.class, DeviceClass::Keyboard);
    let caps: Vec<&str> = d.capabilities.iter().map(|c| c.id.as_str()).collect();
    assert_eq!(
        caps,
        [
            "ogm.lighting.zone",
            "ogm.lighting.zone",
            "ogm.lighting.per_key"
        ]
    );
    assert!(d.setting("lighting.keys.period").is_some());
    assert!(d.setting("lighting.logo.color").is_some());
    assert!(d.setting("lighting.host_control").is_some());
    // Only the keys the device reports are offered.
    let mut offered: Vec<&str> = d
        .layout("keyboard")
        .unwrap()
        .keys
        .iter()
        .map(|k| k.id.as_str())
        .collect();
    offered.sort_unstable();
    assert_eq!(
        offered,
        ["a", "d", "f1", "g1", "left_ctrl", "logo", "s", "w"]
    );
    let state = dev.read_state().await.unwrap();
    assert_eq!(state["unsupported_features"], json!(""));

    let mut v = Values::new();
    v.insert("lighting.host_control".into(), json!(true));
    v.insert("lighting.keys.mode".into(), json!("cycle"));
    v.insert("lighting.keys.period".into(), json!(3000));
    v.insert("lighting.keys.brightness".into(), json!(50));
    v.insert("lighting.logo.mode".into(), json!("static"));
    v.insert("lighting.logo.color".into(), json!("#102030"));
    v.insert(
        "lighting.per_key.colors".into(),
        json!({"w": "#ff0000", "a": "#00ff00", "logo": "#0000ff", "g1": "#010101"}),
    );
    let report = dev.apply(&v).await.unwrap();
    assert!(report.failed.is_empty(), "{report:?}");
    let sent = |feature: u16, function: u8| -> Vec<Vec<u8>> {
        sim.state()
            .log
            .iter()
            .filter(|(f, n, _)| (*f, *n) == (feature, function))
            .map(|(.., p)| p.clone())
            .collect()
    };
    let control = sent(features::RGB_EFFECTS, 5);
    assert_eq!(control.last().unwrap()[..3], [0x01, 0x03, 0x04]);
    let effects = sent(features::RGB_EFFECTS, 1);
    // Keys zone 0: cycle is effect index 2; period 3000 ms at 5–6, intensity 50 at 7.
    assert!(
        effects
            .iter()
            .any(|p| p[..13] == [0, 2, 0, 0, 0, 0, 0, 0x0b, 0xb8, 50, 0, 0, 0x01])
    );
    // Logo zone 1: static is effect index 1.
    assert!(
        effects
            .iter()
            .any(|p| p[..13] == [1, 1, 0x10, 0x20, 0x30, 0, 0, 0, 0, 0, 0, 0, 0x01])
    );
    // Keys by 0x8081 id, sorted, four per request.
    let keys = sent(features::PER_KEY_LIGHTING_V2, 1);
    assert_eq!(
        keys[0],
        [1, 0, 255, 0, 23, 255, 0, 0, 180, 1, 1, 1, 210, 0, 0, 255]
    );
    assert_eq!(keys.len(), 1);
    assert_eq!(sent(features::PER_KEY_LIGHTING_V2, 7).len(), 1);
}
