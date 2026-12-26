// SPDX-License-Identifier: MIT
//! One opened Logitech device: the handlers for the HID++ features it reports
//! ([`crate::features`]) make its descriptor, apply its settings and turn its
//! notifications into state and control events.

use std::sync::{Arc, Mutex, MutexGuard};

use ogm_capabilities::parts;
use ogm_hidpp::features as hidpp_features;
use ogm_hidpp::{Device as Hidpp, Error as HidppError};
use ogm_plugin_api::schema::{Action, DeviceClass, Field, Kind, json};
use ogm_plugin_api::{
    ApplyReport, Device, DeviceContext, DeviceDescriptor, DeviceInfo, PluginError, Result, Value,
    Values, async_trait,
};

use crate::diagnostics;
use crate::features::{self, Cx, Feature, Outcome};

pub(crate) fn hidpp_err(e: HidppError) -> PluginError {
    match e {
        HidppError::Disconnected => PluginError::Disconnected,
        HidppError::Unsupported(f) => PluginError::Unsupported(format!("HID++ feature {f:#06x}")),
        HidppError::Io(io) => PluginError::Io(io),
        other => PluginError::Other(other.to_string()),
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

const DIAGNOSTICS: &str = "diagnostics";
const UNSUPPORTED: &str = "unsupported_features";

/// Features every device has and that need no handler.
const CORE_FEATURES: [u16; 4] = [
    hidpp_features::ROOT,
    hidpp_features::FEATURE_SET,
    hidpp_features::DEVICE_FW_VERSION,
    hidpp_features::DEVICE_NAME,
];

struct Shared {
    hidpp: Hidpp,
    class: DeviceClass,
    ctx: DeviceContext,
    features: Vec<Box<dyn Feature>>,
    /// Ids of the features the device has and nothing here handles, e.g. `0x1b04`.
    unsupported: String,
    /// Built again when a handler describes itself differently (keyboard shape).
    descriptor: Mutex<DeviceDescriptor>,
    values: Mutex<Values>,
}

impl Shared {
    fn cx(&self) -> Cx<'_> {
        Cx {
            dev: &self.hidpp,
            ctx: &self.ctx,
        }
    }

    fn describe(&self) -> DeviceDescriptor {
        let mut d = DeviceDescriptor {
            class: self.class,
            ..Default::default()
        };
        for f in &self.features {
            f.describe(&mut d);
        }
        // Controls come from several handlers; the capability is declared once.
        if !d.controls.is_empty() {
            let (capability, events, actions) = parts::controls(&d.controls);
            d.events.extend(events);
            d.actions.extend(actions);
            d.capabilities.push(capability);
        }
        d.state.push(Field::new(
            UNSUPPORTED,
            "Features without support",
            Kind::string(),
        ));
        d.actions
            .push(Action::new(DIAGNOSTICS, "Diagnostics").description(
                "What the device reports about itself (HID++ features and raw replies), for \
             bug reports and for supporting new models.",
            ));
        d
    }
}

pub struct LogitechDevice {
    info: DeviceInfo,
    shared: Arc<Shared>,
}

impl LogitechDevice {
    /// Probe and set up a device. Blocking (HID I/O); call from a blocking context.
    pub fn open_blocking(
        info: DeviceInfo,
        hidpp: Hidpp,
        class: DeviceClass,
        ctx: DeviceContext,
    ) -> Result<LogitechDevice> {
        let (major, _) = hidpp_features::protocol_version(&hidpp).map_err(hidpp_err)?;
        if major < 2 {
            return Err(PluginError::Unsupported(
                "HID++ 1.0 device; only HID++ 2.0 is supported".into(),
            ));
        }
        let features = features::probe_all(&hidpp, class).map_err(hidpp_err)?;
        let handled: Vec<u16> = features.iter().flat_map(|f| f.ids().to_vec()).collect();
        let unsupported = hidpp_features::list_features(&hidpp)
            .map_err(hidpp_err)?
            .into_iter()
            .map(|(id, _)| id)
            .filter(|id| !handled.contains(id) && !CORE_FEATURES.contains(id))
            .map(|id| format!("{id:#06x}"))
            .collect::<Vec<_>>()
            .join(", ");
        tracing::info!(device = %info.id, handlers = features.len(), %unsupported, "opened");
        let shared = Arc::new(Shared {
            hidpp,
            class,
            ctx,
            features,
            unsupported,
            descriptor: Mutex::new(DeviceDescriptor::default()),
            values: Mutex::new(Values::new()),
        });
        let descriptor = shared.describe();
        let mut values = descriptor.defaults();
        for f in &shared.features {
            f.read(&shared.cx(), &mut values);
        }
        *lock(&shared.descriptor) = descriptor;
        *lock(&shared.values) = values;
        let weak = Arc::downgrade(&shared);
        shared.hidpp.on_notification(move |r| {
            let Some(s) = weak.upgrade() else { return };
            for f in &s.features {
                f.notification(&s.cx(), r);
            }
        });
        Ok(LogitechDevice { info, shared })
    }
}

/// Run blocking HID work off the async runtime.
async fn blocking<T: Send + 'static>(
    shared: &Arc<Shared>,
    f: impl FnOnce(&Shared) -> Result<T> + Send + 'static,
) -> Result<T> {
    let s = shared.clone();
    tokio::task::spawn_blocking(move || f(&s))
        .await
        .map_err(|e| PluginError::Other(format!("worker failed: {e}")))?
}

fn apply_blocking(s: &Shared, changes: &Values) -> Result<ApplyReport> {
    let all = {
        let mut v = lock(&s.values);
        v.extend(changes.iter().map(|(k, v)| (k.clone(), v.clone())));
        v.clone()
    };
    let mut out = Outcome::default();
    for f in &s.features {
        f.apply(&s.cx(), changes, &all, &mut out);
        if out.disconnected {
            return Err(PluginError::Disconnected);
        }
    }
    if out.descriptor_changed {
        *lock(&s.descriptor) = s.describe();
        s.ctx.emit_descriptor_changed();
    }
    Ok(ApplyReport {
        applied: out.applied,
        failed: out.failed,
        ..Default::default()
    })
}

#[async_trait]
impl Device for LogitechDevice {
    fn info(&self) -> &DeviceInfo {
        &self.info
    }

    fn descriptor(&self) -> DeviceDescriptor {
        lock(&self.shared.descriptor).clone()
    }

    async fn get(&self, paths: &[String]) -> Result<Values> {
        let paths = paths.to_vec();
        blocking(&self.shared, move |s| {
            let mut fresh = Values::new();
            for f in &s.features {
                f.read(&s.cx(), &mut fresh);
            }
            if s.hidpp.is_disconnected() {
                return Err(PluginError::Disconnected);
            }
            let mut v = lock(&s.values);
            v.extend(fresh);
            Ok(if paths.is_empty() {
                v.clone()
            } else {
                paths
                    .iter()
                    .filter_map(|p| v.get(p).map(|x| (p.clone(), x.clone())))
                    .collect()
            })
        })
        .await
    }

    async fn apply(&self, changes: &Values) -> Result<ApplyReport> {
        let changes = changes.clone();
        blocking(&self.shared, move |s| apply_blocking(s, &changes)).await
    }

    async fn invoke(&self, action: &str, args: Value) -> Result<Value> {
        let action = action.to_owned();
        blocking(&self.shared, move |s| {
            if action == DIAGNOSTICS {
                return Ok(diagnostics::dump(&s.hidpp));
            }
            let all = lock(&s.values).clone();
            s.features
                .iter()
                .find_map(|f| f.invoke(&s.cx(), &action, &args, &all))
                .unwrap_or(Err(PluginError::UnknownAction(action)))
        })
        .await
    }

    async fn read_state(&self) -> Result<Values> {
        blocking(&self.shared, |s| {
            let mut state = Values::new();
            for f in &s.features {
                f.state(&s.cx(), &mut state).map_err(hidpp_err)?;
            }
            state.insert(UNSUPPORTED.into(), json!(s.unsupported));
            Ok(state)
        })
        .await
    }
}
