// SPDX-License-Identifier: MIT
//! HID++ 2.0 features. Function numbers and layouts follow libratbag `src/hidpp20.c` (MIT)
//! unless noted; G910-specific facts come from g810-led and are marked "unverified" until
//! tested on hardware.

use crate::report::be16;
use crate::{Device, Error};

pub const ROOT: u16 = 0x0000;
pub const FEATURE_SET: u16 = 0x0001;
pub const DEVICE_FW_VERSION: u16 = 0x0003;
pub const DEVICE_NAME: u16 = 0x0005;
pub const BATTERY_STATUS: u16 = 0x1000;
pub const BATTERY_VOLTAGE: u16 = 0x1001;
pub const UNIFIED_BATTERY: u16 = 0x1004;
pub const CHANGE_HOST: u16 = 0x1814;
pub const REPROG_CONTROLS_V4: u16 = 0x1b04;
pub const SMART_SHIFT: u16 = 0x2110;
pub const SMART_SHIFT_ENHANCED: u16 = 0x2111;
pub const HIRES_WHEEL: u16 = 0x2121;
pub const THUMB_WHEEL: u16 = 0x2150;
pub const ADJUSTABLE_DPI: u16 = 0x2201;
pub const GKEYS: u16 = 0x8010;
pub const MKEYS: u16 = 0x8020;
pub const MR: u16 = 0x8030;
pub const FN_INVERSION: u16 = 0x40a0;
pub const NEW_FN_INVERSION: u16 = 0x40a2;
pub const REPORT_RATE: u16 = 0x8060;
pub const EXTENDED_REPORT_RATE: u16 = 0x8061;
pub const COLOR_LED_EFFECTS: u16 = 0x8070;
pub const RGB_EFFECTS: u16 = 0x8071;
pub const PER_KEY_LIGHTING: u16 = 0x8080;
pub const PER_KEY_LIGHTING_V2: u16 = 0x8081;
pub const BACKLIGHT2: u16 = 0x1982;
pub const ONBOARD_PROFILES: u16 = 0x8100;

/// Root (0x0000) function 1: `(major, minor)`. HID++ 1.0 devices answer with error 0x01.
pub fn protocol_version(dev: &Device) -> Result<(u8, u8), Error> {
    match dev.request(0, 1, &[0, 0, 0x5A]) {
        Ok(p) => Ok((p[0], p[1])),
        Err(Error::Device { code: 0x01 }) => Ok((1, 0)),
        Err(e) => Err(e),
    }
}

/// Version of a feature, `None` if the device does not have it. Root function 0 answers
/// index, type flags, version (libratbag `hidpp_root_get_feature`).
pub fn feature_version(dev: &Device, feature: u16) -> Result<Option<u8>, Error> {
    let [hi, lo] = feature.to_be_bytes();
    match dev.request(0, 0, &[hi, lo]) {
        Ok(p) if p.first().is_some_and(|i| *i != 0) => Ok(Some(p.get(2).copied().unwrap_or(0))),
        Ok(_) | Err(Error::Device { .. }) => Ok(None),
        Err(e) => Err(e),
    }
}

/// Feature set (0x0001): every `(feature id, index)` the device has, root excluded.
pub fn list_features(dev: &Device) -> Result<Vec<(u16, u8)>, Error> {
    let count = dev.call(FEATURE_SET, 0, &[])?[0];
    (1..=count)
        .map(|i| Ok((be16(&dev.call(FEATURE_SET, 1, &[i])?, 0), i)))
        .collect()
}

/// Device name (0x0005).
pub fn device_name(dev: &Device) -> Result<String, Error> {
    let len = dev.call(DEVICE_NAME, 0, &[])?[0] as usize;
    let mut name = Vec::with_capacity(len);
    while name.len() < len {
        let chunk = dev.call(DEVICE_NAME, 1, &[name.len() as u8])?;
        let take = (len - name.len()).min(chunk.len());
        if take == 0 {
            break;
        }
        name.extend_from_slice(&chunk[..take]);
    }
    let end = name.iter().position(|b| *b == 0).unwrap_or(name.len());
    Ok(String::from_utf8_lossy(&name[..end]).trim().to_owned())
}

/// Device type (0x0005 function 2), as the device names itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceKind {
    Keyboard,
    Numpad,
    Mouse,
    Trackpad,
    Trackball,
    Headset,
    /// Remote control, presenter, receiver, webcam, wheel, ...: the raw type.
    Other(u8),
}

/// Device type (0x0005). Type numbers follow Solaar's `DEVICE_KIND` (facts only).
pub fn device_kind(dev: &Device) -> Result<DeviceKind, Error> {
    Ok(match dev.call(DEVICE_NAME, 2, &[])?[0] {
        0 => DeviceKind::Keyboard,
        2 => DeviceKind::Numpad,
        3 => DeviceKind::Mouse,
        4 => DeviceKind::Trackpad,
        5 => DeviceKind::Trackball,
        8 => DeviceKind::Headset,
        other => DeviceKind::Other(other),
    })
}

/// Identity from device information (0x0003 function 0).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceIds {
    /// Unique per unit, the same over every transport; `None` when all zero.
    pub unit_id: Option<[u8; 4]>,
    /// Model id: the product ids over the transports the model supports (6 bytes).
    pub model_id: [u8; 6],
}

pub fn device_ids(dev: &Device) -> Result<DeviceIds, Error> {
    let p = dev.call(DEVICE_FW_VERSION, 0, &[])?;
    let field = |from: usize, len: usize| p.get(from..from + len).unwrap_or(&[]).to_vec();
    let unit: [u8; 4] = field(1, 4).try_into().unwrap_or([0; 4]);
    Ok(DeviceIds {
        unit_id: (unit != [0; 4]).then_some(unit),
        model_id: field(7, 6).try_into().unwrap_or([0; 6]),
    })
}

/// Battery, from whichever of the three battery features the device has.
pub mod battery {
    use super::*;

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct Battery {
        /// 0..=100. An estimate when the device only reports coarse levels or a voltage.
        pub percent: u8,
        pub charging: bool,
        /// Only from 0x1001.
        pub millivolts: Option<u16>,
    }

    /// The battery feature a device has, best first.
    pub fn feature(dev: &Device) -> Result<Option<u16>, Error> {
        for f in [UNIFIED_BATTERY, BATTERY_STATUS, BATTERY_VOLTAGE] {
            if dev.has_feature(f)? {
                return Ok(Some(f));
            }
        }
        Ok(None)
    }

    /// Read the battery through `feature` (one of the three battery features).
    pub fn read(dev: &Device, feature: u16) -> Result<Battery, Error> {
        let function = u8::from(feature == UNIFIED_BATTERY);
        Ok(parse(feature, &dev.call(feature, function, &[])?))
    }

    /// Parse a status reply or a battery notification (both have the same layout).
    pub fn parse(feature: u16, p: &[u8]) -> Battery {
        let at = |i: usize| p.get(i).copied().unwrap_or(0);
        match feature {
            // level %, next level %, status: 1 recharging, 2 almost full, 4 slow recharge.
            BATTERY_STATUS => Battery {
                percent: at(0).min(100),
                charging: matches!(at(2), 1 | 2 | 4),
                millivolts: None,
            },
            // state of charge %, level bits (8 full, 4 good, 2 low, 1 critical), charging
            // status (1 charging, 2 slow charging). Devices without a state of charge
            // report 0 %: estimate from the level.
            UNIFIED_BATTERY => Battery {
                percent: match (at(0), at(1)) {
                    (0, l) if l & 8 != 0 => 90,
                    (0, l) if l & 4 != 0 => 50,
                    (0, l) if l & 2 != 0 => 20,
                    (0, l) if l & 1 != 0 => 5,
                    (soc, _) => soc.min(100),
                },
                charging: matches!(at(2), 1 | 2),
                millivolts: None,
            },
            // millivolts (2), flags: bit 7 = on external power.
            _ => {
                let mv = be16(p, 0);
                Battery {
                    percent: percent_from_millivolts(mv),
                    charging: at(2) & 0x80 != 0,
                    millivolts: Some(mv),
                }
            }
        }
    }

    /// Discharge curve of the single-cell Li-ion batteries in Logitech's wireless devices
    /// (values as used by Solaar; facts only), interpolated.
    pub fn percent_from_millivolts(mv: u16) -> u8 {
        const CURVE: [(u16, u8); 13] = [
            (4186, 100),
            (4067, 90),
            (3989, 80),
            (3922, 70),
            (3859, 60),
            (3811, 50),
            (3778, 40),
            (3751, 30),
            (3717, 20),
            (3671, 10),
            (3646, 5),
            (3579, 2),
            (3500, 0),
        ];
        if mv >= CURVE[0].0 {
            return 100;
        }
        for pair in CURVE.windows(2) {
            let ((hi_mv, hi), (lo_mv, lo)) = (pair[0], pair[1]);
            if mv >= lo_mv {
                let span = u32::from(hi_mv - lo_mv);
                let part = u32::from(mv - lo_mv) * u32::from(hi - lo);
                return lo + (part / span) as u8;
            }
        }
        0
    }
}

/// Wheels: hi-res wheel (0x2121), SmartShift (0x2110 / 0x2111), thumb wheel (0x2150).
/// Facts from Solaar and the kernel's `hid-logitech-hidpp.c`; unverified on hardware.
pub mod wheel {
    use super::*;

    pub const MODE_DIVERTED: u8 = 0x01;
    pub const MODE_HIRES: u8 = 0x02;
    pub const MODE_INVERT: u8 = 0x04;
    /// SmartShift threshold meaning "never spin free".
    pub const ALWAYS_RATCHET: u8 = 0xff;
    /// Highest threshold offered; it is sent as [`ALWAYS_RATCHET`].
    pub const SMART_SHIFT_MAX: u8 = 50;

    /// 0x2121 capabilities: whether the wheel can be inverted.
    pub fn can_invert(dev: &Device) -> Result<bool, Error> {
        Ok(dev.call(HIRES_WHEEL, 0, &[])?.get(1).copied().unwrap_or(0) & 0x08 != 0)
    }

    /// 0x2121 mode byte (`MODE_*` bits).
    pub fn mode(dev: &Device) -> Result<u8, Error> {
        Ok(dev.call(HIRES_WHEEL, 1, &[])?[0])
    }

    pub fn set_mode(dev: &Device, mode: u8) -> Result<(), Error> {
        dev.call(HIRES_WHEEL, 2, &[mode]).map(|_| ())
    }

    /// The SmartShift feature a device has and the number of its "get" function (the
    /// enhanced one has a capabilities function first).
    pub fn smart_shift_feature(dev: &Device) -> Result<Option<(u16, u8)>, Error> {
        Ok(if dev.has_feature(SMART_SHIFT_ENHANCED)? {
            Some((SMART_SHIFT_ENHANCED, 1))
        } else if dev.has_feature(SMART_SHIFT)? {
            Some((SMART_SHIFT, 0))
        } else {
            None
        })
    }

    /// The scroll speed (1..=50) at which the ratchet lets go; 50 = never.
    pub fn smart_shift(dev: &Device, (feature, get): (u16, u8)) -> Result<u8, Error> {
        let p = dev.call(feature, get, &[])?;
        Ok(p.get(1).copied().unwrap_or(0).clamp(1, SMART_SHIFT_MAX))
    }

    /// Mode byte 0 = keep the wheel mode (free spin / ratchet) as it is.
    pub fn set_smart_shift(
        dev: &Device,
        (feature, get): (u16, u8),
        threshold: u8,
    ) -> Result<(), Error> {
        let t = if threshold >= SMART_SHIFT_MAX {
            ALWAYS_RATCHET
        } else {
            threshold.max(1)
        };
        dev.call(feature, get + 1, &[0, t]).map(|_| ())
    }

    /// 0x2150 reporting: `(diverted, inverted)`.
    pub fn thumb(dev: &Device) -> Result<(bool, bool), Error> {
        let p = dev.call(THUMB_WHEEL, 1, &[])?;
        Ok((p[0] & 1 != 0, p.get(1).copied().unwrap_or(0) & 1 != 0))
    }

    pub fn set_thumb(dev: &Device, diverted: bool, inverted: bool) -> Result<(), Error> {
        dev.call(THUMB_WHEEL, 2, &[u8::from(diverted), u8::from(inverted)])
            .map(|_| ())
    }
}

/// Reprogrammable controls v4 (0x1b04): buttons and keys that can be sent to the host
/// software ("diverted") instead of doing what they normally do. Facts from Solaar.
pub mod controls {
    use super::*;

    pub const FLAG_MOUSE: u16 = 0x01;
    pub const FLAG_DIVERTABLE: u16 = 0x20;
    pub const FLAG_VIRTUAL: u16 = 0x80;

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct ControlInfo {
        /// Control id: what the control is (`0x0053` = back button).
        pub cid: u16,
        /// Task id: what it does by default.
        pub task: u16,
        pub flags: u16,
    }

    pub fn list(dev: &Device) -> Result<Vec<ControlInfo>, Error> {
        let count = dev.call(REPROG_CONTROLS_V4, 0, &[])?[0];
        (0..count)
            .map(|i| {
                let p = dev.call(REPROG_CONTROLS_V4, 1, &[i])?;
                let at = |n: usize| u16::from(p.get(n).copied().unwrap_or(0));
                Ok(ControlInfo {
                    cid: be16(&p, 0),
                    task: be16(&p, 2),
                    flags: at(4) | at(8) << 8,
                })
            })
            .collect()
    }

    /// Divert a control to us (until the device restarts) or give it back.
    pub fn set_diverted(dev: &Device, cid: u16, diverted: bool) -> Result<(), Error> {
        let [hi, lo] = cid.to_be_bytes();
        // bit 0 = diverted, bit 1 = "change it"; remap control id 0 = keep.
        dev.call(
            REPROG_CONTROLS_V4,
            3,
            &[hi, lo, 0x02 | u8::from(diverted), 0, 0],
        )
        .map(|_| ())
    }

    /// The control ids held down, from a diverted-buttons notification (event 0).
    pub fn pressed(params: &[u8]) -> Vec<u16> {
        (0..4)
            .map(|i| be16(params, i * 2))
            .filter(|cid| *cid != 0)
            .collect()
    }

    /// Names of common controls (Solaar's `special_keys`, facts only; from memory for all
    /// but back and forward, so unverified).
    pub fn name(cid: u16) -> Option<&'static str> {
        Some(match cid {
            0x0050 => "Left button",
            0x0051 => "Right button",
            0x0052 => "Middle button",
            0x0053 => "Back button",
            0x0056 => "Forward button",
            0x00c3 => "Gesture button",
            0x00c4 => "Wheel mode button",
            0x00fd => "DPI button",
            _ => return None,
        })
    }
}

/// Change host (0x1814): which of the paired computers the device talks to.
pub mod host {
    use super::*;

    /// `(number of hosts, current host)`, hosts counted from 0.
    pub fn info(dev: &Device) -> Result<(u8, u8), Error> {
        let p = dev.call(CHANGE_HOST, 0, &[])?;
        Ok((p[0], p.get(1).copied().unwrap_or(0)))
    }

    /// The device leaves for the other host and does not answer.
    pub fn set(dev: &Device, host: u8) -> Result<(), Error> {
        dev.call_no_reply(CHANGE_HOST, 1, &[host])
    }
}

/// Adjustable DPI (0x2201).
pub mod dpi {
    use super::*;

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub enum DpiList {
        Range { min: u16, max: u16, step: u16 },
        List(Vec<u16>),
    }

    impl DpiList {
        pub fn min(&self) -> u16 {
            match self {
                DpiList::Range { min, .. } => *min,
                DpiList::List(l) => l.iter().copied().min().unwrap_or(0),
            }
        }

        pub fn max(&self) -> u16 {
            match self {
                DpiList::Range { max, .. } => *max,
                DpiList::List(l) => l.iter().copied().max().unwrap_or(0),
            }
        }
    }

    pub fn sensor_count(dev: &Device) -> Result<u8, Error> {
        Ok(dev.call(ADJUSTABLE_DPI, 0, &[])?[0])
    }

    /// Values are big-endian u16 up to a 0 terminator; a value `> 0xE000` is a step size
    /// (`0xE000 + step`) between the surrounding min and max.
    pub fn parse_list(b: &[u8]) -> DpiList {
        let mut values = Vec::new();
        let mut step = None;
        for pair in b.chunks_exact(2) {
            let v = u16::from_be_bytes([pair[0], pair[1]]);
            if v == 0 {
                break;
            }
            if v > 0xE000 {
                step = Some(v - 0xE000);
            } else {
                values.push(v);
            }
        }
        match step {
            Some(step) => DpiList::Range {
                min: values.iter().copied().min().unwrap_or(0),
                max: values.iter().copied().max().unwrap_or(0),
                step,
            },
            None => DpiList::List(values),
        }
    }

    pub fn list(dev: &Device, sensor: u8) -> Result<DpiList, Error> {
        let p = dev.call(ADJUSTABLE_DPI, 1, &[sensor])?;
        Ok(parse_list(&p[1..]))
    }

    /// `(current, default)`; default is 0 when the device does not report one.
    pub fn get(dev: &Device, sensor: u8) -> Result<(u16, u16), Error> {
        let p = dev.call(ADJUSTABLE_DPI, 2, &[sensor])?;
        Ok((be16(&p, 1), be16(&p, 3)))
    }

    pub fn set(dev: &Device, sensor: u8, value: u16) -> Result<(), Error> {
        let [hi, lo] = value.to_be_bytes();
        dev.call(ADJUSTABLE_DPI, 3, &[sensor, hi, lo]).map(|_| ())
    }
}

/// Adjustable report rate (0x8060). Rates are in milliseconds between reports.
pub mod report_rate {
    use super::*;

    /// Supported intervals in ms (bit n of the bitmap = n+1 ms).
    pub fn list(dev: &Device) -> Result<Vec<u8>, Error> {
        let bits = dev.call(REPORT_RATE, 0, &[])?[0];
        Ok((0..8)
            .filter(|i| bits & (1 << i) != 0)
            .map(|i| i + 1)
            .collect())
    }

    pub fn get(dev: &Device) -> Result<u8, Error> {
        Ok(dev.call(REPORT_RATE, 1, &[])?[0])
    }

    pub fn set(dev: &Device, ms: u8) -> Result<(), Error> {
        dev.call(REPORT_RATE, 2, &[ms]).map(|_| ())
    }

    pub fn ms_to_hz(ms: u8) -> u32 {
        1000 / u32::from(ms.max(1))
    }

    /// Rates of the extended feature (0x8061) by index: 125 Hz to 8 kHz (Solaar, facts).
    pub const EXTENDED_HZ: [u32; 7] = [125, 250, 500, 1000, 2000, 4000, 8000];

    /// Supported rates in Hz (0x8061).
    pub fn extended_list(dev: &Device) -> Result<Vec<u32>, Error> {
        let bits = be16(&dev.call(EXTENDED_REPORT_RATE, 1, &[])?, 0);
        Ok(EXTENDED_HZ
            .iter()
            .enumerate()
            .filter(|(i, _)| bits & (1 << i) != 0)
            .map(|(_, hz)| *hz)
            .collect())
    }

    /// Current rate in Hz (0x8061).
    pub fn extended_get(dev: &Device) -> Result<u32, Error> {
        let index = usize::from(dev.call(EXTENDED_REPORT_RATE, 2, &[])?[0]);
        EXTENDED_HZ
            .get(index)
            .copied()
            .ok_or_else(|| Error::Protocol(format!("report rate index {index}")))
    }

    pub fn extended_set(dev: &Device, hz: u32) -> Result<(), Error> {
        let index = EXTENDED_HZ
            .iter()
            .position(|h| *h == hz)
            .ok_or_else(|| Error::Protocol(format!("no report rate of {hz} Hz")))?;
        dev.call(EXTENDED_REPORT_RATE, 3, &[index as u8])
            .map(|_| ())
    }
}

/// Fn inversion (0x40a0, 0x40a2): whether the F-keys do F1–F12 without Fn held.
pub mod fn_swap {
    use super::*;

    pub fn feature(dev: &Device) -> Result<Option<u16>, Error> {
        for f in [NEW_FN_INVERSION, FN_INVERSION] {
            if dev.has_feature(f)? {
                return Ok(Some(f));
            }
        }
        Ok(None)
    }

    pub fn get(dev: &Device, feature: u16) -> Result<bool, Error> {
        Ok(dev.call(feature, 0, &[])?[0] & 1 != 0)
    }

    pub fn set(dev: &Device, feature: u16, inverted: bool) -> Result<(), Error> {
        dev.call(feature, 1, &[u8::from(inverted)]).map(|_| ())
    }
}

/// Color LED effects (0x8070), used by G502 zones and G910 keyboard/logo effects.
pub mod led {
    use super::*;

    pub const EFFECT_DISABLED: u16 = 0x00;
    pub const EFFECT_STATIC: u16 = 0x01;
    pub const EFFECT_PULSE: u16 = 0x02;
    pub const EFFECT_CYCLE: u16 = 0x03;
    pub const EFFECT_WAVE: u16 = 0x04;
    pub const EFFECT_BREATHING: u16 = 0x0A;
    pub const EFFECT_RIPPLE: u16 = 0x0B;

    /// Zone locations (libratbag `hidpp20_color_led_location`).
    pub fn location_name(location: u16) -> &'static str {
        match location {
            1 => "Primary",
            2 => "Logo",
            3 => "Left",
            4 => "Right",
            5 => "Combined",
            6..=11 => "Primary",
            _ => "Zone",
        }
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct Info {
        pub zone_count: u8,
        pub ext_caps: u16,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct ZoneInfo {
        pub index: u8,
        pub location: u16,
        pub num_effects: u8,
        pub persistency_caps: u8,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct EffectInfo {
        /// Position in the zone's effect list; this is what `set_zone_effect` takes.
        pub index: u8,
        pub effect_id: u16,
        pub caps: u16,
        pub period: u16,
    }

    pub fn info(dev: &Device) -> Result<Info, Error> {
        let p = dev.call(COLOR_LED_EFFECTS, 0, &[])?;
        Ok(Info {
            zone_count: p[0],
            ext_caps: be16(&p, 3),
        })
    }

    pub fn zone_info(dev: &Device, zone: u8) -> Result<ZoneInfo, Error> {
        let p = dev.call(COLOR_LED_EFFECTS, 1, &[zone])?;
        Ok(ZoneInfo {
            index: zone,
            location: be16(&p, 1),
            num_effects: p[3],
            persistency_caps: p[4],
        })
    }

    pub fn effect_info(dev: &Device, zone: u8, index: u8) -> Result<EffectInfo, Error> {
        let p = dev.call(COLOR_LED_EFFECTS, 2, &[zone, index])?;
        Ok(EffectInfo {
            index,
            effect_id: be16(&p, 2),
            caps: be16(&p, 4),
            period: be16(&p, 6),
        })
    }

    /// All effects a zone supports.
    pub fn zone_effects(dev: &Device, zone: &ZoneInfo) -> Result<Vec<EffectInfo>, Error> {
        (0..zone.num_effects)
            .map(|i| effect_info(dev, zone.index, i))
            .collect()
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Effect {
        Off,
        Static {
            rgb: [u8; 3],
        },
        /// Breathing variant of older devices (G910 effect list): color + period at offset 3.
        Pulse {
            rgb: [u8; 3],
            period_ms: u16,
        },
        Breathing {
            rgb: [u8; 3],
            period_ms: u16,
            brightness: u8,
        },
        Cycle {
            period_ms: u16,
            brightness: u8,
        },
    }

    /// Intensity byte: 1..=99 percent, 0 = 100 %.
    fn intensity(brightness: u8) -> u8 {
        if brightness >= 100 { 0 } else { brightness }
    }

    impl Effect {
        pub fn effect_id(&self) -> u16 {
            match self {
                Effect::Off => EFFECT_DISABLED,
                Effect::Static { .. } => EFFECT_STATIC,
                Effect::Pulse { .. } => EFFECT_PULSE,
                Effect::Breathing { .. } => EFFECT_BREATHING,
                Effect::Cycle { .. } => EFFECT_CYCLE,
            }
        }

        /// The 10 effect parameter bytes.
        pub fn params(&self) -> [u8; 10] {
            let mut p = [0u8; 10];
            match *self {
                Effect::Off => {}
                Effect::Static { rgb } => p[..3].copy_from_slice(&rgb),
                Effect::Pulse { rgb, period_ms } => {
                    p[..3].copy_from_slice(&rgb);
                    p[3..5].copy_from_slice(&period_ms.to_be_bytes());
                }
                Effect::Breathing {
                    rgb,
                    period_ms,
                    brightness,
                } => {
                    p[..3].copy_from_slice(&rgb);
                    p[3..5].copy_from_slice(&period_ms.to_be_bytes());
                    p[6] = intensity(brightness);
                }
                Effect::Cycle {
                    period_ms,
                    brightness,
                } => {
                    p[5..7].copy_from_slice(&period_ms.to_be_bytes());
                    p[7] = intensity(brightness);
                }
            }
            p
        }
    }

    /// Set a zone's effect. `effect_index` is the position in the zone's effect list
    /// (see [`zone_effects`]), not the effect id. `persist` stores it on the device.
    pub fn set_zone_effect(
        dev: &Device,
        zone: u8,
        effect_index: u8,
        params: [u8; 10],
        persist: bool,
    ) -> Result<(), Error> {
        let mut p = vec![zone, effect_index];
        p.extend_from_slice(&params);
        p.push(u8::from(persist));
        dev.call(COLOR_LED_EFFECTS, 3, &p).map(|_| ())
    }
}

/// Per-key lighting (0x8080), G910-era keyboards. Unverified (facts from g810-led).
pub mod per_key {
    use super::*;
    use crate::{REPORT_LONG, REPORT_VERY_LONG};

    /// Key groups; codes inside `KEYS` are USB HID keyboard usages.
    pub const GROUP_KEYS: u8 = 0x01;
    pub const GROUP_GKEYS: u8 = 0x04;
    pub const GROUP_LOGO: u8 = 0x10;

    /// Set colors of keys of one group, then call [`commit`].
    pub fn set_keys(dev: &Device, group: u8, keys: &[(u8, [u8; 3])]) -> Result<(), Error> {
        let (report, per_packet, count_byte) = match group {
            GROUP_LOGO => (REPORT_LONG, 3, 0x02),
            GROUP_GKEYS => (REPORT_VERY_LONG, 14, 0x09),
            _ => (REPORT_VERY_LONG, 14, 0x0e),
        };
        for chunk in keys.chunks(per_packet) {
            let mut p = vec![0x00, group, 0x00, count_byte];
            for (code, rgb) in chunk {
                p.push(*code);
                p.extend_from_slice(rgb);
            }
            dev.call_report(report, PER_KEY_LIGHTING, 3, &p)?;
        }
        Ok(())
    }

    /// Make previously set key colors visible.
    pub fn commit(dev: &Device) -> Result<(), Error> {
        dev.call_report(REPORT_LONG, PER_KEY_LIGHTING, 5, &[])
            .map(|_| ())
    }
}

/// RGB effects (0x8071), the successor of 0x8070 (G915/G815-era devices). Unverified on
/// hardware. Function numbers from libratbag `hidpp20.c`; reply layouts, the set request
/// and software control from Solaar (`hidpp20.py`, `settings_templates.py`, `rgb_power.py`;
/// facts only). Effect ids and the 10 parameter bytes are those of 0x8070 ([`led::Effect`]).
pub mod rgb {
    pub use super::led::{EffectInfo, ZoneInfo};
    use super::*;

    /// "All" in the first two info parameters; the third is the type of info (0 = general).
    const ALL: u8 = 0xff;

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct Info {
        pub zone_count: u8,
        pub caps: u16,
    }

    /// Function 0 with `(ff, ff, 0)`: byte 2 zone count, bytes 5–6 capabilities.
    pub fn info(dev: &Device) -> Result<Info, Error> {
        let p = dev.call(RGB_EFFECTS, 0, &[ALL, ALL, 0])?;
        Ok(Info {
            zone_count: p.get(2).copied().unwrap_or(0),
            caps: be16(&p, 5),
        })
    }

    /// Function 0 with `(zone, ff, 0)`: location at 2–3, effect count at 4, persistency at 5.
    pub fn zone_info(dev: &Device, zone: u8) -> Result<ZoneInfo, Error> {
        let p = dev.call(RGB_EFFECTS, 0, &[zone, ALL, 0])?;
        let at = |i: usize| p.get(i).copied().unwrap_or(0);
        Ok(ZoneInfo {
            index: zone,
            location: be16(&p, 2),
            num_effects: at(4),
            persistency_caps: at(5),
        })
    }

    /// Function 0 with `(zone, effect index, 0)`: id at 2–3, caps 4–5, period 6–7.
    pub fn effect_info(dev: &Device, zone: u8, index: u8) -> Result<EffectInfo, Error> {
        let p = dev.call(RGB_EFFECTS, 0, &[zone, index, 0])?;
        Ok(EffectInfo {
            index,
            effect_id: be16(&p, 2),
            caps: be16(&p, 4),
            period: be16(&p, 6),
        })
    }

    pub fn zone_effects(dev: &Device, zone: &ZoneInfo) -> Result<Vec<EffectInfo>, Error> {
        (0..zone.num_effects)
            .map(|i| effect_info(dev, zone.index, i))
            .collect()
    }

    /// Function 1 parameters: zone, effect index (not id), 10 effect bytes, then 0x01 as
    /// both Solaar and OpenRGB send it (its meaning is not confirmed).
    pub fn zone_effect_request(zone: u8, effect_index: u8, params: [u8; 10]) -> Vec<u8> {
        let mut p = vec![zone, effect_index];
        p.extend_from_slice(&params);
        p.push(0x01);
        p
    }

    pub fn set_zone_effect(
        dev: &Device,
        zone: u8,
        effect_index: u8,
        params: [u8; 10],
    ) -> Result<(), Error> {
        dev.call(
            RGB_EFFECTS,
            1,
            &zone_effect_request(zone, effect_index, params),
        )
        .map(|_| ())
    }

    /// Software control (function 5): sub-function 1 = set, then mode and flags. Solaar
    /// takes control with mode 3, flags 0x04 and gives it back with mode 0, flags 0.
    pub const SW_TAKE: [u8; 3] = [0x01, 0x03, 0x04];
    pub const SW_RELEASE: [u8; 3] = [0x01, 0x00, 0x00];

    /// Whether the host has the lighting: byte 1 of the function 5 reply (Solaar reads it
    /// as the mode, 3 = host).
    pub fn software_control(dev: &Device) -> Result<bool, Error> {
        Ok(dev.call(RGB_EFFECTS, 5, &[])?.get(1).copied().unwrap_or(0) != 0)
    }

    pub fn set_software_control(dev: &Device, on: bool) -> Result<(), Error> {
        dev.call(RGB_EFFECTS, 5, if on { &SW_TAKE } else { &SW_RELEASE })
            .map(|_| ())
    }
}

/// Per-key lighting v2 (0x8081), G915/G815-era keyboards. Unverified on hardware. Facts
/// from Solaar's `PerKeyLighting` (`settings_templates.py`); the function numbers agree with
/// OpenRGB's G915 controller. Keys are numbered by the device's own key ids (see the
/// plugin's key table), not HID usages.
pub mod per_key_v2 {
    use super::*;

    /// Pages of the key bitmap (function 0 with `(0, page)`).
    pub const BITMAP_PAGES: u8 = 3;
    /// Keys per "set keys" request: id + rgb each, 16 bytes.
    pub const KEYS_PER_REQUEST: usize = 4;

    /// The key ids a device has: bit `i` of the bitmap (bytes 2.. of each page reply,
    /// pages appended) is key `i`; ids 1..=254.
    pub fn parse_bitmap(pages: &[Vec<u8>]) -> Vec<u8> {
        let bits: Vec<u8> = pages
            .iter()
            .flat_map(|p| p.get(2..).unwrap_or(&[]).iter().copied())
            .collect();
        (1..=254u8)
            .filter(|i| {
                bits.get(usize::from(*i) / 8)
                    .is_some_and(|b| b >> (i % 8) & 1 != 0)
            })
            .collect()
    }

    pub fn keys(dev: &Device) -> Result<Vec<u8>, Error> {
        let pages = (0..BITMAP_PAGES)
            .map(|page| dev.call(PER_KEY_LIGHTING_V2, 0, &[0, page]))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(parse_bitmap(&pages))
    }

    /// Function 1 requests: up to four `(id, r, g, b)` each.
    pub fn set_keys_requests(keys: &[(u8, [u8; 3])]) -> Vec<Vec<u8>> {
        keys.chunks(KEYS_PER_REQUEST)
            .map(|chunk| {
                chunk
                    .iter()
                    .flat_map(|(id, rgb)| [*id, rgb[0], rgb[1], rgb[2]])
                    .collect()
            })
            .collect()
    }

    /// Set key colours; they show after [`frame_end`].
    pub fn set_keys(dev: &Device, keys: &[(u8, [u8; 3])]) -> Result<(), Error> {
        for p in set_keys_requests(keys) {
            dev.call(PER_KEY_LIGHTING_V2, 1, &p)?;
        }
        Ok(())
    }

    /// Function 7 ("frame end"): make the colours set so far visible.
    pub fn frame_end(dev: &Device) -> Result<(), Error> {
        dev.call(PER_KEY_LIGHTING_V2, 7, &[0]).map(|_| ())
    }
}

/// Keyboard backlight (0x1982 "backlight 2"), e.g. MX Keys. Unverified on hardware. Facts
/// from Solaar (`hidpp20.py` `Backlight`, `settings_templates.py` `Backlight2*`).
pub mod backlight {
    use super::*;

    /// Bits of `supported`: the device has these modes.
    pub const SUPPORTS_AUTO: u8 = 0x08;
    pub const SUPPORTS_TEMPORARY: u8 = 0x10;
    pub const SUPPORTS_MANUAL: u8 = 0x20;
    /// Modes (`options` bits 3–4). Only these two are offered by Solaar.
    pub const MODE_AUTO: u8 = 1;
    pub const MODE_MANUAL: u8 = 3;
    /// Durations are counted in units of this many seconds.
    pub const DURATION_UNIT_S: u16 = 5;

    /// Function 0 reply, little-endian.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct Backlight {
        pub enabled: bool,
        pub options: u8,
        pub supported: u8,
        pub effects: u16,
        pub level: u8,
        /// Delays until the light fades (hands out, hands in, on power), in 5 s units.
        pub hands_out: u16,
        pub hands_in: u16,
        pub powered: u16,
    }

    fn le16(p: &[u8], at: usize) -> u16 {
        u16::from_le_bytes([
            p.get(at).copied().unwrap_or(0),
            p.get(at + 1).copied().unwrap_or(0),
        ])
    }

    impl Backlight {
        pub fn parse(p: &[u8]) -> Backlight {
            let at = |i: usize| p.get(i).copied().unwrap_or(0);
            Backlight {
                enabled: at(0) != 0,
                options: at(1),
                supported: at(2),
                effects: le16(p, 3),
                level: at(5),
                hands_out: le16(p, 6),
                hands_in: le16(p, 8),
                powered: le16(p, 10),
            }
        }

        pub fn mode(&self) -> u8 {
            (self.options >> 3) & 0x03
        }

        /// Keeps the low three option bits, as Solaar does.
        pub fn set_mode(&mut self, mode: u8) {
            self.options = (self.options & 0x07) | ((mode & 0x03) << 3);
        }

        /// Function 1 parameters: enabled, options, effect 0xff (no change), level (only in
        /// manual mode, else 0), the three durations.
        pub fn encode(&self) -> [u8; 10] {
            let level = if self.mode() == MODE_MANUAL {
                self.level
            } else {
                0
            };
            let [o0, o1] = self.hands_out.to_le_bytes();
            let [i0, i1] = self.hands_in.to_le_bytes();
            let [p0, p1] = self.powered.to_le_bytes();
            [
                u8::from(self.enabled),
                self.options,
                0xff,
                level,
                o0,
                o1,
                i0,
                i1,
                p0,
                p1,
            ]
        }
    }

    pub fn get(dev: &Device) -> Result<Backlight, Error> {
        Ok(Backlight::parse(&dev.call(BACKLIGHT2, 0, &[])?))
    }

    pub fn set(dev: &Device, b: &Backlight) -> Result<(), Error> {
        dev.call(BACKLIGHT2, 1, &b.encode()).map(|_| ())
    }

    /// Number of levels (function 2 byte 0); levels are 0..count. Solaar asks only from
    /// feature version 3 on.
    pub fn level_count(dev: &Device) -> Result<u8, Error> {
        Ok(dev.call(BACKLIGHT2, 2, &[])?[0])
    }
}

/// G-keys (0x8010), M-keys (0x8020), MR key (0x8030). Unverified (facts from g810-led).
pub mod macro_keys {
    use super::*;

    /// With software control on, G-keys send events instead of their default keys (F1–F9).
    pub fn set_gkeys_software_control(dev: &Device, enabled: bool) -> Result<(), Error> {
        dev.call(GKEYS, 2, &[u8::from(enabled)]).map(|_| ())
    }

    /// M1–M3 LEDs, bit 0 = M1.
    pub fn set_mkey_leds(dev: &Device, mask: u8) -> Result<(), Error> {
        dev.call(MKEYS, 1, &[mask & 0x07]).map(|_| ())
    }

    pub fn set_mr_led(dev: &Device, on: bool) -> Result<(), Error> {
        dev.call(MR, 0, &[u8::from(on)]).map(|_| ())
    }

    /// Bitmask of pressed keys from a G/M/MR key notification (bit 0 = first key).
    pub fn pressed_mask(params: &[u8]) -> u16 {
        u16::from_le_bytes([
            params.first().copied().unwrap_or(0),
            params.get(1).copied().unwrap_or(0),
        ])
    }
}

/// Onboard profiles (0x8100), read-only for now.
pub mod onboard {
    use super::*;

    pub const MODE_ONBOARD: u8 = 0x01;
    pub const MODE_HOST: u8 = 0x02;

    pub fn mode(dev: &Device) -> Result<u8, Error> {
        Ok(dev.call(ONBOARD_PROFILES, 2, &[])?[0])
    }

    /// [`MODE_ONBOARD`] or [`MODE_HOST`] (libratbag `hidpp20_onboard_profiles_set_onboard_mode`).
    pub fn set_mode(dev: &Device, mode: u8) -> Result<(), Error> {
        dev.call(ONBOARD_PROFILES, 1, &[mode]).map(|_| ())
    }

    /// Active profile number (1-based on most devices).
    pub fn current_profile(dev: &Device) -> Result<u8, Error> {
        Ok(dev.call(ONBOARD_PROFILES, 4, &[])?[1])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dpi_list_parsing() {
        // 200, step 50, 12000
        let b = [0x00, 0xC8, 0xE0, 0x32, 0x2E, 0xE0, 0x00, 0x00, 0xFF, 0xFF];
        assert_eq!(
            dpi::parse_list(&b),
            dpi::DpiList::Range {
                min: 200,
                max: 12000,
                step: 50
            }
        );
        let b = [0x01, 0x90, 0x03, 0x20, 0x00, 0x00];
        assert_eq!(dpi::parse_list(&b), dpi::DpiList::List(vec![400, 800]));
    }

    #[test]
    fn led_params() {
        use led::Effect;
        assert_eq!(
            Effect::Static { rgb: [1, 2, 3] }.params()[..4],
            [1, 2, 3, 0]
        );
        let b = Effect::Breathing {
            rgb: [9, 8, 7],
            period_ms: 0x1388,
            brightness: 100,
        }
        .params();
        assert_eq!(b[..7], [9, 8, 7, 0x13, 0x88, 0, 0]);
        let c = Effect::Cycle {
            period_ms: 0x1388,
            brightness: 50,
        }
        .params();
        assert_eq!(c[5..8], [0x13, 0x88, 50]);
    }

    #[test]
    fn battery_parsing() {
        use battery::{Battery, parse, percent_from_millivolts};
        assert_eq!(
            parse(BATTERY_STATUS, &[70, 60, 1]),
            Battery {
                percent: 70,
                charging: true,
                millivolts: None
            }
        );
        assert!(!parse(BATTERY_STATUS, &[70, 60, 0]).charging);
        assert_eq!(parse(UNIFIED_BATTERY, &[85, 8, 0, 0]).percent, 85);
        // No state of charge: estimated from the level bits.
        assert_eq!(parse(UNIFIED_BATTERY, &[0, 4, 2, 1]).percent, 50);
        assert!(parse(UNIFIED_BATTERY, &[0, 4, 2, 1]).charging);
        let v = parse(BATTERY_VOLTAGE, &[0x0f, 0x52, 0x80]);
        assert_eq!(v.millivolts, Some(3922));
        assert_eq!((v.percent, v.charging), (70, true));
        assert_eq!(percent_from_millivolts(5000), 100);
        assert_eq!(percent_from_millivolts(3000), 0);
        assert_eq!(percent_from_millivolts(3955), 74);
    }

    #[test]
    fn rgb_effect_request() {
        let p = rgb::zone_effect_request(1, 2, led::Effect::Static { rgb: [9, 8, 7] }.params());
        assert_eq!(p, [1, 2, 9, 8, 7, 0, 0, 0, 0, 0, 0, 0, 0x01]);
    }

    #[test]
    fn per_key_v2_bitmap_and_requests() {
        // Page 0: bits 1 and 9 (bytes 2.. are the bitmap); page 1 starts at id 112.
        let page0 = vec![0, 0, 0b10, 0b10];
        let mut page1 = vec![0, 0];
        page1.extend([0u8; 14]);
        page1[2] = 0b1;
        let mut page0_full = page0.clone();
        page0_full.resize(16, 0);
        assert_eq!(per_key_v2::parse_bitmap(&[page0_full, page1]), [1, 9, 112]);
        let keys: Vec<(u8, [u8; 3])> = (1..=5).map(|i| (i, [i, 0, 0xff])).collect();
        let reqs = per_key_v2::set_keys_requests(&keys);
        assert_eq!(reqs.len(), 2);
        assert_eq!(reqs[0][..8], [1, 1, 0, 0xff, 2, 2, 0, 0xff]);
        assert_eq!(reqs[0].len(), 16);
        assert_eq!(reqs[1], [5, 5, 0, 0xff]);
    }

    #[test]
    fn backlight_encoding() {
        use backlight::{Backlight, MODE_AUTO, MODE_MANUAL};
        // Solaar's MX Keys S example write: 00 0d ff 00 0b00 0b00 3c00.
        let mut b = Backlight::parse(&[0, 0x0d, 0x38, 0, 0, 4, 0x0b, 0, 0x0b, 0, 0x3c, 0]);
        assert_eq!(b.encode(), [0, 0x0d, 0xff, 0, 0x0b, 0, 0x0b, 0, 0x3c, 0]);
        assert_eq!(b.mode(), MODE_AUTO);
        assert_eq!((b.level, b.powered), (4, 60));
        b.set_mode(MODE_MANUAL);
        b.enabled = true;
        assert_eq!(b.options, 0x1d);
        assert_eq!(b.encode()[..4], [1, 0x1d, 0xff, 4]);
    }

    #[test]
    fn rates() {
        assert_eq!(report_rate::ms_to_hz(1), 1000);
        assert_eq!(report_rate::ms_to_hz(8), 125);
    }
}
