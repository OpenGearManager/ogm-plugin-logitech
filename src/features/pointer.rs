// SPDX-License-Identifier: MIT
//! Pointer settings: adjustable DPI (0x2201) and report rate (0x8060).

use ogm_capabilities::ids;
use ogm_hidpp::features::{self, dpi, report_rate};
use ogm_hidpp::{Device as Hidpp, Error as HidppError};
use ogm_plugin_api::schema::{CapabilityRef, EnumOption, Kind, Setting, Unit, Widget, json};
use ogm_plugin_api::{DeviceDescriptor, Values};

use super::{Cx, Feature, Outcome, boxed, group};

struct Pointer {
    dpi: Option<dpi::DpiList>,
    dpi_default: u16,
    /// Report rates in Hz.
    rates: Vec<u32>,
    /// They are those of the extended feature (0x8061), up to 8 kHz.
    extended: bool,
}

pub fn probe(dev: &Hidpp) -> Result<Option<Box<dyn Feature>>, HidppError> {
    let mut p = Pointer {
        dpi: None,
        dpi_default: 0,
        rates: Vec::new(),
        extended: false,
    };
    if dev.has_feature(features::ADJUSTABLE_DPI)? && dpi::sensor_count(dev)? > 0 {
        p.dpi = Some(dpi::list(dev, 0)?);
        p.dpi_default = dpi::get(dev, 0)?.1;
    }
    if dev.has_feature(features::REPORT_RATE)? {
        p.rates = report_rate::list(dev)?
            .into_iter()
            .map(report_rate::ms_to_hz)
            .collect();
    }
    if dev.has_feature(features::EXTENDED_REPORT_RATE)? {
        p.rates = report_rate::extended_list(dev)?;
        p.extended = true;
    }
    Ok(if p.dpi.is_none() && p.rates.is_empty() {
        None
    } else {
        boxed(p)
    })
}

fn gcd(a: i64, b: i64) -> i64 {
    if b == 0 { a } else { gcd(b, a % b) }
}

impl Pointer {
    fn rate(&self, dev: &Hidpp) -> Result<u32, HidppError> {
        if self.extended {
            report_rate::extended_get(dev)
        } else {
            report_rate::get(dev).map(report_rate::ms_to_hz)
        }
    }
}

impl Feature for Pointer {
    fn ids(&self) -> &'static [u16] {
        &[
            features::ADJUSTABLE_DPI,
            features::REPORT_RATE,
            features::EXTENDED_REPORT_RATE,
        ]
    }

    fn describe(&self, d: &mut DeviceDescriptor) {
        let mut caps = Vec::new();
        let pointer = group(d, "pointer", "Pointer", "mouse");
        if let Some(list) = &self.dpi {
            let step = match list {
                dpi::DpiList::Range { step, .. } => i64::from(*step),
                dpi::DpiList::List(values) => values
                    .windows(2)
                    .map(|w| i64::from(w[1].abs_diff(w[0])))
                    .fold(0, gcd)
                    .max(1),
            };
            let min = i64::from(list.min());
            let default = if self.dpi_default > 0 {
                i64::from(self.dpi_default)
            } else {
                min
            };
            pointer.settings.push(
                Setting::new(
                    "dpi",
                    "DPI",
                    Kind::int_with(min, i64::from(list.max()), step, Some(Unit::Dpi)),
                )
                .default_value(default)
                .widget(Widget::Slider),
            );
            caps.push(CapabilityRef::new(ids::POINTER_DPI, 1).at("pointer"));
        }
        if !self.rates.is_empty() {
            let hz: Vec<String> = self.rates.iter().map(u32::to_string).collect();
            let default = if hz.iter().any(|h| h == "1000") {
                "1000".to_owned()
            } else {
                hz[0].clone()
            };
            pointer.settings.push(
                Setting::new(
                    "report_rate",
                    "Report rate",
                    Kind::Enum {
                        options: hz
                            .iter()
                            .map(|h| EnumOption::new(h.clone(), format!("{h} Hz")))
                            .collect(),
                    },
                )
                .default_value(default)
                .widget(Widget::Segmented),
            );
            caps.push(CapabilityRef::new(ids::POINTER_REPORT_RATE, 1).at("pointer"));
        }
        d.capabilities.extend(caps);
    }

    fn read(&self, cx: &Cx, values: &mut Values) {
        // DPI and report rate can change on the device (DPI buttons).
        if self.dpi.is_some()
            && let Ok((cur, _)) = dpi::get(cx.dev, 0)
        {
            values.insert("pointer.dpi".into(), json!(cur));
        }
        if !self.rates.is_empty()
            && let Ok(hz) = self.rate(cx.dev)
        {
            values.insert("pointer.report_rate".into(), json!(hz.to_string()));
        }
    }

    fn apply(&self, cx: &Cx, changes: &Values, _all: &Values, out: &mut Outcome) {
        if let Some(v) = changes.get("pointer.dpi") {
            out.record(
                "pointer.dpi",
                dpi::set(cx.dev, 0, v.as_u64().unwrap_or(0) as u16),
            );
        }
        if let Some(v) = changes.get("pointer.report_rate") {
            let hz: u32 = v.as_str().and_then(|h| h.parse().ok()).unwrap_or(1000);
            out.record(
                "pointer.report_rate",
                if self.extended {
                    report_rate::extended_set(cx.dev, hz)
                } else {
                    report_rate::set(cx.dev, (1000 / hz.max(1)) as u8)
                },
            );
        }
    }
}
