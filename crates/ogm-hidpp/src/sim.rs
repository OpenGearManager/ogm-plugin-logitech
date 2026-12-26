// SPDX-License-Identifier: MIT
//! Simulated HID++ 2.0 devices for tests (feature `sim`).
//!
//! Implements the features in [`crate::features`] with plausible behaviour. Not a
//! replacement for hardware testing: it encodes our *understanding* of the protocol.

use std::collections::{BTreeMap, VecDeque};
use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::Duration;

use crate::features::*;
use crate::report::be16;
use crate::{Report, Transport, report_len};

#[derive(Debug, Clone)]
pub struct SimZone {
    pub location: u16,
    pub effects: Vec<u16>,
    /// `(effect index, params, persist)` of the last `set_zone_effect`.
    pub current: (u8, [u8; 10], bool),
}

/// `(feature, function, first parameter bytes)` of a canned reply.
pub type Canned = (u16, u8, Vec<u8>);

#[derive(Debug, Clone)]
pub struct SimState {
    pub name: String,
    /// Feature ids; position = feature index (0 must be ROOT).
    pub features: Vec<u16>,
    pub dpi: u16,
    pub dpi_default: u16,
    /// Raw 0x2201 list bytes (big-endian, 0-terminated).
    pub dpi_list: Vec<u8>,
    pub rate_bits: u8,
    pub rate_ms: u8,
    pub zones: Vec<SimZone>,
    /// `(group, code) -> rgb` set but maybe not committed.
    pub per_key: BTreeMap<(u8, u8), [u8; 3]>,
    pub commits: u32,
    pub gkeys_software: bool,
    pub mkey_leds: u8,
    pub mr_led: bool,
    pub onboard_mode: u8,
    /// Device type (0x0005 function 2).
    pub kind: u8,
    /// Unit id (0x0003), all zero = none.
    pub unit_id: [u8; 4],
    /// Raw status of the battery feature the device has (0x1000, 0x1001 or 0x1004).
    pub battery: Vec<u8>,
    /// Replies of features the simulation has no model of: the first entry whose feature and
    /// function match and whose bytes the parameters start with answers. A request without
    /// an entry is answered with nothing (a setter), and logged.
    pub canned: Vec<(Canned, Vec<u8>)>,
    /// Feature versions (root function 0); 0 when not listed.
    pub versions: Vec<(u16, u8)>,
    /// Every request: `(feature id, function, params)`.
    pub log: Vec<(u16, u8, Vec<u8>)>,
}

/// Reports on their way to the host, shared by the devices behind one receiver.
#[derive(Default)]
struct Inbox {
    queue: Mutex<VecDeque<Vec<u8>>>,
    ready: Condvar,
    unplugged: AtomicBool,
}

impl Inbox {
    fn push(&self, raw: Vec<u8>) {
        self.queue
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push_back(raw);
        self.ready.notify_all();
    }

    fn read(&self, buf: &mut [u8], timeout: Duration) -> io::Result<usize> {
        let gone = || io::Error::new(io::ErrorKind::NotConnected, "unplugged");
        let mut queue = self.queue.lock().unwrap_or_else(|e| e.into_inner());
        if queue.is_empty() && !self.unplugged.load(Ordering::SeqCst) {
            queue = self
                .ready
                .wait_timeout(queue, timeout)
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
        if self.unplugged.load(Ordering::SeqCst) {
            return Err(gone());
        }
        match queue.pop_front() {
            Some(raw) => {
                let n = raw.len().min(buf.len());
                buf[..n].copy_from_slice(&raw[..n]);
                Ok(n)
            }
            None => Ok(0),
        }
    }
}

pub struct SimDevice {
    state: Mutex<SimState>,
    device_index: u8,
    inbox: Arc<Inbox>,
}

/// A receiver with paired devices at device indexes 1.. It answers for itself (index
/// `0xFF`) like a HID++ 1.0 device, and for empty slots with "unknown device".
pub struct SimReceiver {
    devices: Vec<Arc<SimDevice>>,
    inbox: Arc<Inbox>,
}

impl SimReceiver {
    /// Pair devices, in slot order (index 1, 2, ...).
    pub fn new(states: Vec<SimState>) -> Arc<SimReceiver> {
        let inbox = Arc::new(Inbox::default());
        let devices = states
            .into_iter()
            .enumerate()
            .map(|(i, state)| {
                Arc::new(SimDevice {
                    state: Mutex::new(state),
                    device_index: i as u8 + 1,
                    inbox: inbox.clone(),
                })
            })
            .collect();
        Arc::new(SimReceiver { devices, inbox })
    }

    /// The device in slot `index` (1-based).
    pub fn device(&self, index: u8) -> &Arc<SimDevice> {
        &self.devices[usize::from(index) - 1]
    }

    pub fn transport(self: &Arc<Self>) -> Box<dyn Transport> {
        Box::new(ReceiverTransport(self.clone()))
    }
}

struct ReceiverTransport(Arc<SimReceiver>);

impl Transport for ReceiverTransport {
    fn write(&self, report: &[u8]) -> io::Result<()> {
        let Some(r) = Report::decode(report) else {
            return Ok(());
        };
        match self
            .0
            .devices
            .iter()
            .find(|d| d.device_index == r.device_index)
        {
            Some(d) => d.respond(r),
            // HID++ 1.0 error: invalid sub id (the receiver itself) or unknown device.
            None => {
                let code = if r.device_index == crate::WIRED_DEVICE_INDEX {
                    0x01
                } else {
                    0x08
                };
                self.0.inbox.push(vec![
                    crate::REPORT_SHORT,
                    r.device_index,
                    crate::ERROR_HIDPP10,
                    r.sub_id,
                    r.address,
                    code,
                    0,
                ]);
            }
        }
        Ok(())
    }

    fn read(&self, buf: &mut [u8], timeout: Duration) -> io::Result<usize> {
        self.0.inbox.read(buf, timeout)
    }
}

impl SimState {
    /// A device with only the features every HID++ 2.0 device has, to build others from.
    pub fn basic(name: &str, kind: u8, extra_features: &[u16]) -> SimState {
        let mut features = vec![ROOT, FEATURE_SET, DEVICE_FW_VERSION, DEVICE_NAME];
        features.extend_from_slice(extra_features);
        SimState {
            name: name.into(),
            features,
            dpi: 0,
            dpi_default: 0,
            dpi_list: vec![],
            rate_bits: 0,
            rate_ms: 1,
            zones: vec![],
            per_key: BTreeMap::new(),
            commits: 0,
            gkeys_software: false,
            mkey_leds: 0,
            mr_led: false,
            onboard_mode: 1,
            kind,
            unit_id: [0; 4],
            battery: vec![],
            canned: vec![],
            versions: vec![],
            log: vec![],
        }
    }
}

impl SimDevice {
    pub fn new(state: SimState, device_index: u8) -> Arc<SimDevice> {
        Arc::new(SimDevice {
            state: Mutex::new(state),
            device_index,
            inbox: Arc::new(Inbox::default()),
        })
    }

    /// G502 Proteus Spectrum-like mouse: DPI 200–12000 step 50, report rate, 2 LED zones,
    /// onboard profiles.
    pub fn g502() -> Arc<SimDevice> {
        let mut dpi_list = Vec::new();
        for v in [200u16, 0xE000 + 50, 12000, 0] {
            dpi_list.extend_from_slice(&v.to_be_bytes());
        }
        SimDevice::new(
            SimState {
                name: "G502 Proteus Spectrum".into(),
                features: vec![
                    ROOT,
                    FEATURE_SET,
                    DEVICE_NAME,
                    ADJUSTABLE_DPI,
                    REPORT_RATE,
                    COLOR_LED_EFFECTS,
                    ONBOARD_PROFILES,
                ],
                dpi: 1600,
                dpi_default: 1600,
                dpi_list,
                rate_bits: 0b1000_1011, // 1, 2, 4, 8 ms
                rate_ms: 1,
                zones: vec![
                    SimZone {
                        location: 1,
                        effects: vec![0x00, 0x01, 0x03, 0x0A],
                        current: (1, [0; 10], false),
                    },
                    SimZone {
                        location: 2,
                        effects: vec![0x00, 0x01, 0x03, 0x0A],
                        current: (1, [0; 10], false),
                    },
                ],
                per_key: BTreeMap::new(),
                commits: 0,
                gkeys_software: false,
                mkey_leds: 0,
                mr_led: false,
                onboard_mode: 1,
                kind: 3,
                unit_id: [0; 4],
                battery: vec![],
                canned: vec![],
                versions: vec![],
                log: vec![],
            },
            crate::WIRED_DEVICE_INDEX,
        )
    }

    /// G910 Orion Spectrum-like keyboard: 2 LED zones (keys, logo) with the g810-led effect
    /// order, per-key lighting, G/M/MR keys.
    pub fn g910() -> Arc<SimDevice> {
        SimDevice::new(
            SimState {
                name: "G910 Orion Spectrum".into(),
                features: vec![
                    ROOT,
                    FEATURE_SET,
                    DEVICE_NAME,
                    GKEYS,
                    MKEYS,
                    MR,
                    COLOR_LED_EFFECTS,
                    PER_KEY_LIGHTING,
                ],
                dpi: 0,
                dpi_default: 0,
                dpi_list: vec![],
                rate_bits: 0,
                rate_ms: 1,
                zones: vec![
                    SimZone {
                        location: 1,
                        effects: vec![0x00, 0x01, 0x02, 0x03, 0x04],
                        current: (1, [0; 10], false),
                    },
                    SimZone {
                        location: 2,
                        effects: vec![0x00, 0x01, 0x02, 0x03],
                        current: (1, [0; 10], false),
                    },
                ],
                per_key: BTreeMap::new(),
                commits: 0,
                gkeys_software: false,
                mkey_leds: 0,
                mr_led: false,
                onboard_mode: 1,
                kind: 0,
                unit_id: [0; 4],
                battery: vec![],
                canned: vec![],
                versions: vec![],
                log: vec![],
            },
            crate::WIRED_DEVICE_INDEX,
        )
    }

    /// G915-like keyboard: RGB effects (0x8071) with a keys and a logo zone, per-key
    /// lighting v2 (0x8081). Canned replies only: writes are checked in the request log.
    /// `keys` are the 0x8081 key ids the bitmap reports.
    pub fn g915(keys: &[u8]) -> Arc<SimDevice> {
        let mut s = SimState::basic("G915", 0, &[RGB_EFFECTS, PER_KEY_LIGHTING_V2]);
        let zones: [(u16, &[u16]); 2] = [(1, &[0x00, 0x01, 0x03, 0x0A]), (2, &[0x00, 0x01, 0x0A])];
        s.canned.push((
            (RGB_EFFECTS, 0, vec![0xff, 0xff, 0]),
            vec![0xff, 0xff, 2, 0, 0, 0, 0],
        ));
        for (z, (location, effects)) in zones.iter().enumerate() {
            let z = z as u8;
            let [h, l] = location.to_be_bytes();
            s.canned.push((
                (RGB_EFFECTS, 0, vec![z, 0xff, 0]),
                vec![z, 0xff, h, l, effects.len() as u8, 0],
            ));
            for (i, id) in effects.iter().enumerate() {
                let [h, l] = id.to_be_bytes();
                s.canned.push((
                    (RGB_EFFECTS, 0, vec![z, i as u8, 0]),
                    vec![z, i as u8, h, l, 0, 0, 0, 0],
                ));
            }
        }
        let mut bitmap = [0u8; 42];
        for k in keys {
            bitmap[usize::from(*k) / 8] |= 1 << (k % 8);
        }
        for (page, bytes) in bitmap.chunks(14).enumerate() {
            let mut reply = vec![0, page as u8];
            reply.extend_from_slice(bytes);
            s.canned
                .push(((PER_KEY_LIGHTING_V2, 0, vec![0, page as u8]), reply));
        }
        SimDevice::new(s, crate::WIRED_DEVICE_INDEX)
    }

    pub fn state(&self) -> MutexGuard<'_, SimState> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn transport(self: &Arc<Self>) -> Box<dyn Transport> {
        Box::new(SimTransport(self.clone()))
    }

    /// Feature index of a feature id in this simulation.
    pub fn index_of(&self, feature: u16) -> Option<u8> {
        self.state()
            .features
            .iter()
            .position(|f| *f == feature)
            .map(|i| i as u8)
    }

    /// Queue a device-initiated report (software id 0), e.g. a G-key event.
    pub fn notify(&self, feature: u16, function: u8, params: &[u8]) {
        let index = self.index_of(feature).expect("feature present");
        let r = Report::request(
            crate::REPORT_LONG,
            self.device_index,
            index,
            function,
            0,
            params,
        );
        self.push(r.encode());
    }

    pub fn unplug(&self) {
        self.inbox.unplugged.store(true, Ordering::SeqCst);
        self.inbox.ready.notify_all();
    }

    fn push(&self, raw: Vec<u8>) {
        self.inbox.push(raw);
    }

    fn respond(&self, req: Report) {
        let result = {
            let mut st = self.state();
            let feature = st.features.get(req.sub_id as usize).copied();
            match feature {
                None => Err(0x06),
                Some(f) => {
                    st.log.push((f, req.function(), req.params.clone()));
                    handle(&mut st, f, req.function(), &req.params)
                }
            }
        };
        let raw = match result {
            Ok(mut params) => {
                // Like real HID++ 2.0 devices: short requests get long responses.
                let report_id = req.report_id.max(crate::REPORT_LONG);
                let len = report_len(report_id).unwrap_or(20) - 4;
                params.resize(len.max(params.len()), 0);
                let mut r = req.clone();
                r.report_id = report_id;
                r.params = params;
                r.encode()
            }
            Err(code) => {
                let mut v = vec![
                    crate::REPORT_LONG,
                    req.device_index,
                    crate::ERROR_HIDPP20,
                    req.sub_id,
                    req.address,
                    code,
                ];
                v.resize(20, 0);
                v
            }
        };
        self.push(raw);
    }
}

/// Features answered from [`SimState::canned`].
const CANNED: [u16; 12] = [
    EXTENDED_REPORT_RATE,
    FN_INVERSION,
    NEW_FN_INVERSION,
    CHANGE_HOST,
    REPROG_CONTROLS_V4,
    SMART_SHIFT,
    SMART_SHIFT_ENHANCED,
    HIRES_WHEEL,
    THUMB_WHEEL,
    RGB_EFFECTS,
    PER_KEY_LIGHTING_V2,
    BACKLIGHT2,
];

fn handle(st: &mut SimState, feature: u16, function: u8, p: &[u8]) -> Result<Vec<u8>, u8> {
    let arg = |i: usize| p.get(i).copied().unwrap_or(0);
    if CANNED.contains(&feature) {
        return Ok(st
            .canned
            .iter()
            .find(|((f, n, prefix), _)| *f == feature && *n == function && p.starts_with(prefix))
            .map(|(_, reply)| reply.clone())
            .unwrap_or_default());
    }
    Ok(match (feature, function) {
        (ROOT, 0) => {
            let want = be16(p, 0);
            let idx = st.features.iter().position(|f| *f == want).unwrap_or(0) as u8;
            let version = st
                .versions
                .iter()
                .find(|(f, _)| *f == want)
                .map_or(0, |v| v.1);
            vec![idx, 0, version]
        }
        (ROOT, 1) => vec![4, 2, arg(2)],
        (FEATURE_SET, 0) => vec![(st.features.len() - 1) as u8],
        (FEATURE_SET, 1) => {
            let f = *st.features.get(arg(0) as usize).ok_or(0x02u8)?;
            f.to_be_bytes().to_vec()
        }
        (DEVICE_FW_VERSION, 0) => {
            let mut v = vec![1];
            v.extend_from_slice(&st.unit_id);
            v.extend_from_slice(&[0; 9]);
            v
        }
        (DEVICE_NAME, 2) => vec![st.kind],
        (BATTERY_STATUS | BATTERY_VOLTAGE, 0) | (UNIFIED_BATTERY, 1) => st.battery.clone(),
        (UNIFIED_BATTERY, 0) => vec![0x0f, 0x02],
        (DEVICE_NAME, 0) => vec![st.name.len() as u8],
        (DEVICE_NAME, 1) => st
            .name
            .as_bytes()
            .iter()
            .skip(arg(0) as usize)
            .take(16)
            .copied()
            .collect(),
        (ADJUSTABLE_DPI, 0) => vec![1],
        (ADJUSTABLE_DPI, 1) => {
            let mut v = vec![0];
            v.extend_from_slice(&st.dpi_list);
            v
        }
        (ADJUSTABLE_DPI, 2) => {
            let mut v = vec![0];
            v.extend_from_slice(&st.dpi.to_be_bytes());
            v.extend_from_slice(&st.dpi_default.to_be_bytes());
            v
        }
        (ADJUSTABLE_DPI, 3) => {
            let dpi = be16(p, 1);
            if !(200..=12000).contains(&dpi) {
                return Err(0x02);
            }
            st.dpi = dpi;
            p[..3].to_vec()
        }
        (REPORT_RATE, 0) => vec![st.rate_bits],
        (REPORT_RATE, 1) => vec![st.rate_ms],
        (REPORT_RATE, 2) => {
            let ms = arg(0);
            if ms == 0 || ms > 8 || st.rate_bits & (1 << (ms - 1)) == 0 {
                return Err(0x02);
            }
            st.rate_ms = ms;
            vec![]
        }
        (COLOR_LED_EFFECTS, 0) => vec![st.zones.len() as u8, 0, 0, 0, 0],
        (COLOR_LED_EFFECTS, 1) => {
            let z = st.zones.get(arg(0) as usize).ok_or(0x02u8)?;
            let [h, l] = z.location.to_be_bytes();
            vec![arg(0), h, l, z.effects.len() as u8, 0x03]
        }
        (COLOR_LED_EFFECTS, 2) => {
            let z = st.zones.get(arg(0) as usize).ok_or(0x02u8)?;
            let id = *z.effects.get(arg(1) as usize).ok_or(0x02u8)?;
            let [h, l] = id.to_be_bytes();
            vec![arg(0), arg(1), h, l, 0, 0, 0, 0]
        }
        (COLOR_LED_EFFECTS, 3) => {
            let z = st.zones.get_mut(arg(0) as usize).ok_or(0x02u8)?;
            if arg(1) as usize >= z.effects.len() {
                return Err(0x02);
            }
            let mut params = [0u8; 10];
            params.copy_from_slice(&p[2..12]);
            z.current = (arg(1), params, arg(12) != 0);
            vec![]
        }
        (PER_KEY_LIGHTING, 3) => {
            let group = arg(1);
            for quad in p[4..].chunks_exact(4) {
                if quad[0] != 0 {
                    st.per_key
                        .insert((group, quad[0]), [quad[1], quad[2], quad[3]]);
                }
            }
            vec![]
        }
        (PER_KEY_LIGHTING, 5) => {
            st.commits += 1;
            vec![]
        }
        (GKEYS, 2) => {
            st.gkeys_software = arg(0) != 0;
            vec![]
        }
        (MKEYS, 1) => {
            st.mkey_leds = arg(0);
            vec![]
        }
        (MR, 0) => {
            st.mr_led = arg(0) != 0;
            vec![]
        }
        (ONBOARD_PROFILES, 1) => {
            st.onboard_mode = arg(0);
            vec![]
        }
        (ONBOARD_PROFILES, 2) => vec![st.onboard_mode],
        (ONBOARD_PROFILES, 4) => vec![0, 1],
        _ => return Err(0x07),
    })
}

struct SimTransport(Arc<SimDevice>);

impl Transport for SimTransport {
    fn write(&self, report: &[u8]) -> io::Result<()> {
        if self.0.inbox.unplugged.load(Ordering::SeqCst) {
            return Err(io::Error::new(io::ErrorKind::NotConnected, "unplugged"));
        }
        if let Some(r) = Report::decode(report) {
            self.0.respond(r);
        }
        Ok(())
    }

    fn read(&self, buf: &mut [u8], timeout: Duration) -> io::Result<usize> {
        self.0.inbox.read(buf, timeout)
    }
}
