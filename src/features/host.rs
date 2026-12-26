// SPDX-License-Identifier: MIT
//! Change host (0x1814): send a multi-host device to another of its paired computers.

use ogm_hidpp::features::{self, host};
use ogm_hidpp::{Device as Hidpp, Error as HidppError};
use ogm_plugin_api::schema::{Action, EnumOption, Field, Kind, json};
use ogm_plugin_api::{DeviceDescriptor, PluginError, Result, Value, Values};

use super::{Cx, Feature, boxed};

const SWITCH: &str = "switch_host";

struct Host {
    count: u8,
}

pub fn probe(dev: &Hidpp) -> std::result::Result<Option<Box<dyn Feature>>, HidppError> {
    if !dev.has_feature(features::CHANGE_HOST)? {
        return Ok(None);
    }
    let (count, _) = host::info(dev)?;
    Ok(if count > 1 {
        boxed(Host { count })
    } else {
        None
    })
}

impl Feature for Host {
    fn ids(&self) -> &'static [u16] {
        &[features::CHANGE_HOST]
    }

    fn describe(&self, d: &mut DeviceDescriptor) {
        d.state.push(Field::new(
            "host",
            "Connected as host",
            Kind::int(1, i64::from(self.count)),
        ));
        // An action, not a setting: it must never be applied again from a saved profile.
        d.actions.push(
            Action::new(SWITCH, "Switch to another computer")
                .description("The device disconnects from this computer.")
                .args(Kind::Struct {
                    fields: vec![Field::new(
                        "host",
                        "Computer",
                        Kind::Enum {
                            options: (1..=self.count)
                                .map(|n| EnumOption::new(n.to_string(), format!("Computer {n}")))
                                .collect(),
                        },
                    )],
                })
                .confirm("Switch the device to the other computer?"),
        );
    }

    fn state(&self, cx: &Cx, state: &mut Values) -> std::result::Result<(), HidppError> {
        state.insert("host".into(), json!(host::info(cx.dev)?.1 + 1));
        Ok(())
    }

    fn invoke(&self, cx: &Cx, action: &str, args: &Value, _all: &Values) -> Option<Result<Value>> {
        if action != SWITCH {
            return None;
        }
        let n = args["host"].as_str().and_then(|h| h.parse::<u8>().ok());
        Some(match n {
            Some(n) if (1..=self.count).contains(&n) => host::set(cx.dev, n - 1)
                .map(|()| Value::Null)
                .map_err(crate::driver::hidpp_err),
            _ => Err(PluginError::Other("no such host".into())),
        })
    }
}
