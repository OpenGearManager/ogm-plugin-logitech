// SPDX-License-Identifier: MIT
//! HID++ report framing.
//!
//! ```text
//! byte 0  report id   0x10 short (7 bytes) | 0x11 long (20) | 0x12 very long (64)
//! byte 1  device index (0xFF = wired device)
//! byte 2  sub id      = feature index (HID++ 2.0); 0x8F / 0xFF = error
//! byte 3  address     = function << 4 | software id
//! 4..     parameters (big-endian values)
//! ```
//!
//! Error reports: `sub id` is 0xFF (2.0) or 0x8F (1.0), `address` carries the original
//! sub id, `params[0]` the original address and `params[1]` the error code.

pub const REPORT_SHORT: u8 = 0x10;
pub const REPORT_LONG: u8 = 0x11;
pub const REPORT_VERY_LONG: u8 = 0x12;
pub const ERROR_HIDPP10: u8 = 0x8F;
pub const ERROR_HIDPP20: u8 = 0xFF;

/// Total length of a report, including the report id.
pub const fn report_len(report_id: u8) -> Option<usize> {
    match report_id {
        REPORT_SHORT => Some(7),
        REPORT_LONG => Some(20),
        REPORT_VERY_LONG => Some(64),
        _ => None,
    }
}

/// Human name of a HID++ 2.0 error code.
pub fn error_name(code: u8) -> &'static str {
    match code {
        0x00 => "no error",
        0x01 => "unknown",
        0x02 => "invalid argument",
        0x03 => "out of range",
        0x04 => "hardware error",
        0x05 => "internal error",
        0x06 => "invalid feature index",
        0x07 => "invalid function",
        0x08 => "busy",
        0x09 => "unsupported",
        _ => "undocumented",
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    pub report_id: u8,
    pub device_index: u8,
    pub sub_id: u8,
    pub address: u8,
    pub params: Vec<u8>,
}

impl Report {
    /// Build a request; `params` is zero-padded to the report length.
    pub fn request(
        report_id: u8,
        device_index: u8,
        feature_index: u8,
        function: u8,
        sw_id: u8,
        params: &[u8],
    ) -> Report {
        let len = report_len(report_id).expect("valid report id") - 4;
        let mut p = params.to_vec();
        p.resize(len, 0);
        Report {
            report_id,
            device_index,
            sub_id: feature_index,
            address: (function << 4) | (sw_id & 0x0F),
            params: p,
        }
    }

    pub fn feature_index(&self) -> u8 {
        self.sub_id
    }

    pub fn function(&self) -> u8 {
        self.address >> 4
    }

    pub fn sw_id(&self) -> u8 {
        self.address & 0x0F
    }

    pub fn encode(&self) -> Vec<u8> {
        let len = report_len(self.report_id).unwrap_or(4 + self.params.len());
        let mut v = vec![self.report_id, self.device_index, self.sub_id, self.address];
        v.extend_from_slice(&self.params);
        v.resize(len, 0);
        v
    }

    /// Parse one input report. Returns `None` for non-HID++ reports or short reads.
    pub fn decode(buf: &[u8]) -> Option<Report> {
        let len = report_len(*buf.first()?)?;
        if buf.len() < len {
            return None;
        }
        Some(Report {
            report_id: buf[0],
            device_index: buf[1],
            sub_id: buf[2],
            address: buf[3],
            params: buf[4..len].to_vec(),
        })
    }

    /// For error reports: `(original sub id, original address, error code)`.
    pub fn error_info(&self) -> Option<(u8, u8, u8)> {
        if self.sub_id == ERROR_HIDPP20 || self.sub_id == ERROR_HIDPP10 {
            Some((self.address, *self.params.first()?, *self.params.get(1)?))
        } else {
            None
        }
    }
}

pub(crate) fn be16(b: &[u8], at: usize) -> u16 {
    match (b.get(at), b.get(at + 1)) {
        (Some(h), Some(l)) => u16::from_be_bytes([*h, *l]),
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encode_decode() {
        let r = Report::request(REPORT_SHORT, 0xFF, 0x00, 0x0, 0x0B, &[0x22, 0x01]);
        let raw = r.encode();
        assert_eq!(raw, vec![0x10, 0xFF, 0x00, 0x0B, 0x22, 0x01, 0x00]);
        assert_eq!(Report::decode(&raw), Some(r));

        let long = Report::request(REPORT_LONG, 0xFF, 0x07, 0x3, 0x0B, &[1; 13]);
        assert_eq!(long.encode().len(), 20);
        assert_eq!(long.function(), 3);
        assert_eq!(long.sw_id(), 0x0B);

        assert_eq!(Report::decode(&[0x01, 2, 3]), None);
        assert_eq!(Report::decode(&[0x11, 0xFF, 0x00]), None);
    }

    #[test]
    fn error_report() {
        let raw = [
            0x11, 0xFF, 0xFF, 0x05, 0x3B, 0x02, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
        ];
        let r = Report::decode(&raw).unwrap();
        assert_eq!(r.error_info(), Some((0x05, 0x3B, 0x02)));
        assert_eq!(error_name(0x02), "invalid argument");
    }
}
