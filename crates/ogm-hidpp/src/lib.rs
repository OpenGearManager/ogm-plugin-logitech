// SPDX-License-Identifier: MIT
//! Logitech HID++ 2.0, transport-agnostic.
//!
//! Protocol facts follow libratbag (MIT, `src/hidpp20.c`) and, for facts only, Solaar
//! (GPL-2.0) and g810-led (GPL-3.0); no code from the GPL projects is used.
//! See `docs/protocols/logitech-hidpp.md` and `docs/REFERENCES.md`.
//!
//! [`Device`] runs a reader thread that matches responses to requests and forwards
//! everything else (key events, ...) to a notification callback. Feature modules are thin
//! functions over [`Device::call`].

mod device;
pub mod features;
mod report;
#[cfg(feature = "sim")]
pub mod sim;

pub use device::{Bus, Device, Error, REQUEST_TIMEOUT, SW_ID, Transport};
pub use report::{
    ERROR_HIDPP10, ERROR_HIDPP20, REPORT_LONG, REPORT_SHORT, REPORT_VERY_LONG, Report, error_name,
    report_len,
};

/// Device index of a device connected directly (USB cable), not through a receiver.
pub const WIRED_DEVICE_INDEX: u8 = 0xFF;
