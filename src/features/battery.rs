// SPDX-License-Identifier: MIT
//! Battery as `ogm.battery`, from whichever battery feature the device has: unified
//! battery (0x1004), battery status (0x1000) or battery voltage (0x1001).

use ogm_capabilities::ids;
use ogm_hidpp::features::{self, battery};
use ogm_hidpp::{Device as Hidpp, Error as HidppError, Report};
use ogm_plugin_api::schema::{CapabilityRef, Field, Kind, Unit, json};
use ogm_plugin_api::{DeviceDescriptor, Values};

use super::{Cx, Feature, boxed};

struct Battery {
    feature: u16,
    index: u8,
}

pub fn probe(dev: &Hidpp) -> Result<Option<Box<dyn Feature>>, HidppError> {
    let Some(feature) = battery::feature(dev)? else {
        return Ok(None);
    };
    let index = dev.feature_index(feature)?.unwrap_or(0);
    Ok(boxed(Battery { feature, index }))
}

fn values(b: battery::Battery) -> Values {
    let mut v = Values::new();
    v.insert("battery_level".into(), json!(b.percent));
    v.insert("charging".into(), json!(b.charging));
    if let Some(mv) = b.millivolts {
        v.insert("battery_voltage".into(), json!(mv));
    }
    v
}

impl Feature for Battery {
    fn ids(&self) -> &'static [u16] {
        &[
            features::UNIFIED_BATTERY,
            features::BATTERY_STATUS,
            features::BATTERY_VOLTAGE,
        ]
    }

    fn describe(&self, d: &mut DeviceDescriptor) {
        d.state.push(Field::new(
            "battery_level",
            "Battery",
            Kind::int_with(0, 100, 1, Some(Unit::Percent)),
        ));
        d.state.push(Field::new("charging", "Charging", Kind::Bool));
        if self.feature == features::BATTERY_VOLTAGE {
            d.state.push(Field::new(
                "battery_voltage",
                "Battery voltage",
                Kind::int_with(0, 10000, 1, Some(Unit::Custom("mV".into()))),
            ));
        }
        d.capabilities.push(CapabilityRef::new(ids::BATTERY, 1));
    }

    fn state(&self, cx: &Cx, state: &mut Values) -> Result<(), HidppError> {
        state.extend(values(battery::read(cx.dev, self.feature)?));
        Ok(())
    }

    fn notification(&self, cx: &Cx, r: &Report) {
        // Event 0 of each battery feature has the layout of its status reply.
        if r.feature_index() == self.index && r.function() == 0 {
            cx.ctx
                .emit_state(values(battery::parse(self.feature, &r.params)));
        }
    }
}
