// SPDX-License-Identifier: MIT
//! One handler per group of HID++ features. A device gets the handlers whose features it
//! reports; together they make its descriptor. Supporting another feature is one more
//! module here and one more line in [`probe_all`].

mod backlight;
mod battery;
mod buttons;
mod host;
mod keyboard;
mod lighting;
mod macro_keys;
mod onboard;
mod pointer;
mod wheel;

use ogm_hidpp::{Device as Hidpp, Error as HidppError, Report};
use ogm_plugin_api::schema::{DeviceClass, Group};
use ogm_plugin_api::{ApplyFailure, DeviceContext, DeviceDescriptor, Result, Value, Values};

/// What a handler works with.
pub struct Cx<'a> {
    pub dev: &'a Hidpp,
    pub ctx: &'a DeviceContext,
}

/// What an apply did, collected over all handlers.
#[derive(Default)]
pub struct Outcome {
    pub applied: Vec<String>,
    pub failed: Vec<ApplyFailure>,
    /// The device is gone: the whole apply fails.
    pub disconnected: bool,
    /// A handler describes itself differently now: the descriptor is built again.
    pub descriptor_changed: bool,
}

impl Outcome {
    pub fn record(&mut self, path: &str, result: std::result::Result<(), HidppError>) {
        match result {
            Ok(()) => self.applied.push(path.to_owned()),
            Err(HidppError::Disconnected) => self.disconnected = true,
            Err(e) => self.failed.push(ApplyFailure {
                path: path.to_owned(),
                reason: e.to_string(),
            }),
        }
    }
}

pub trait Feature: Send + Sync {
    /// The HID++ features this handler covers (for the list of unsupported ones).
    fn ids(&self) -> &'static [u16];

    /// Add settings, state, controls, actions and capabilities.
    fn describe(&self, d: &mut DeviceDescriptor);

    /// Read the current values of settings the device can change by itself.
    fn read(&self, _cx: &Cx, _values: &mut Values) {}

    /// Apply the changed settings this handler owns. `all` has every value, new ones
    /// included.
    fn apply(&self, _cx: &Cx, _changes: &Values, _all: &Values, _out: &mut Outcome) {}

    /// Read state fields.
    fn state(&self, _cx: &Cx, _state: &mut Values) -> std::result::Result<(), HidppError> {
        Ok(())
    }

    /// A report the device sent by itself.
    fn notification(&self, _cx: &Cx, _report: &Report) {}

    /// Run a device action; `None` when it is not this handler's.
    fn invoke(
        &self,
        _cx: &Cx,
        _action: &str,
        _args: &Value,
        _all: &Values,
    ) -> Option<Result<Value>> {
        None
    }
}

/// The handlers for what `dev` reports, in descriptor order.
pub fn probe_all(
    dev: &Hidpp,
    class: DeviceClass,
) -> std::result::Result<Vec<Box<dyn Feature>>, HidppError> {
    let mut all: Vec<Box<dyn Feature>> = Vec::new();
    let mut add = |f: Option<Box<dyn Feature>>| all.extend(f);
    add(pointer::probe(dev)?);
    add(wheel::probe(dev)?);
    add(buttons::probe(dev)?);
    add(keyboard::probe(dev)?);
    add(backlight::probe(dev)?);
    add(lighting::probe(dev, class)?);
    add(macro_keys::probe(dev)?);
    add(onboard::probe(dev)?);
    add(host::probe(dev)?);
    add(battery::probe(dev)?);
    Ok(all)
}

/// The group `key` of a descriptor, added when missing: several handlers share groups.
pub fn group<'a>(d: &'a mut DeviceDescriptor, key: &str, label: &str, icon: &str) -> &'a mut Group {
    if let Some(i) = d.groups.iter().position(|g| g.key == key) {
        return &mut d.groups[i];
    }
    d.groups.push(Group::new(key, label).icon(icon));
    d.groups.last_mut().expect("just pushed")
}

pub fn boxed<F: Feature + 'static>(f: F) -> Option<Box<dyn Feature>> {
    Some(Box::new(f))
}
