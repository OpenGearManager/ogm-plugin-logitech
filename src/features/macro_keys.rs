// SPDX-License-Identifier: MIT
//! G-keys (0x8010), M-keys (0x8020) and the MR key (0x8030) as `ogm.controls` controls.

use std::sync::Mutex;

use ogm_capabilities::controls::{ControlEvent, EVENT};
use ogm_hidpp::features::{self, macro_keys};
use ogm_hidpp::{Device as Hidpp, Error as HidppError, Report};
use ogm_plugin_api::schema::{Control, Kind, LightCaps, Persist, Setting, Widget};
use ogm_plugin_api::{DeviceDescriptor, Values};

use super::{Cx, Feature, Outcome, boxed, group};
use crate::models::{self, MACRO_KEYS_LAYOUT};

struct MacroKeys {
    /// Feature indexes, for telling the notifications apart.
    gkeys: Option<u8>,
    mkeys: Option<u8>,
    mr: Option<u8>,
    /// G-keys have a light when the keyboard has per-key lighting.
    lights: bool,
    /// Previous pressed bitmasks of G, M and MR keys, for edge detection.
    pressed: Mutex<[u16; 3]>,
}

pub fn probe(dev: &Hidpp) -> Result<Option<Box<dyn Feature>>, HidppError> {
    let keys = MacroKeys {
        gkeys: dev.feature_index(features::GKEYS)?,
        mkeys: dev.feature_index(features::MKEYS)?,
        mr: dev.feature_index(features::MR)?,
        lights: dev.has_feature(features::PER_KEY_LIGHTING)?,
        pressed: Mutex::new([0; 3]),
    };
    Ok(
        if keys.gkeys.is_none() && keys.mkeys.is_none() && keys.mr.is_none() {
            None
        } else {
            boxed(keys)
        },
    )
}

impl Feature for MacroKeys {
    fn ids(&self) -> &'static [u16] {
        &[features::GKEYS, features::MKEYS, features::MR]
    }

    fn describe(&self, d: &mut DeviceDescriptor) {
        let controls = group(d, "controls", "Controls", "keyboard");
        if self.gkeys.is_some() {
            controls.settings.push(
            Setting::new("gkeys_software", "G-keys send events", Kind::Bool)
                .description(
                    "When on, G1–G9 are reported to OGM (key bindings) instead of typing F1–F9.",
                )
                .default_value(false)
                .widget(Widget::Switch),
        );
        }
        if self.mkeys.is_some() {
            controls.settings.push(
                Setting::new(
                    "m_led",
                    "M-key light",
                    Kind::options([("none", "None"), ("m1", "M1"), ("m2", "M2"), ("m3", "M3")]),
                )
                .default_value("m1")
                .persist(Persist::None),
            );
        }
        if self.mr.is_some() {
            controls.settings.push(
                Setting::new("mr_led", "MR light", Kind::Bool)
                    .default_value(false)
                    .persist(Persist::None),
            );
        }
        if controls.settings.is_empty() {
            d.groups.retain(|g| g.key != "controls");
        }
        let layout = models::macro_keys_layout(
            self.gkeys.is_some(),
            self.mkeys.is_some(),
            self.mr.is_some(),
        );
        // One control per macro key, id = layout key id (`g1`, `m1`, `mr`).
        d.controls.extend(layout.keys.iter().map(|k| {
            let label = k
                .label
                .clone()
                .unwrap_or_else(|| k.id.to_uppercase().into());
            let c = Control::new(k.id.clone(), label)
                .at(MACRO_KEYS_LAYOUT, k.id.clone())
                .press();
            let lit = self.lights
                && models::key(&k.id).is_some_and(|key| key.group == models::GROUP_GKEYS);
            if lit { c.light(LightCaps::Rgb) } else { c }
        }));
        d.layouts.push(layout);
    }

    fn apply(&self, cx: &Cx, changes: &Values, _all: &Values, out: &mut Outcome) {
        if let Some(v) = changes.get("controls.gkeys_software") {
            out.record(
                "controls.gkeys_software",
                macro_keys::set_gkeys_software_control(cx.dev, v.as_bool().unwrap_or(false)),
            );
        }
        if let Some(v) = changes.get("controls.m_led") {
            let mask = match v.as_str() {
                Some("m1") => 0b001,
                Some("m2") => 0b010,
                Some("m3") => 0b100,
                _ => 0,
            };
            out.record("controls.m_led", macro_keys::set_mkey_leds(cx.dev, mask));
        }
        if let Some(v) = changes.get("controls.mr_led") {
            out.record(
                "controls.mr_led",
                macro_keys::set_mr_led(cx.dev, v.as_bool().unwrap_or(false)),
            );
        }
    }

    fn notification(&self, cx: &Cx, r: &Report) {
        let (slot, prefix, count) = match Some(r.feature_index()) {
            i if i == self.gkeys => (0, "g", 9),
            i if i == self.mkeys => (1, "m", 3),
            i if i == self.mr => (2, "mr", 1),
            _ => return,
        };
        let now = macro_keys::pressed_mask(&r.params);
        let before = {
            let mut pressed = self.pressed.lock().unwrap_or_else(|e| e.into_inner());
            std::mem::replace(&mut pressed[slot], now)
        };
        for bit in 0..count {
            let mask = 1u16 << bit;
            let name = if prefix == "mr" {
                "mr".to_owned()
            } else {
                format!("{prefix}{}", bit + 1)
            };
            let (is, was) = (now & mask != 0, before & mask != 0);
            if is != was {
                cx.ctx
                    .emit_input(EVENT, ControlEvent::press(&name, is).to_value());
            }
        }
    }
}
