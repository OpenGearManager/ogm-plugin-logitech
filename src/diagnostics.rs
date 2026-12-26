// SPDX-License-Identifier: MIT
//! What a device reports about itself, as JSON: the `diagnostics` device action.
//!
//! Only read-only functions are called. Features we have no handler for are listed with
//! their id, so a dump shows what a new model would need.

use ogm_hidpp::features::{self, FEATURE_SET};
use ogm_hidpp::{Device as Hidpp, Error};
use ogm_plugin_api::Value;
use serde_json::json;

/// Read-only getters worth having in a dump: `(feature, function, parameters, what)`.
const PROBES: &[(u16, u8, &[u8], &str)] = &[
    (0x0003, 0, &[], "firmware: entity count, unit id, model ids"),
    (0x0005, 2, &[], "device type"),
    (0x1000, 0, &[], "battery level status"),
    (0x1001, 0, &[], "battery voltage"),
    (0x1004, 0, &[], "unified battery capabilities"),
    (0x1004, 1, &[], "unified battery status"),
    (0x1982, 0, &[], "backlight state"),
    (0x2201, 1, &[0], "dpi list, sensor 0"),
    (0x4540, 0, &[], "keyboard layout"),
    (0x8060, 0, &[], "report rate list"),
    (0x8070, 0, &[], "colour led effects info"),
    (0x8071, 0, &[0xff, 0xff, 0x00], "rgb effects info"),
    (0x8081, 0, &[0x00, 0x00], "per-key v2 key bitmap, page 0"),
    (0x8081, 0, &[0x00, 0x01], "per-key v2 key bitmap, page 1"),
    (0x8081, 0, &[0x00, 0x02], "per-key v2 key bitmap, page 2"),
    (0x8100, 0, &[], "onboard profiles description"),
];

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn reply(r: Result<Vec<u8>, Error>) -> Value {
    match r {
        Ok(p) => json!({ "reply": hex(&p) }),
        Err(e) => json!({ "error": e.to_string() }),
    }
}

/// The dump. Never fails: what could not be read says why.
pub fn dump(dev: &Hidpp) -> Value {
    let protocol = match features::protocol_version(dev) {
        Ok((major, minor)) => json!(format!("{major}.{minor}")),
        Err(e) => json!({ "error": e.to_string() }),
    };
    let mut list = Vec::new();
    let mut error = None;
    match dev.call(FEATURE_SET, 0, &[]) {
        Ok(count) => {
            for index in 1..=count.first().copied().unwrap_or(0) {
                match dev.call(FEATURE_SET, 1, &[index]) {
                    // id (2), type flags (obsolete 0x80, hidden 0x40, internal 0x20), version.
                    Ok(p) if p.len() >= 4 => list.push(json!({
                        "index": index,
                        "id": format!("{:#06x}", u16::from_be_bytes([p[0], p[1]])),
                        "flags": format!("{:#04x}", p[2]),
                        "version": p[3],
                    })),
                    Ok(p) => list.push(json!({ "index": index, "reply": hex(&p) })),
                    Err(e) => list.push(json!({ "index": index, "error": e.to_string() })),
                }
            }
        }
        Err(e) => error = Some(e.to_string()),
    }
    let probes: Vec<Value> = PROBES
        .iter()
        .filter(|(feature, ..)| dev.has_feature(*feature).unwrap_or(false))
        .map(|(feature, function, params, what)| {
            let mut v = reply(dev.call(*feature, *function, params));
            v["feature"] = json!(format!("{feature:#06x}"));
            v["function"] = json!(function);
            v["what"] = json!(what);
            v
        })
        .collect();
    json!({
        "protocol": protocol,
        "name": features::device_name(dev).ok(),
        "device_index": format!("{:#04x}", dev.device_index()),
        "features": list,
        "features_error": error,
        "probes": probes,
    })
}
