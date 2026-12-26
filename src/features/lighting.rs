// SPDX-License-Identifier: MIT
//! Lighting: effect zones (0x8070 or 0x8071) and per-key colours (0x8080 or 0x8081), with
//! the transient key lights of `control.light` on top of the configured colours (0x8080
//! only: G-key lights of 0x8081 keyboards are not mapped).

use std::collections::BTreeMap;
use std::sync::Mutex;

use ogm_capabilities::controls::{LIGHT, LightArgs};
use ogm_capabilities::{ids, lighting_modes};
use ogm_hidpp::features::{self, led, per_key, per_key_v2, rgb};
use ogm_hidpp::{Device as Hidpp, Error as HidppError};
use ogm_plugin_api::schema::{
    ApplyMode, CapabilityRef, Cond, DeviceClass, EnumOption, Group, Kind, LightCaps, LightValue,
    Rgba, Setting, Unit, Widget, json,
};
use ogm_plugin_api::{DeviceDescriptor, PluginError, Result, Value, Values};

use super::{Cx, Feature, Outcome, boxed, group};
use crate::models::{self, KEYBOARD_LAYOUT, Physical};

const PHYSICAL_LAYOUT: &str = "lighting.per_key.physical_layout";
const COLORS: &str = "lighting.per_key.colors";
const HOST_CONTROL: &str = "lighting.host_control";

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// The feature the zones are set through; a device has one of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Effects {
    /// 0x8070.
    Led,
    /// 0x8071.
    Rgb,
}

/// The per-key feature.
#[derive(Debug, Clone, PartialEq, Eq)]
enum PerKey {
    None,
    /// 0x8080: keys by group and HID usage.
    V1,
    /// 0x8081: keys by its own ids; the ids the device reports.
    V2(Vec<u8>),
}

/// A lighting zone and how our modes map to its effect list.
#[derive(Debug, Clone)]
struct Zone {
    effects: Effects,
    index: u8,
    key: String,
    label: String,
    /// `(mode, effect index, effect id)`.
    modes: Vec<(&'static str, u8, u16)>,
}

impl Zone {
    fn group(&self) -> String {
        format!("lighting.{}", self.key)
    }
}

struct Lighting {
    zones: Vec<Zone>,
    /// 0x8071 devices: whether the host lighting switch is offered.
    host_control: bool,
    per_key: PerKey,
    /// The keyboard shape the per-key layout is offered in.
    physical: Mutex<Physical>,
    /// Colours set by `control.light`, by control id: shown over the configured lighting,
    /// never saved. Held while per-key lighting is written, so writes do not interleave.
    lit: Mutex<BTreeMap<String, [u8; 3]>>,
}

pub fn probe(
    dev: &Hidpp,
    class: DeviceClass,
) -> std::result::Result<Option<Box<dyn Feature>>, HidppError> {
    let effects = if dev.has_feature(features::COLOR_LED_EFFECTS)? {
        Some(Effects::Led)
    } else if dev.has_feature(features::RGB_EFFECTS)? {
        Some(Effects::Rgb)
    } else {
        None
    };
    let mut zones: Vec<Zone> = Vec::new();
    if let Some(source) = effects {
        let count = match source {
            Effects::Led => led::info(dev)?.zone_count,
            Effects::Rgb => rgb::info(dev)?.zone_count,
        };
        for z in 0..count {
            let (zi, list) = match source {
                Effects::Led => {
                    let zi = led::zone_info(dev, z)?;
                    (zi, led::zone_effects(dev, &zi)?)
                }
                Effects::Rgb => {
                    let zi = rgb::zone_info(dev, z)?;
                    (zi, rgb::zone_effects(dev, &zi)?)
                }
            };
            let find = |id: u16| {
                list.iter()
                    .find(|e| e.effect_id == id)
                    .map(|e| (e.index, id))
            };
            let mut modes = Vec::new();
            if let Some((i, id)) = find(led::EFFECT_DISABLED) {
                modes.push((lighting_modes::OFF, i, id));
            }
            if let Some((i, id)) = find(led::EFFECT_STATIC) {
                modes.push((lighting_modes::STATIC, i, id));
            }
            // 0x8071 pulse has a speed byte where 0x8070 pulse has a period: not used there.
            let pulse = || match source {
                Effects::Led => find(led::EFFECT_PULSE),
                Effects::Rgb => None,
            };
            if let Some((i, id)) = find(led::EFFECT_BREATHING).or_else(pulse) {
                modes.push((lighting_modes::BREATHING, i, id));
            }
            if let Some((i, id)) = find(led::EFFECT_CYCLE) {
                modes.push((lighting_modes::CYCLE, i, id));
            }
            if !modes.iter().any(|m| m.0 == lighting_modes::STATIC) {
                tracing::debug!("zone {z} has no static effect, skipped");
                continue;
            }
            let (mut key, mut label) = match (class, zi.location) {
                (DeviceClass::Keyboard, 1) => ("keys".to_owned(), "Keys".to_owned()),
                (_, loc) => {
                    let name = led::location_name(loc);
                    (name.to_lowercase(), name.to_owned())
                }
            };
            if zones.iter().any(|existing| existing.key == key) {
                key = format!("{key}_{z}");
                label = format!("{label} {z}");
            }
            zones.push(Zone {
                effects: source,
                index: z,
                key,
                label,
                modes,
            });
        }
    }
    let per_key = if dev.has_feature(features::PER_KEY_LIGHTING)? {
        PerKey::V1
    } else if dev.has_feature(features::PER_KEY_LIGHTING_V2)? {
        let keys = per_key_v2::keys(dev)?;
        if keys.is_empty() {
            PerKey::None
        } else {
            PerKey::V2(keys)
        }
    } else {
        PerKey::None
    };
    let host_control = effects == Some(Effects::Rgb);
    Ok(
        if zones.is_empty() && per_key == PerKey::None && !host_control {
            None
        } else {
            boxed(Lighting {
                zones,
                host_control,
                per_key,
                physical: Mutex::new(Physical::Auto),
                lit: Mutex::new(BTreeMap::new()),
            })
        },
    )
}

fn rgb(v: Option<&Value>) -> [u8; 3] {
    v.and_then(Value::as_str)
        .and_then(|s| s.parse::<Rgba>().ok())
        .map(|c| [c.r, c.g, c.b])
        .unwrap_or([255, 255, 255])
}

fn apply_zone(dev: &Hidpp, zone: &Zone, values: &Values) -> std::result::Result<(), HidppError> {
    let g = zone.group();
    let get = |k: &str| values.get(&format!("{g}.{k}"));
    let mode = get("mode")
        .and_then(Value::as_str)
        .unwrap_or(lighting_modes::STATIC);
    let Some((_, index, id)) = zone.modes.iter().find(|(m, ..)| *m == mode).copied() else {
        return Err(HidppError::Protocol(format!(
            "mode `{mode}` not supported by zone"
        )));
    };
    let color = rgb(get("color"));
    let period = get("period").and_then(Value::as_u64).unwrap_or(5000) as u16;
    let brightness = get("brightness").and_then(Value::as_u64).unwrap_or(100) as u8;
    let effect = match id {
        led::EFFECT_DISABLED => led::Effect::Off,
        led::EFFECT_STATIC => led::Effect::Static { rgb: color },
        led::EFFECT_BREATHING => led::Effect::Breathing {
            rgb: color,
            period_ms: period,
            brightness,
        },
        led::EFFECT_PULSE => led::Effect::Pulse {
            rgb: color,
            period_ms: period,
        },
        _ => led::Effect::Cycle {
            period_ms: period,
            brightness,
        },
    };
    match zone.effects {
        Effects::Led => led::set_zone_effect(dev, zone.index, index, effect.params(), true),
        Effects::Rgb => rgb::set_zone_effect(dev, zone.index, index, effect.params()),
    }
}

/// Write per-key colours: the configured ones (`colors`, a layout value; may be absent),
/// with the lit controls over them, in one commit. Nothing to write: nothing is sent.
fn apply_per_key(
    dev: &Hidpp,
    per_key: &PerKey,
    colors: Option<&Value>,
    lit: &BTreeMap<String, [u8; 3]>,
) -> std::result::Result<(), HidppError> {
    if let PerKey::V2(present) = per_key {
        return apply_per_key_v2(dev, present, colors);
    }
    let configured = colors
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .map(|(id, c)| (id.as_str(), rgb(Some(c))));
    let overlay = lit.iter().map(|(id, c)| (id.as_str(), *c));
    // Later entries win: a lit control over its configured colour.
    let mut groups: BTreeMap<u8, BTreeMap<u8, [u8; 3]>> = BTreeMap::new();
    for (id, color) in configured.chain(overlay) {
        if let Some(k) = models::key(id) {
            groups.entry(k.group).or_default().insert(k.code, color);
        }
    }
    if groups.is_empty() {
        return Ok(());
    }
    for (group, keys) in groups {
        let keys: Vec<(u8, [u8; 3])> = keys.into_iter().collect();
        per_key::set_keys(dev, group, &keys)?;
    }
    per_key::commit(dev)
}

/// 0x8081: the configured colours of the keys the device has, then "frame end".
fn apply_per_key_v2(
    dev: &Hidpp,
    present: &[u8],
    colors: Option<&Value>,
) -> std::result::Result<(), HidppError> {
    let keys: BTreeMap<u8, [u8; 3]> = colors
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .filter_map(|(id, c)| {
            let k = models::key(id)?;
            let v2 = models::v2_key_id(&k).filter(|v2| present.contains(v2))?;
            Some((v2, rgb(Some(c))))
        })
        .collect();
    if keys.is_empty() {
        return Ok(());
    }
    let keys: Vec<(u8, [u8; 3])> = keys.into_iter().collect();
    per_key_v2::set_keys(dev, &keys)?;
    per_key_v2::frame_end(dev)
}

impl Lighting {
    /// Whether a layout key is offered for per-key colours.
    fn offers(&self, key: &models::Key) -> bool {
        match &self.per_key {
            PerKey::V2(present) => models::v2_key_id(key).is_some_and(|id| present.contains(&id)),
            _ => true,
        }
    }

    /// Light a control (`Some`) or give it back to the configured lighting (`None`).
    fn light(
        &self,
        dev: &Hidpp,
        control: &str,
        color: Option<[u8; 3]>,
        all: &Values,
    ) -> Result<()> {
        let key = (self.per_key == PerKey::V1)
            .then(|| models::key(control))
            .flatten()
            .filter(|k| k.group == models::GROUP_GKEYS)
            .ok_or_else(|| PluginError::Other(format!("control `{control}` has no light")))?;
        let mut lit = lock(&self.lit);
        let r = match color {
            Some(c) => {
                lit.insert(control.to_owned(), c);
                per_key::set_keys(dev, key.group, &[(key.code, c)])
                    .and_then(|()| per_key::commit(dev))
            }
            None => {
                if lit.remove(control).is_none() {
                    return Ok(());
                }
                let colors = all.get(COLORS);
                match colors.and_then(|c| c.get(control)) {
                    Some(c) => per_key::set_keys(dev, key.group, &[(key.code, rgb(Some(c)))])
                        .and_then(|()| per_key::commit(dev)),
                    // Nothing configured for it: the keys effect shows there. Setting the
                    // effect again rewrites the whole frame, so the configured colours and
                    // the other lit controls go back on top.
                    None => self.restore_frame(dev, all, &lit),
                }
            }
        };
        r.map_err(crate::driver::hidpp_err)
    }

    /// Rewrite the keys effect, then the configured per-key colours and lit controls.
    fn restore_frame(
        &self,
        dev: &Hidpp,
        all: &Values,
        lit: &BTreeMap<String, [u8; 3]>,
    ) -> std::result::Result<(), HidppError> {
        for zone in self.zones.iter().filter(|z| z.key.starts_with("keys")) {
            apply_zone(dev, zone, all)?;
        }
        apply_per_key(dev, &self.per_key, all.get(COLORS), lit)
    }
}

impl Feature for Lighting {
    fn ids(&self) -> &'static [u16] {
        &[
            features::COLOR_LED_EFFECTS,
            features::RGB_EFFECTS,
            features::PER_KEY_LIGHTING,
            features::PER_KEY_LIGHTING_V2,
        ]
    }

    fn describe(&self, d: &mut DeviceDescriptor) {
        let physical = *lock(&self.physical);
        let mut caps = Vec::new();
        let mut layouts = Vec::new();
        let lighting = group(d, "lighting", "Lighting", "lightbulb");
        if self.host_control {
            lighting.settings.push(
                Setting::new("host_control", "Lighting set here", Kind::Bool)
                    .description(
                        "Takes the lighting over from the keyboard's own effects. Effects \
                         and key colours may only show while this is on.",
                    )
                    .default_value(false)
                    .widget(Widget::Switch)
                    .apply_mode(ApplyMode::OnSave),
            );
        }
        for z in &self.zones {
            let g = z.group();
            let has = |m: &str| z.modes.iter().any(|(n, ..)| *n == m);
            let colored: Vec<Value> = [lighting_modes::STATIC, lighting_modes::BREATHING]
                .into_iter()
                .filter(|m| has(m))
                .map(Value::from)
                .collect();
            let animated: Vec<Value> = [lighting_modes::BREATHING, lighting_modes::CYCLE]
                .into_iter()
                .filter(|m| has(m))
                .map(Value::from)
                .collect();
            let mut zone = Group::new(z.key.clone(), z.label.clone())
                .setting(
                    Setting::new(
                        "mode",
                        "Effect",
                        Kind::Enum {
                            options: z
                                .modes
                                .iter()
                                .map(|(m, ..)| {
                                    let label = match *m {
                                        lighting_modes::OFF => "Off",
                                        lighting_modes::STATIC => "Static",
                                        lighting_modes::BREATHING => "Breathing",
                                        _ => "Color cycle",
                                    };
                                    EnumOption::new(*m, label)
                                })
                                .collect(),
                        },
                    )
                    .default_value(lighting_modes::STATIC)
                    .apply_mode(ApplyMode::OnSave),
                )
                .setting(
                    Setting::new("color", "Color", Kind::color())
                        .default_value("#ffffff")
                        .apply_mode(ApplyMode::OnSave)
                        .visible_if(Cond::In {
                            key: format!("{g}.mode"),
                            values: colored,
                        }),
                );
            if !animated.is_empty() {
                let visible = Cond::In {
                    key: format!("{g}.mode"),
                    values: animated,
                };
                zone = zone
                    .setting(
                        Setting::new(
                            "period",
                            "Speed (period)",
                            Kind::int_with(1000, 20000, 100, Some(Unit::Ms)),
                        )
                        .default_value(5000)
                        .apply_mode(ApplyMode::OnSave)
                        .visible_if(visible.clone()),
                    )
                    .setting(
                        Setting::new(
                            "brightness",
                            "Brightness",
                            Kind::int_with(0, 100, 1, Some(Unit::Percent)),
                        )
                        .default_value(100)
                        .apply_mode(ApplyMode::OnSave)
                        .visible_if(visible),
                    );
            }
            lighting.groups.push(zone);
            caps.push(CapabilityRef::new(ids::LIGHTING_ZONE, 1).at(g));
        }
        if self.per_key != PerKey::None {
            let description = match self.per_key {
                PerKey::V2(_) => {
                    "Shown over a static keys effect, while the lighting is set here, until \
                     the effect is changed again."
                }
                _ => "Overrides the keys effect until the effect is changed again.",
            };
            lighting.groups.push(
                Group::new("per_key", "Per-key colors")
                    .description(description)
                    .setting(
                        Setting::new(
                            "colors",
                            "Key colors",
                            Kind::layout(KEYBOARD_LAYOUT, Kind::color()),
                        )
                        .default_value(json!({}))
                        .apply_mode(ApplyMode::OnSave),
                    )
                    .setting(
                        Setting::new(
                            "physical_layout",
                            "Keyboard shape",
                            Kind::options(Physical::OPTIONS),
                        )
                        .description(
                            "The keyboard cannot tell its shape. Automatic shows the keys of \
                         both ANSI and ISO boards.",
                        )
                        .default_value("auto"),
                    ),
            );
            layouts.push(models::keyboard_layout(physical, |k| self.offers(k)));
            caps.push(
                CapabilityRef::new(ids::LIGHTING_PER_KEY, 1)
                    .at("lighting.per_key")
                    .param("layout", KEYBOARD_LAYOUT),
            );
        }
        d.capabilities.extend(caps);
        d.layouts.extend(layouts);
    }

    fn apply(&self, cx: &Cx, changes: &Values, all: &Values, out: &mut Outcome) {
        if let Some(v) = changes.get(PHYSICAL_LAYOUT) {
            // Nothing goes to the device: only the keys the descriptor offers change.
            let next = v.as_str().and_then(Physical::parse).unwrap_or_default();
            let before = std::mem::replace(&mut *lock(&self.physical), next);
            out.descriptor_changed |= before != next;
            out.applied.push(PHYSICAL_LAYOUT.to_owned());
        }
        // Taken over first, so the effects below are shown.
        if self.host_control
            && let Some(v) = changes.get(HOST_CONTROL)
        {
            let on = v.as_bool().unwrap_or(false);
            out.record(HOST_CONTROL, rgb::set_software_control(cx.dev, on));
        }
        // Zones first: a keys-zone effect would override per-key colours.
        for zone in &self.zones {
            let prefix = format!("{}.", zone.group());
            let keys: Vec<&String> = changes.keys().filter(|k| k.starts_with(&prefix)).collect();
            if keys.is_empty() {
                continue;
            }
            match apply_zone(cx.dev, zone, all) {
                Ok(()) => keys.into_iter().for_each(|k| out.applied.push(k.clone())),
                Err(e) => {
                    let reason = e.to_string();
                    for k in keys {
                        out.record(k, Err(HidppError::Protocol(reason.clone())));
                    }
                    out.disconnected |= matches!(e, HidppError::Disconnected);
                }
            }
        }
        // Lit controls stay on top of whatever the settings wrote.
        let lit = lock(&self.lit);
        if let Some(colors) = changes.get(COLORS) {
            out.record(
                COLORS,
                apply_per_key(cx.dev, &self.per_key, Some(colors), &lit),
            );
        } else if !lit.is_empty()
            && changes.keys().any(|k| k.starts_with("lighting."))
            && let Err(e) = apply_per_key(cx.dev, &self.per_key, None, &lit)
        {
            tracing::debug!("lit controls not restored: {e}");
        }
    }

    fn read(&self, cx: &Cx, values: &mut Values) {
        if self.host_control
            && let Ok(on) = rgb::software_control(cx.dev)
        {
            values.insert(HOST_CONTROL.into(), json!(on));
        }
    }

    fn invoke(&self, cx: &Cx, action: &str, args: &Value, all: &Values) -> Option<Result<Value>> {
        if action != LIGHT {
            return None;
        }
        let run = || {
            let args: LightArgs = serde_json::from_value(args.clone())
                .map_err(|e| PluginError::Other(format!("bad arguments: {e}")))?;
            // An rgb light adapts every value to a colour.
            let color =
                args.value()
                    .map_err(PluginError::Other)?
                    .map(|v| match LightCaps::Rgb.adapt(v) {
                        LightValue::Color(c) => [c.r, c.g, c.b],
                        LightValue::Level(_) => [0; 3],
                    });
            self.light(cx.dev, &args.control, color, all)?;
            Ok(Value::Null)
        };
        Some(run())
    }
}
