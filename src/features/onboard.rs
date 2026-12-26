// SPDX-License-Identifier: MIT
//! Onboard profiles (0x8100): whether the device runs its stored profile or what the host
//! sets, and which profile is active. Profiles themselves are not edited yet.

use ogm_hidpp::features::{self, onboard};
use ogm_hidpp::{Device as Hidpp, Error as HidppError};
use ogm_plugin_api::schema::{Field, Kind, Persist, Setting, json};
use ogm_plugin_api::{DeviceDescriptor, Values};

use super::{Cx, Feature, Outcome, boxed, group};

const MODE: &str = "profiles.mode";

struct Onboard;

pub fn probe(dev: &Hidpp) -> Result<Option<Box<dyn Feature>>, HidppError> {
    Ok(if dev.has_feature(features::ONBOARD_PROFILES)? {
        boxed(Onboard)
    } else {
        None
    })
}

fn mode_name(mode: u8) -> &'static str {
    match mode {
        onboard::MODE_ONBOARD => "onboard",
        onboard::MODE_HOST => "host",
        _ => "unknown",
    }
}

impl Feature for Onboard {
    fn ids(&self) -> &'static [u16] {
        &[features::ONBOARD_PROFILES]
    }

    fn describe(&self, d: &mut DeviceDescriptor) {
        group(d, "profiles", "Profiles", "save").settings.push(
            Setting::new(
                "mode",
                "Controlled by",
                Kind::options([
                    ("onboard", "The profile stored on the device"),
                    ("host", "This computer"),
                ]),
            )
            .description(
                "With the stored profile, the device may ignore DPI, report rate and \
                 lighting set from here.",
            )
            .default_value("onboard")
            // The device remembers it; it is never changed just because OGM starts.
            .persist(Persist::Device),
        );
        d.state.push(Field::new(
            "onboard_mode",
            "Profile mode",
            Kind::options([
                ("onboard", "On-board profiles"),
                ("host", "Host controlled"),
                ("unknown", "Unknown"),
            ]),
        ));
        d.state.push(Field::new(
            "active_profile",
            "Active profile",
            Kind::int(0, 255),
        ));
    }

    fn read(&self, cx: &Cx, values: &mut Values) {
        if let Ok(mode @ (onboard::MODE_ONBOARD | onboard::MODE_HOST)) = onboard::mode(cx.dev) {
            values.insert(MODE.into(), json!(mode_name(mode)));
        }
    }

    fn apply(&self, cx: &Cx, changes: &Values, _all: &Values, out: &mut Outcome) {
        if let Some(v) = changes.get(MODE) {
            let mode = if v.as_str() == Some("host") {
                onboard::MODE_HOST
            } else {
                onboard::MODE_ONBOARD
            };
            out.record(MODE, onboard::set_mode(cx.dev, mode));
        }
    }

    fn state(&self, cx: &Cx, state: &mut Values) -> Result<(), HidppError> {
        state.insert(
            "onboard_mode".into(),
            json!(mode_name(onboard::mode(cx.dev)?)),
        );
        state.insert(
            "active_profile".into(),
            json!(onboard::current_profile(cx.dev)?),
        );
        Ok(())
    }
}
