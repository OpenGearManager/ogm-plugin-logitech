// SPDX-License-Identifier: MIT
//! Scroll wheels as `ogm.pointer.wheel`: hi-res wheel (0x2121), SmartShift (0x2110 /
//! 0x2111) and thumb wheel (0x2150).

use ogm_capabilities::ids;
use ogm_hidpp::features::{self, wheel};
use ogm_hidpp::{Device as Hidpp, Error as HidppError};
use ogm_plugin_api::schema::{CapabilityRef, Kind, Setting, Widget, json};
use ogm_plugin_api::{DeviceDescriptor, Values};

use super::{Cx, Feature, Outcome, boxed, group};

struct Wheel {
    hires: bool,
    can_invert: bool,
    smart_shift: Option<(u16, u8)>,
    thumb: bool,
}

pub fn probe(dev: &Hidpp) -> Result<Option<Box<dyn Feature>>, HidppError> {
    let hires = dev.has_feature(features::HIRES_WHEEL)?;
    let w = Wheel {
        hires,
        can_invert: hires && wheel::can_invert(dev).unwrap_or(false),
        smart_shift: wheel::smart_shift_feature(dev)?,
        thumb: dev.has_feature(features::THUMB_WHEEL)?,
    };
    Ok(if w.hires || w.smart_shift.is_some() || w.thumb {
        boxed(w)
    } else {
        None
    })
}

impl Wheel {
    fn set_mode_bit(&self, dev: &Hidpp, bit: u8, on: bool) -> Result<(), HidppError> {
        let mode = wheel::mode(dev)?;
        wheel::set_mode(dev, if on { mode | bit } else { mode & !bit })
    }
}

impl Feature for Wheel {
    fn ids(&self) -> &'static [u16] {
        &[
            features::HIRES_WHEEL,
            features::SMART_SHIFT,
            features::SMART_SHIFT_ENHANCED,
            features::THUMB_WHEEL,
        ]
    }

    fn describe(&self, d: &mut DeviceDescriptor) {
        let g = group(d, "wheel", "Scroll wheel", "mouse");
        let switch = |key: &str, label: &str, text: &str| {
            Setting::new(key, label, Kind::Bool)
                .description(text)
                .default_value(false)
                .widget(Widget::Switch)
        };
        if self.hires {
            g.settings.push(switch(
                "high_resolution",
                "Smooth scrolling",
                "The wheel reports small movements instead of whole steps.",
            ));
        }
        if self.can_invert {
            g.settings.push(switch(
                "invert",
                "Reverse direction",
                "Scroll the other way.",
            ));
        }
        if self.smart_shift.is_some() {
            g.settings.push(
                Setting::new(
                    "smart_shift",
                    "SmartShift",
                    Kind::int(1, i64::from(wheel::SMART_SHIFT_MAX)),
                )
                .description(
                    "How fast the wheel must turn before it spins freely. At the highest \
                     value it always clicks.",
                )
                .default_value(10)
                .widget(Widget::Slider),
            );
        }
        if self.thumb {
            g.settings.push(switch(
                "thumb_invert",
                "Reverse thumb wheel",
                "Scroll sideways the other way.",
            ));
        }
        d.capabilities
            .push(CapabilityRef::new(ids::POINTER_WHEEL, 1).at("wheel"));
    }

    fn read(&self, cx: &Cx, values: &mut Values) {
        if self.hires
            && let Ok(mode) = wheel::mode(cx.dev)
        {
            values.insert(
                "wheel.high_resolution".into(),
                json!(mode & wheel::MODE_HIRES != 0),
            );
            if self.can_invert {
                values.insert("wheel.invert".into(), json!(mode & wheel::MODE_INVERT != 0));
            }
        }
        if let Some(f) = self.smart_shift
            && let Ok(t) = wheel::smart_shift(cx.dev, f)
        {
            values.insert("wheel.smart_shift".into(), json!(t));
        }
        if self.thumb
            && let Ok((_, inverted)) = wheel::thumb(cx.dev)
        {
            values.insert("wheel.thumb_invert".into(), json!(inverted));
        }
    }

    fn apply(&self, cx: &Cx, changes: &Values, _all: &Values, out: &mut Outcome) {
        let on = |path: &str| changes.get(path).map(|v| v.as_bool().unwrap_or(false));
        if let Some(v) = on("wheel.high_resolution") {
            out.record(
                "wheel.high_resolution",
                self.set_mode_bit(cx.dev, wheel::MODE_HIRES, v),
            );
        }
        if let Some(v) = on("wheel.invert") {
            out.record(
                "wheel.invert",
                self.set_mode_bit(cx.dev, wheel::MODE_INVERT, v),
            );
        }
        if let (Some(v), Some(f)) = (changes.get("wheel.smart_shift"), self.smart_shift) {
            let t = v.as_u64().unwrap_or(10).min(255) as u8;
            out.record("wheel.smart_shift", wheel::set_smart_shift(cx.dev, f, t));
        }
        if let Some(v) = on("wheel.thumb_invert") {
            let r = wheel::thumb(cx.dev)
                .and_then(|(diverted, _)| wheel::set_thumb(cx.dev, diverted, v));
            out.record("wheel.thumb_invert", r);
        }
    }
}
