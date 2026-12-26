// SPDX-License-Identifier: MIT
//! Logitech HID++ 2.0 driver plugin.
//!
//! Every Logitech HID interface that speaks HID++ is a device (on a cable or Bluetooth) or
//! a receiver with devices behind it. What a device can do comes from the features it
//! reports ([`features`]); [`models`] only has what a device cannot tell us. Protocol:
//! `ogm-hidpp`.

mod diagnostics;
mod driver;
mod features;
pub mod models;

use std::collections::BTreeMap;
use std::io;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ogm_hid::{HidInfo, HidIo};
use ogm_hidpp::features::{self as hidpp_features, DeviceKind};
use ogm_hidpp::{
    Bus, Device as Hidpp, REPORT_LONG, REPORT_SHORT, REPORT_VERY_LONG, Transport,
    WIRED_DEVICE_INDEX,
};
use ogm_plugin_api::schema::DeviceClass;
use ogm_plugin_api::{
    API_VERSION, Connection, Device, DeviceContext, DeviceId, DeviceInfo, Platform, Plugin,
    PluginContext, PluginError, PluginManifest, Result, UsbId, async_trait,
};

pub use driver::LogitechDevice;
use models::LOGITECH_VID;

pub const PLUGIN_ID: &str = "logitech";
/// HID++ uses Logitech's vendor-defined usage page: 0xFF00 on mice and receivers
/// (usages 1 = short, 2 = long reports).
pub const HIDPP_USAGE_PAGE: u16 = 0xFF00;
/// G keyboards (G810, G910, ...) use 0xFF43 (usages 0x0602 = long, 0x0604 = very long;
/// no short report).
pub const HIDPP_USAGE_PAGE_KEYBOARD: u16 = 0xFF43;

fn is_hidpp_page(page: u16) -> bool {
    page == HIDPP_USAGE_PAGE || page == HIDPP_USAGE_PAGE_KEYBOARD
}

/// HID++ report type of a collection, from its usage (low byte 1/2/4 on both pages).
fn report_for_usage(usage: u16) -> Option<u8> {
    match usage & 0xff {
        0x01 => Some(REPORT_SHORT),
        0x02 => Some(REPORT_LONG),
        0x04 => Some(REPORT_VERY_LONG),
        _ => None,
    }
}

/// Where devices come from; replaced by a simulation in tests.
pub trait Backend: Send + Sync + 'static {
    fn enumerate(&self) -> io::Result<Vec<HidInfo>>;
    /// Open the HID++ interface(s) of one device.
    fn open(&self, interfaces: &[HidInfo]) -> io::Result<Box<dyn Transport>>;
}

/// Real HID devices through `ogm-hid`.
pub struct HidBackend;

impl Backend for HidBackend {
    fn enumerate(&self) -> io::Result<Vec<HidInfo>> {
        ogm_hid::enumerate(Some(LOGITECH_VID))
    }

    fn open(&self, interfaces: &[HidInfo]) -> io::Result<Box<dyn Transport>> {
        // Windows lists each report collection as its own path; Linux lists every
        // collection of an interface with the same hidraw path. Open each path once and
        // remember which report types it carries.
        let mut paths: Vec<(String, Vec<u8>)> = Vec::new();
        for i in interfaces {
            let report = report_for_usage(i.usage);
            match paths.iter_mut().find(|(p, _)| *p == i.path) {
                Some((_, reports)) => reports.extend(report),
                None => paths.push((i.path.clone(), report.into_iter().collect())),
            }
        }
        let mut handles = Vec::new();
        for (path, reports) in paths {
            handles.push((reports, ogm_hid::open(&path)?));
        }
        Ok(Box::new(HidTransport { handles }))
    }
}

/// HID++ over one or more HID handles (one per report type on Windows).
struct HidTransport {
    /// Report types each handle carries; empty = unknown, accept any.
    handles: Vec<(Vec<u8>, Box<dyn HidIo>)>,
}

impl HidTransport {
    fn handle_for(&self, report_id: u8) -> Option<&dyn HidIo> {
        self.handles
            .iter()
            .find(|(r, _)| r.contains(&report_id))
            .or_else(|| self.handles.iter().find(|(r, _)| r.is_empty()))
            .map(|(_, h)| h.as_ref())
    }
}

impl Transport for HidTransport {
    fn write(&self, report: &[u8]) -> io::Result<()> {
        let id = report.first().copied().unwrap_or(0);
        self.handle_for(id)
            .ok_or_else(|| io::Error::new(io::ErrorKind::Unsupported, "no handle for report type"))?
            .write(report)
    }

    fn read(&self, buf: &mut [u8], timeout: Duration) -> io::Result<usize> {
        let per = timeout / self.handles.len().max(1) as u32;
        for (_, h) in &self.handles {
            let n = h.read(buf, per)?;
            if n > 0 {
                return Ok(n);
            }
        }
        Ok(0)
    }

    fn supports_report(&self, report_id: u8) -> bool {
        self.handle_for(report_id).is_some()
    }
}

/// How long a device may take to answer while we look for devices. Receivers answer for
/// empty and sleeping slots with an error, so this is only waited for on broken links.
const PROBE_TIMEOUT: Duration = Duration::from_millis(700);
/// Device indexes behind a receiver (Unifying and Bolt pair up to 6 devices).
const RECEIVER_SLOTS: std::ops::RangeInclusive<u8> = 1..=6;

/// The HID interfaces of one USB or Bluetooth device: `(product id, serial, interface)`.
type LinkKey = (u16, String, i32);

/// One device we can open.
#[derive(Clone)]
struct Found {
    info: DeviceInfo,
    index: u8,
    class: DeviceClass,
}

/// What a device says about itself.
#[derive(Debug, Clone, Default)]
struct Identity {
    name: Option<String>,
    kind: Option<DeviceKind>,
    unit_id: Option<[u8; 4]>,
}

fn identify(dev: &Hidpp) -> Identity {
    Identity {
        name: hidpp_features::device_name(dev)
            .ok()
            .filter(|n| !n.is_empty()),
        kind: hidpp_features::device_kind(dev).ok(),
        unit_id: hidpp_features::device_ids(dev).ok().and_then(|i| i.unit_id),
    }
}

/// An open HID++ link (kept open while its interfaces exist) and the devices on it.
struct Link {
    bus: Arc<Bus>,
    interfaces: Vec<HidInfo>,
    /// Devices are behind it at indexes 1..; they come and go as they wake and sleep.
    receiver: bool,
    devices: Vec<(u8, Identity)>,
}

impl Link {
    fn open(backend: &dyn Backend, interfaces: Vec<HidInfo>) -> io::Result<Link> {
        let bus = Bus::new(backend.open(&interfaces)?);
        let direct = bus.device(WIRED_DEVICE_INDEX).with_timeout(PROBE_TIMEOUT);
        let mut link = Link {
            bus,
            interfaces,
            receiver: false,
            devices: Vec::new(),
        };
        match hidpp_features::protocol_version(&direct) {
            Ok((major, _)) if major >= 2 => {
                link.devices.push((WIRED_DEVICE_INDEX, identify(&direct)))
            }
            // A receiver (or an old HID++ 1.0 device, which then has nothing behind it).
            Ok(_) => link.receiver = true,
            Err(e) => tracing::debug!(path = %link.interfaces[0].path, "no HID++ answer: {e}"),
        }
        Ok(link)
    }

    /// Look again at which receiver slots answer. A slot keeps its identity while it does.
    fn rescan(&mut self) {
        if !self.receiver {
            return;
        }
        let mut now = Vec::new();
        for index in RECEIVER_SLOTS {
            let dev = self.bus.device(index).with_timeout(PROBE_TIMEOUT);
            if !matches!(hidpp_features::protocol_version(&dev), Ok((major, _)) if major >= 2) {
                continue;
            }
            let known = self.devices.iter().find(|(i, _)| *i == index);
            now.push((
                index,
                known.map_or_else(|| identify(&dev), |(_, id)| id.clone()),
            ));
        }
        self.devices = now;
    }
}

fn class_of(kind: Option<DeviceKind>) -> Option<DeviceClass> {
    Some(match kind? {
        DeviceKind::Keyboard | DeviceKind::Numpad => DeviceClass::Keyboard,
        DeviceKind::Mouse | DeviceKind::Trackpad | DeviceKind::Trackball => DeviceClass::Mouse,
        DeviceKind::Headset => DeviceClass::Headset,
        DeviceKind::Other(_) => DeviceClass::Other,
    })
}

/// A model key from a device name: `MX Master 3S` → `mx-master-3s`.
fn slug(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    out.trim_end_matches('-').to_owned()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The open links; scanned on a blocking thread.
struct Links {
    backend: Arc<dyn Backend>,
    links: Mutex<BTreeMap<LinkKey, Link>>,
}

pub struct LogitechPlugin {
    links: Arc<Links>,
    found: Mutex<Vec<(Found, Arc<Bus>)>>,
}

impl LogitechPlugin {
    pub fn new() -> Self {
        Self::with_backend(Arc::new(HidBackend))
    }

    pub fn with_backend(backend: Arc<dyn Backend>) -> Self {
        Self {
            links: Arc::new(Links {
                backend,
                links: Mutex::new(BTreeMap::new()),
            }),
            found: Mutex::new(Vec::new()),
        }
    }
}

impl Links {
    /// Open new links, drop gone ones, and list the devices on all of them. Blocking.
    fn scan(&self) -> io::Result<Vec<(Found, Arc<Bus>)>> {
        let groups = group_interfaces(self.backend.enumerate()?);
        let mut links = self.links.lock().unwrap_or_else(|e| e.into_inner());
        links.retain(|key, link| groups.contains_key(key) && !link.bus.is_disconnected());
        for (key, interfaces) in &groups {
            if links.contains_key(key) {
                continue;
            }
            match Link::open(self.backend.as_ref(), interfaces.clone()) {
                Ok(link) => {
                    links.insert(key.clone(), link);
                }
                Err(e) => tracing::debug!(path = %interfaces[0].path, "cannot open: {e}"),
            }
        }
        let mut found = Vec::new();
        let mut per_model: BTreeMap<String, usize> = BTreeMap::new();
        let mut units: Vec<[u8; 4]> = Vec::new();
        // Devices on a cable first: one that is also seen through a receiver (or as the
        // kernel's per-device node of a receiver) is listed once.
        let mut order: Vec<&LinkKey> = links.keys().collect();
        order.sort_by_key(|key| links[*key].receiver);
        let order: Vec<LinkKey> = order.into_iter().cloned().collect();
        for key in order {
            let link = links.get_mut(&key).expect("listed");
            link.rescan();
            let (pid, serial, _) = &key;
            for (index, identity) in &link.devices {
                if let Some(unit) = identity.unit_id {
                    if units.contains(&unit) {
                        continue;
                    }
                    units.push(unit);
                }
                // The table knows the product id of the device, not of a receiver.
                let known = models::model(*pid).filter(|_| !link.receiver);
                let name = known
                    .map(|m| m.name.to_owned())
                    .or_else(|| identity.name.clone())
                    .unwrap_or_else(|| format!("Logitech device {pid:04x}"));
                let model = known.map_or_else(|| slug(&name), |m| m.key.to_owned());
                let n = per_model.entry(model.clone()).or_default();
                let instance = match (&identity.unit_id, link.receiver) {
                    (_, false) if !serial.is_empty() => serial.clone(),
                    (_, false) => n.to_string(),
                    (Some(unit), true) => hex(unit),
                    (None, true) => format!("{pid:04x}-{index}"),
                };
                *n += 1;
                let class = class_of(identity.kind)
                    .or(known.map(|m| m.class))
                    .unwrap_or_default();
                let info = DeviceInfo {
                    id: DeviceId::new(PLUGIN_ID, &model, &instance),
                    plugin: PLUGIN_ID.into(),
                    model,
                    name,
                    vendor: "Logitech".into(),
                    class,
                    serial: (!serial.is_empty() && !link.receiver)
                        .then(|| serial.clone())
                        .or_else(|| identity.unit_id.map(|u| hex(&u))),
                    connection: Connection::Usb {
                        vendor_id: LOGITECH_VID,
                        product_id: *pid,
                        path: link.interfaces.first().map(|i| i.path.clone()),
                    },
                };
                found.push((
                    Found {
                        info,
                        index: *index,
                        class,
                    },
                    link.bus.clone(),
                ));
            }
        }
        found.sort_by(|a, b| a.0.info.id.as_str().cmp(b.0.info.id.as_str()));
        Ok(found)
    }
}

impl Default for LogitechPlugin {
    fn default() -> Self {
        Self::new()
    }
}

// The plugin library's entry point (docs/PLUGINS.md of ogm-sdk).
ogm_plugin_sdk::export_plugin!(LogitechPlugin);

/// Group the HID++ collections of Logitech devices by device.
fn group_interfaces(infos: Vec<HidInfo>) -> BTreeMap<LinkKey, Vec<HidInfo>> {
    let mut groups: BTreeMap<LinkKey, Vec<HidInfo>> = BTreeMap::new();
    for i in infos {
        if i.vendor_id != LOGITECH_VID || !is_hidpp_page(i.usage_page) {
            continue;
        }
        let serial = i.serial.clone().unwrap_or_default();
        groups
            .entry((i.product_id, serial, i.interface))
            .or_default()
            .push(i);
    }
    for interfaces in groups.values_mut() {
        interfaces.sort_by(|a, b| a.path.cmp(&b.path));
    }
    groups
}

#[async_trait]
impl Plugin for LogitechPlugin {
    fn manifest(&self) -> PluginManifest {
        PluginManifest {
            id: PLUGIN_ID.into(),
            name: "Logitech (HID++)".into(),
            version: env!("CARGO_PKG_VERSION").into(),
            license: "MIT".into(),
            description: "Logitech HID++ 2.0 mice, keyboards and headsets, on a cable, \
                          Bluetooth or a receiver: whatever the device reports it can do"
                .into(),
            platforms: vec![Platform::Linux, Platform::Windows],
            usb_ids: vec![UsbId::vendor(LOGITECH_VID)],
            api_version: API_VERSION,
            kinds: vec![ogm_plugin_api::PluginKind::Driver],
        }
    }

    async fn discover(&self, _ctx: &PluginContext) -> Result<Vec<DeviceInfo>> {
        let this = self.links.clone();
        let found = match tokio::task::spawn_blocking(move || this.scan()).await {
            Ok(Ok(f)) => f,
            Ok(Err(e)) if e.kind() == io::ErrorKind::Unsupported => return Ok(vec![]),
            Ok(Err(e)) => return Err(e.into()),
            Err(e) => return Err(PluginError::Other(e.to_string())),
        };
        let infos = found.iter().map(|(f, _)| f.info.clone()).collect();
        *self.found.lock().unwrap_or_else(|e| e.into_inner()) = found;
        Ok(infos)
    }

    async fn open(&self, info: &DeviceInfo, ctx: DeviceContext) -> Result<Box<dyn Device>> {
        let (found, bus) = self
            .found
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .find(|(f, _)| f.info.id == info.id)
            .cloned()
            .ok_or_else(|| PluginError::NotFound(info.id.to_string()))?;
        let device = tokio::task::spawn_blocking(move || {
            LogitechDevice::open_blocking(found.info, bus.device(found.index), found.class, ctx)
        })
        .await
        .map_err(|e| PluginError::Other(e.to_string()))??;
        Ok(Box::new(device))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(path: &str, pid: u16, page: u16, usage: u16) -> HidInfo {
        HidInfo {
            path: path.into(),
            vendor_id: LOGITECH_VID,
            product_id: pid,
            serial: None,
            product: None,
            usage_page: page,
            usage,
            interface: 1,
        }
    }

    #[test]
    fn keyboards_on_page_ff43_are_found() {
        // Windows: one path per collection. G910 has no short-report collection.
        let found = group_interfaces(vec![
            info("win/g502-short", 0xc332, 0xFF00, 0x0001),
            info("win/g502-long", 0xc332, 0xFF00, 0x0002),
            info("win/g910-kbd", 0xc335, 0x0001, 0x0006),
            info("win/g910-long", 0xc335, 0xFF43, 0x0602),
            info("win/g910-vlong", 0xc335, 0xFF43, 0x0604),
        ]);
        let groups: Vec<_> = found.iter().map(|(k, f)| (k.0, f.len())).collect();
        assert_eq!(groups, [(0xc332, 2), (0xc335, 2)]);
    }

    #[test]
    fn model_keys_from_names() {
        assert_eq!(slug("MX Master 3S"), "mx-master-3s");
        assert_eq!(slug("  G915 TKL (LIGHTSPEED) "), "g915-tkl-lightspeed");
    }

    #[test]
    fn report_types_from_usage() {
        assert_eq!(report_for_usage(0x0001), Some(REPORT_SHORT));
        assert_eq!(report_for_usage(0x0602), Some(REPORT_LONG));
        assert_eq!(report_for_usage(0x0604), Some(REPORT_VERY_LONG));
        assert_eq!(report_for_usage(0x0006), None);
    }
}
