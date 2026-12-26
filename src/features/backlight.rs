// SPDX-License-Identifier: MIT
//! Keyboard backlight (0x1982): on/off and mode, the level in manual mode, fade delays.

use ogm_hidpp::features::backlight::{
    self, Backlight, DURATION_UNIT_S, MODE_AUTO, MODE_MANUAL, SUPPORTS_AUTO, SUPPORTS_MANUAL,
};
use ogm_hidpp::features::{self, feature_version};
use ogm_hidpp::{Device as Hidpp, Error as HidppError};
use ogm_plugin_api::schema::{Cond, EnumOption, Kind, Setting, Unit, json};
use ogm_plugin_api::{DeviceDescriptor, Value, Values};

use super::{Cx, Feature, Outcome, boxed, group};

const MODE: &str = "keyboard.backlight";
const LEVEL: &str = "keyboard.backlight_level";
/// `(setting, label, description)` of the three fade delays, in reply order.
const DELAYS: [(&str, &str, &str); 3] = [
    (
        "keyboard.backlight_hands_out",
        "Fade delay, hands away",
        "Seconds until the backlight fades with no hands near the keyboard.",
    ),
    (
        "keyboard.backlight_hands_in",
        "Fade delay, hands near",
        "Seconds until the backlight fades with hands near the keyboard.",
    ),
    (
        "keyboard.backlight_powered",
        "Fade delay, on power",
        "Seconds until the backlight fades while on external power.",
    ),
];
const OFF: &str = "off";
/// Enabled, mode left as it is: devices that report neither automatic nor manual mode.
const ON: &str = "on";
const AUTO: &str = "auto";
const MANUAL: &str = "manual";
/// Longest delay offered (Solaar offers up to 10 minutes; the device would take more).
const DELAY_MAX_S: i64 = 600;

struct Keyboard {
    /// Mode options, `off` first.
    modes: Vec<&'static str>,
    /// Number of levels when more than one (feature version 3 on).
    levels: Option<u8>,
    /// Fade delays (feature version 3 on).
    delays: bool,
}

pub fn probe(dev: &Hidpp) -> Result<Option<Box<dyn Feature>>, HidppError> {
    let Some(version) = feature_version(dev, features::BACKLIGHT2)? else {
        return Ok(None);
    };
    let now = backlight::get(dev)?;
    let mut modes = vec![OFF];
    if now.supported & SUPPORTS_AUTO != 0 {
        modes.push(AUTO);
    }
    if now.supported & SUPPORTS_MANUAL != 0 {
        modes.push(MANUAL);
    }
    if modes.len() == 1 {
        modes.push(ON);
    }
    // Solaar asks for the level count from version 3 on only.
    let levels = if version >= 3 {
        match backlight::level_count(dev) {
            Ok(n) if n > 1 => Some(n),
            Ok(_) | Err(HidppError::Device { .. }) => None,
            Err(e) => return Err(e),
        }
    } else {
        None
    };
    Ok(boxed(Keyboard {
        modes,
        levels,
        delays: version >= 3,
    }))
}

impl Keyboard {
    fn mode_of(&self, b: &Backlight) -> &'static str {
        let offered = |m: &str| self.modes.contains(&m);
        match b.mode() {
            _ if !b.enabled => OFF,
            MODE_AUTO if offered(AUTO) => AUTO,
            MODE_MANUAL if offered(MANUAL) => MANUAL,
            _ if offered(ON) => ON,
            // A mode we do not offer (e.g. temporary): shown as the first one we do.
            _ => self.modes[1],
        }
    }

    /// Read, change what `changes` has, write back: one request carries every field.
    fn write(&self, dev: &Hidpp, changes: &Values) -> Result<(), HidppError> {
        let mut b = backlight::get(dev)?;
        if let Some(mode) = changes.get(MODE).and_then(Value::as_str) {
            b.enabled = mode != OFF;
            match mode {
                AUTO => b.set_mode(MODE_AUTO),
                MANUAL => b.set_mode(MODE_MANUAL),
                _ => {}
            }
        }
        if let Some(n) = self.levels
            && let Some(level) = changes.get(LEVEL).and_then(Value::as_u64)
        {
            b.level = (level as u8).min(n - 1);
        }
        if self.delays {
            let fields = [&mut b.hands_out, &mut b.hands_in, &mut b.powered];
            for ((path, ..), field) in DELAYS.iter().zip(fields) {
                if let Some(s) = changes.get(*path).and_then(Value::as_u64) {
                    // Rounded up to whole units, as Solaar does.
                    *field = (s as u16).div_ceil(DURATION_UNIT_S);
                }
            }
        }
        backlight::set(dev, &b)
    }
}

impl Feature for Keyboard {
    fn ids(&self) -> &'static [u16] {
        &[features::BACKLIGHT2]
    }

    fn describe(&self, d: &mut DeviceDescriptor) {
        let keyboard = group(d, "keyboard", "Keyboard", "keyboard");
        let options = self
            .modes
            .iter()
            .map(|m| {
                let label = match *m {
                    OFF => "Off",
                    AUTO => "Automatic",
                    MANUAL => "Manual",
                    _ => "On",
                };
                EnumOption::new(*m, label)
            })
            .collect();
        keyboard.settings.push(
            Setting::new("backlight", "Backlight", Kind::Enum { options })
                .description("Automatic follows the ambient light; manual uses the level below.")
                .default_value(self.modes[1]),
        );
        if let Some(n) = self.levels {
            let mut level = Setting::new(
                "backlight_level",
                "Backlight level",
                Kind::int(0, i64::from(n) - 1),
            )
            .default_value(i64::from(n) - 1);
            if self.modes.contains(&MANUAL) {
                level = level.visible_if(Cond::eq(MODE, MANUAL));
            }
            keyboard.settings.push(level);
        }
        if self.delays {
            for (path, label, description) in DELAYS {
                let key = path.trim_start_matches("keyboard.");
                keyboard.settings.push(
                    Setting::new(
                        key,
                        label,
                        Kind::int_with(
                            i64::from(DURATION_UNIT_S),
                            DELAY_MAX_S,
                            i64::from(DURATION_UNIT_S),
                            Some(Unit::Seconds),
                        ),
                    )
                    .description(description)
                    .default_value(60),
                );
            }
        }
    }

    fn read(&self, cx: &Cx, values: &mut Values) {
        let Ok(b) = backlight::get(cx.dev) else {
            return;
        };
        values.insert(MODE.into(), json!(self.mode_of(&b)));
        if let Some(n) = self.levels {
            values.insert(LEVEL.into(), json!(b.level.min(n - 1)));
        }
        if self.delays {
            for ((path, ..), units) in DELAYS.iter().zip([b.hands_out, b.hands_in, b.powered]) {
                let s = (i64::from(units) * i64::from(DURATION_UNIT_S))
                    .clamp(i64::from(DURATION_UNIT_S), DELAY_MAX_S);
                values.insert((*path).into(), json!(s));
            }
        }
    }

    fn apply(&self, cx: &Cx, changes: &Values, _all: &Values, out: &mut Outcome) {
        let mut paths = vec![MODE, LEVEL];
        paths.extend(DELAYS.iter().map(|(p, ..)| *p));
        let changed: Vec<&str> = paths
            .into_iter()
            .filter(|p| changes.contains_key(*p))
            .collect();
        if changed.is_empty() {
            return;
        }
        match self.write(cx.dev, changes) {
            Ok(()) => changed
                .into_iter()
                .for_each(|p| out.applied.push(p.to_owned())),
            Err(e) => {
                let reason = e.to_string();
                out.disconnected |= matches!(e, HidppError::Disconnected);
                for p in changed {
                    out.record(p, Err(HidppError::Protocol(reason.clone())));
                }
            }
        }
    }
}
