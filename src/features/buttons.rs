// SPDX-License-Identifier: MIT
//! Buttons that can be sent to us instead of doing what they do (reprogrammable controls
//! v4, 0x1b04) as `ogm.controls` controls, so actions can be linked to them.
//!
//! A button is only taken from the device when its switch is on; the main mouse buttons are
//! never offered.

use std::sync::Mutex;

use ogm_capabilities::controls::{ControlEvent, EVENT};
use ogm_hidpp::features::{self, controls};
use ogm_hidpp::{Device as Hidpp, Error as HidppError, Report};
use ogm_plugin_api::schema::{Control, Kind, Setting, Widget};
use ogm_plugin_api::{DeviceDescriptor, Values};

use super::{Cx, Feature, Outcome, boxed, group};

/// Left and right button: diverting them would leave the mouse without clicks.
const NEVER: [u16; 2] = [0x0050, 0x0051];

struct Buttons {
    index: u8,
    /// `(control id, our id, label)`.
    buttons: Vec<(u16, String, String)>,
    held: Mutex<Vec<u16>>,
}

pub fn probe(dev: &Hidpp) -> Result<Option<Box<dyn Feature>>, HidppError> {
    let Some(index) = dev.feature_index(features::REPROG_CONTROLS_V4)? else {
        return Ok(None);
    };
    let buttons: Vec<_> = controls::list(dev)?
        .into_iter()
        .filter(|c| {
            c.flags & controls::FLAG_DIVERTABLE != 0
                && c.flags & controls::FLAG_VIRTUAL == 0
                && !NEVER.contains(&c.cid)
        })
        .map(|c| {
            let label = controls::name(c.cid)
                .map_or_else(|| format!("Button {:#06x}", c.cid), str::to_owned);
            (c.cid, format!("button_{:04x}", c.cid), label)
        })
        .collect();
    Ok(if buttons.is_empty() {
        None
    } else {
        boxed(Buttons {
            index,
            buttons,
            held: Mutex::new(Vec::new()),
        })
    })
}

impl Feature for Buttons {
    fn ids(&self) -> &'static [u16] {
        &[features::REPROG_CONTROLS_V4]
    }

    fn describe(&self, d: &mut DeviceDescriptor) {
        let g = group(d, "buttons", "Buttons", "mouse");
        for (_, id, label) in &self.buttons {
            g.settings.push(
                Setting::new(id.clone(), format!("{label} for actions"), Kind::Bool)
                    .description(
                        "When on, the button is reported to OGM and no longer does what it \
                         does by itself.",
                    )
                    .default_value(false)
                    .widget(Widget::Switch),
            );
        }
        d.controls.extend(
            self.buttons
                .iter()
                .map(|(_, id, label)| Control::new(id.clone(), label.clone()).press()),
        );
    }

    fn apply(&self, cx: &Cx, changes: &Values, _all: &Values, out: &mut Outcome) {
        for (cid, id, _) in &self.buttons {
            let path = format!("buttons.{id}");
            if let Some(v) = changes.get(&path) {
                out.record(
                    &path,
                    controls::set_diverted(cx.dev, *cid, v.as_bool().unwrap_or(false)),
                );
            }
        }
    }

    fn notification(&self, cx: &Cx, r: &Report) {
        if r.feature_index() != self.index || r.function() != 0 {
            return;
        }
        let now = controls::pressed(&r.params);
        let before = {
            let mut held = self.held.lock().unwrap_or_else(|e| e.into_inner());
            std::mem::replace(&mut *held, now.clone())
        };
        for (cid, id, _) in &self.buttons {
            let (is, was) = (now.contains(cid), before.contains(cid));
            if is != was {
                cx.ctx
                    .emit_input(EVENT, ControlEvent::press(id, is).to_value());
            }
        }
    }
}
