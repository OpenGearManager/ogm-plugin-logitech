// SPDX-License-Identifier: MIT
//! Keyboard behaviour: Fn inversion (0x40a0 / 0x40a2).

use ogm_hidpp::features::{self, fn_swap};
use ogm_hidpp::{Device as Hidpp, Error as HidppError};
use ogm_plugin_api::schema::{Kind, Setting, Widget, json};
use ogm_plugin_api::{DeviceDescriptor, Values};

use super::{Cx, Feature, Outcome, boxed, group};

const FN_SWAP: &str = "keyboard.fn_swap";

struct Keyboard {
    fn_swap: u16,
}

pub fn probe(dev: &Hidpp) -> Result<Option<Box<dyn Feature>>, HidppError> {
    Ok(fn_swap::feature(dev)?.and_then(|fn_swap| boxed(Keyboard { fn_swap })))
}

impl Feature for Keyboard {
    fn ids(&self) -> &'static [u16] {
        &[features::NEW_FN_INVERSION, features::FN_INVERSION]
    }

    fn describe(&self, d: &mut DeviceDescriptor) {
        group(d, "keyboard", "Keyboard", "keyboard").settings.push(
            Setting::new("fn_swap", "Swap Fn", Kind::Bool)
                .description(
                    "When on, the top row does its special functions only while Fn is \
                     held, and F1–F12 otherwise (or the other way round, by model).",
                )
                .default_value(false)
                .widget(Widget::Switch),
        );
    }

    fn read(&self, cx: &Cx, values: &mut Values) {
        if let Ok(on) = fn_swap::get(cx.dev, self.fn_swap) {
            values.insert(FN_SWAP.into(), json!(on));
        }
    }

    fn apply(&self, cx: &Cx, changes: &Values, _all: &Values, out: &mut Outcome) {
        if let Some(v) = changes.get(FN_SWAP) {
            let on = v.as_bool().unwrap_or(false);
            out.record(FN_SWAP, fn_swap::set(cx.dev, self.fn_swap, on));
        }
    }
}
