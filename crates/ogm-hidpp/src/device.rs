// SPDX-License-Identifier: MIT
use std::collections::HashMap;
use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::Duration;

use crate::report::{REPORT_LONG, REPORT_SHORT, REPORT_VERY_LONG, Report, error_name, report_len};

/// Software id put into every request so responses can be told apart from other programs
/// (the kernel uses 0x1, libratbag 0x8).
pub const SW_ID: u8 = 0x0B;
pub const REQUEST_TIMEOUT: Duration = Duration::from_secs(2);
const READ_POLL: Duration = Duration::from_millis(50);

/// Raw report I/O. `write` gets a full report (report id first); `read` returns one input
/// report, 0 bytes on timeout.
pub trait Transport: Send + Sync + 'static {
    fn write(&self, report: &[u8]) -> io::Result<()>;
    fn read(&self, buf: &mut [u8], timeout: Duration) -> io::Result<usize>;
    /// Whether this transport can send the given report id (Windows exposes short, long and
    /// very long reports as separate collections).
    fn supports_report(&self, _report_id: u8) -> bool {
        true
    }
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("i/o error: {0}")]
    Io(#[from] io::Error),
    #[error("timeout waiting for the device")]
    Timeout,
    #[error("device error {code:#04x} ({})", error_name(*code))]
    Device { code: u8 },
    #[error("feature {0:#06x} not supported by the device")]
    Unsupported(u16),
    #[error("device disconnected")]
    Disconnected,
    #[error("request too long ({0} bytes of parameters)")]
    TooLong(usize),
    #[error("unexpected response: {0}")]
    Protocol(String),
}

type NotifyFn = Arc<dyn Fn(&Report) + Send + Sync>;

struct Pending {
    index: u8,
    sub_id: u8,
    address: u8,
    tx: mpsc::Sender<Result<Report, Error>>,
}

struct Inner {
    transport: Box<dyn Transport>,
    pending: Mutex<Option<Pending>>,
    request_lock: Mutex<()>,
    /// Notification callbacks by device index.
    notify: Mutex<HashMap<u8, NotifyFn>>,
    stop: AtomicBool,
    disconnected: AtomicBool,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// One HID++ link: a transport and the thread reading it. Devices behind a receiver share
/// one bus and differ by device index; a device on a cable or Bluetooth has its own bus and
/// index [`crate::WIRED_DEVICE_INDEX`].
pub struct Bus {
    inner: Arc<Inner>,
    reader: Mutex<Option<JoinHandle<()>>>,
}

impl Bus {
    /// Start reading the transport.
    pub fn new(transport: Box<dyn Transport>) -> Arc<Bus> {
        let inner = Arc::new(Inner {
            transport,
            pending: Mutex::new(None),
            request_lock: Mutex::new(()),
            notify: Mutex::new(HashMap::new()),
            stop: AtomicBool::new(false),
            disconnected: AtomicBool::new(false),
        });
        let reader_inner = inner.clone();
        let reader = std::thread::Builder::new()
            .name("hidpp-reader".into())
            .spawn(move || read_loop(&reader_inner))
            .expect("spawn reader thread");
        Arc::new(Bus {
            inner,
            reader: Mutex::new(Some(reader)),
        })
    }

    /// The device at `index` on this bus.
    pub fn device(self: &Arc<Bus>, index: u8) -> Device {
        Device {
            bus: self.clone(),
            index,
            features: Mutex::new(HashMap::new()),
            timeout: REQUEST_TIMEOUT,
            listening: AtomicBool::new(false),
        }
    }

    pub fn is_disconnected(&self) -> bool {
        self.inner.disconnected.load(Ordering::SeqCst)
    }

    /// One request and its response, matched by device index, sub id and address.
    fn transact(&self, req: &Report, timeout: Duration) -> Result<Vec<u8>, Error> {
        if self.is_disconnected() {
            return Err(Error::Disconnected);
        }
        let _one_at_a_time = lock(&self.inner.request_lock);
        let (tx, rx) = mpsc::channel();
        *lock(&self.inner.pending) = Some(Pending {
            index: req.device_index,
            sub_id: req.sub_id,
            address: req.address,
            tx,
        });
        let result = match self.inner.transport.write(&req.encode()) {
            Err(e) => Err(Error::Io(e)),
            Ok(()) => match rx.recv_timeout(timeout) {
                Ok(r) => r.map(|rep| rep.params),
                Err(mpsc::RecvTimeoutError::Timeout) => Err(Error::Timeout),
                Err(mpsc::RecvTimeoutError::Disconnected) => Err(Error::Disconnected),
            },
        };
        *lock(&self.inner.pending) = None;
        result
    }

    /// Send a request nobody answers (the device leaves, e.g. to another host).
    fn send(&self, req: &Report) -> Result<(), Error> {
        if self.is_disconnected() {
            return Err(Error::Disconnected);
        }
        let _one_at_a_time = lock(&self.inner.request_lock);
        self.inner.transport.write(&req.encode()).map_err(Error::Io)
    }

    /// Read a HID++ 1.0 register of the device at `index` (a receiver is `0xFF`): `long`
    /// registers answer with 16 bytes, short ones with 3.
    pub fn read_register(
        &self,
        index: u8,
        register: u8,
        long: bool,
        params: &[u8],
    ) -> Result<Vec<u8>, Error> {
        self.register(index, if long { 0x83 } else { 0x81 }, register, params)
    }

    /// Write a short HID++ 1.0 register (3 bytes).
    pub fn write_register(&self, index: u8, register: u8, params: &[u8]) -> Result<(), Error> {
        self.register(index, 0x80, register, params).map(|_| ())
    }

    fn register(
        &self,
        index: u8,
        sub_id: u8,
        register: u8,
        params: &[u8],
    ) -> Result<Vec<u8>, Error> {
        if params.len() > 3 {
            return Err(Error::TooLong(params.len()));
        }
        let report_id = if self.inner.transport.supports_report(REPORT_SHORT) {
            REPORT_SHORT
        } else {
            REPORT_LONG
        };
        let mut p = params.to_vec();
        p.resize(report_len(report_id).expect("valid report id") - 4, 0);
        let req = Report {
            report_id,
            device_index: index,
            sub_id,
            address: register,
            params: p,
        };
        self.transact(&req, REQUEST_TIMEOUT)
    }
}

impl Drop for Bus {
    fn drop(&mut self) {
        self.inner.stop.store(true, Ordering::SeqCst);
        if let Some(r) = lock(&self.reader).take() {
            let _ = r.join();
        }
    }
}

/// One HID++ 2.0 device: one device index on a [`Bus`].
pub struct Device {
    bus: Arc<Bus>,
    index: u8,
    features: Mutex<HashMap<u16, Option<u8>>>,
    timeout: Duration,
    /// This handle set the notification callback of its index (and removes it when dropped).
    listening: AtomicBool,
}

impl Device {
    /// A device alone on its transport. Spawns the bus reader thread.
    pub fn new(transport: Box<dyn Transport>, device_index: u8) -> Device {
        Bus::new(transport).device(device_index)
    }

    /// Wait this long for responses instead of [`REQUEST_TIMEOUT`] (probing receiver slots).
    pub fn with_timeout(mut self, timeout: Duration) -> Device {
        self.timeout = timeout;
        self
    }

    pub fn bus(&self) -> &Arc<Bus> {
        &self.bus
    }

    pub fn device_index(&self) -> u8 {
        self.index
    }

    pub fn is_disconnected(&self) -> bool {
        self.bus.is_disconnected()
    }

    /// Receive reports that are not responses to our requests (key events, ...).
    pub fn on_notification(&self, f: impl Fn(&Report) + Send + Sync + 'static) {
        lock(&self.bus.inner.notify).insert(self.index, Arc::new(f));
        self.listening.store(true, Ordering::SeqCst);
    }

    /// Send a request to a feature index and return the response parameters. Picks the
    /// smallest report type that fits and the transport supports.
    pub fn request(
        &self,
        feature_index: u8,
        function: u8,
        params: &[u8],
    ) -> Result<Vec<u8>, Error> {
        let t = &self.bus.inner.transport;
        let report_id = [REPORT_SHORT, REPORT_LONG, REPORT_VERY_LONG]
            .into_iter()
            .find(|id| {
                report_len(*id).is_some_and(|l| params.len() <= l - 4) && t.supports_report(*id)
            })
            .ok_or(Error::TooLong(params.len()))?;
        self.request_report(report_id, feature_index, function, params)
    }

    /// Like [`Device::request`] with an explicit report type.
    pub fn request_report(
        &self,
        report_id: u8,
        feature_index: u8,
        function: u8,
        params: &[u8],
    ) -> Result<Vec<u8>, Error> {
        let max = report_len(report_id).ok_or_else(|| Error::Protocol("bad report id".into()))? - 4;
        if params.len() > max {
            return Err(Error::TooLong(params.len()));
        }
        let req = Report::request(
            report_id,
            self.index,
            feature_index,
            function,
            SW_ID,
            params,
        );
        self.bus.transact(&req, self.timeout)
    }

    /// Feature index of a feature id, `None` if the device does not have it. Cached.
    pub fn feature_index(&self, feature: u16) -> Result<Option<u8>, Error> {
        if feature == crate::features::ROOT {
            return Ok(Some(0));
        }
        if let Some(cached) = lock(&self.features).get(&feature) {
            return Ok(*cached);
        }
        let [hi, lo] = feature.to_be_bytes();
        let index = match self.request(0, 0, &[hi, lo]) {
            Ok(p) => Some(p[0]).filter(|i| *i != 0),
            // Some firmwares answer "invalid argument" instead of index 0.
            Err(Error::Device { .. }) => None,
            Err(e) => return Err(e),
        };
        lock(&self.features).insert(feature, index);
        Ok(index)
    }

    pub fn has_feature(&self, feature: u16) -> Result<bool, Error> {
        Ok(self.feature_index(feature)?.is_some())
    }

    /// Call a function of a feature by feature id.
    pub fn call(&self, feature: u16, function: u8, params: &[u8]) -> Result<Vec<u8>, Error> {
        let index = self
            .feature_index(feature)?
            .ok_or(Error::Unsupported(feature))?;
        self.request(index, function, params)
    }

    /// Call a function that is not answered.
    pub fn call_no_reply(&self, feature: u16, function: u8, params: &[u8]) -> Result<(), Error> {
        let index = self
            .feature_index(feature)?
            .ok_or(Error::Unsupported(feature))?;
        let report_id =
            if self.bus.inner.transport.supports_report(REPORT_SHORT) && params.len() <= 3 {
                REPORT_SHORT
            } else {
                REPORT_LONG
            };
        self.bus.send(&Report::request(
            report_id, self.index, index, function, SW_ID, params,
        ))
    }

    /// Call with an explicit report type (some features need long / very long reports).
    pub fn call_report(
        &self,
        report_id: u8,
        feature: u16,
        function: u8,
        params: &[u8],
    ) -> Result<Vec<u8>, Error> {
        let index = self
            .feature_index(feature)?
            .ok_or(Error::Unsupported(feature))?;
        self.request_report(report_id, index, function, params)
    }
}

impl Drop for Device {
    fn drop(&mut self) {
        if self.listening.load(Ordering::SeqCst) {
            lock(&self.bus.inner.notify).remove(&self.index);
        }
    }
}

fn read_loop(inner: &Inner) {
    let mut buf = [0u8; 64];
    while !inner.stop.load(Ordering::SeqCst) {
        match inner.transport.read(&mut buf, READ_POLL) {
            Ok(0) => continue,
            Ok(n) => handle(inner, &buf[..n]),
            Err(e) => {
                tracing::debug!("hidpp: read failed, device gone: {e}");
                inner.disconnected.store(true, Ordering::SeqCst);
                if let Some(p) = lock(&inner.pending).take() {
                    let _ = p.tx.send(Err(Error::Disconnected));
                }
                break;
            }
        }
    }
}

fn handle(inner: &Inner, raw: &[u8]) {
    let Some(report) = Report::decode(raw) else {
        return;
    };
    {
        let mut pending = lock(&inner.pending);
        if let Some(p) = pending.as_ref().filter(|p| p.index == report.device_index) {
            if report.sub_id == p.sub_id && report.address == p.address {
                let p = pending.take().expect("checked");
                let _ = p.tx.send(Ok(report));
                return;
            }
            if let Some((sub, addr, code)) = report.error_info()
                && sub == p.sub_id
                && addr == p.address
            {
                let p = pending.take().expect("checked");
                let _ = p.tx.send(Err(Error::Device { code }));
                return;
            }
        }
    }
    // Device-initiated events use software id 0; anything else is a response (to another
    // program, or a late one to us) and not a notification.
    if report.error_info().is_some() || report.sw_id() != 0 {
        return;
    }
    let notify = lock(&inner.notify).get(&report.device_index).cloned();
    if let Some(f) = notify {
        f(&report);
    }
}
