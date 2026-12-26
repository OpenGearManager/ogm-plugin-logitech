// SPDX-License-Identifier: MIT
//! Known models and static data the device cannot report (names, key layouts).
//! Everything else is discovered from the device's HID++ features.

use ogm_plugin_api::schema::{DeviceClass, DeviceLayout, LayoutKey};

pub const LOGITECH_VID: u16 = 0x046d;

#[derive(Debug, Clone, Copy)]
pub struct Model {
    pub product_id: u16,
    /// Stable model key used in device ids and config file names.
    pub key: &'static str,
    pub name: &'static str,
    pub class: DeviceClass,
    /// Tested on real hardware by the project.
    pub verified: bool,
}

pub const MODELS: &[Model] = &[
    Model {
        product_id: 0xc332,
        key: "g502-proteus-spectrum",
        name: "G502 Proteus Spectrum",
        class: DeviceClass::Mouse,
        verified: false,
    },
    Model {
        product_id: 0xc08b,
        key: "g502-hero",
        name: "G502 HERO",
        class: DeviceClass::Mouse,
        verified: false,
    },
    Model {
        product_id: 0xc335,
        key: "g910-orion-spectrum",
        name: "G910 Orion Spectrum",
        class: DeviceClass::Keyboard,
        verified: false,
    },
    Model {
        product_id: 0xc32b,
        key: "g910-orion-spark",
        name: "G910 Orion Spark",
        class: DeviceClass::Keyboard,
        verified: false,
    },
];

pub fn model(product_id: u16) -> Option<&'static Model> {
    MODELS.iter().find(|m| m.product_id == product_id)
}

/// Group of a per-key lighting key (HID++ 0x8080).
pub const GROUP_KEYS: u8 = 0x01;
pub const GROUP_GKEYS: u8 = 0x04;
pub const GROUP_LOGO: u8 = 0x10;

/// One key of the full-size keyboard layout: id, label, lighting group and code, position.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Key {
    pub id: &'static str,
    pub label: &'static str,
    pub group: u8,
    pub code: u8,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

const fn k(id: &'static str, label: &'static str, code: u8, x: f32, y: f32, w: f32) -> Key {
    Key {
        id,
        label,
        group: GROUP_KEYS,
        code,
        x,
        y,
        w,
        h: 1.0,
    }
}

/// Physical shape of the alphanumeric block. The device does not tell us (HID++ feature
/// 0x4540 would, where present; its values are not mapped yet), so the user can choose.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Physical {
    /// Not known: every key of both shapes is offered (see [`keyboard_keys`]).
    #[default]
    Auto,
    Ansi,
    Iso,
}

impl Physical {
    pub const OPTIONS: [(&'static str, &'static str); 3] = [
        ("auto", "Automatic (all keys)"),
        ("ansi", "ANSI"),
        ("iso", "ISO"),
    ];

    pub fn parse(s: &str) -> Option<Physical> {
        match s {
            "auto" => Some(Physical::Auto),
            "ansi" => Some(Physical::Ansi),
            "iso" => Some(Physical::Iso),
            _ => None,
        }
    }
}

/// ISO-only keys: next to the left Shift (HID usage 0x64) and left of Enter (0x32).
const ISO_BACKSLASH: Key = k("intl_backslash", "<", 0x64, 2.75, 4.5, 1.0);
const ISO_HASH: Key = k("non_us_hash", "#", 0x32, 14.25, 3.5, 1.0);

/// The keys of a full-size keyboard with the G910 extras, in the given shape.
///
/// `Auto` is the ANSI block plus both ISO-only keys (left Shift and Enter shortened to make
/// room), so every key of either shape can be addressed; it has every key id there is.
pub fn keyboard_keys(physical: Physical) -> Vec<Key> {
    let mut keys = G910_KEYS.to_vec();
    if physical == Physical::Ansi {
        return keys;
    }
    for key in &mut keys {
        match (key.id, physical) {
            ("left_shift", _) => key.w = 1.25,
            // ISO Enter spans two rows; as a rectangle, its right 1.25 units.
            ("enter", Physical::Iso) => {
                (key.x, key.y, key.w, key.h) = (15.25, 2.5, 1.25, 2.0);
            }
            ("enter", _) => (key.x, key.w) = (15.25, 1.25),
            _ => {}
        }
    }
    if physical == Physical::Iso {
        keys.retain(|k| k.id != "backslash");
    }
    keys.extend([ISO_HASH, ISO_BACKSLASH]);
    keys
}

/// A key by id, whatever the shape.
pub fn key(id: &str) -> Option<Key> {
    keyboard_keys(Physical::Auto)
        .into_iter()
        .find(|k| k.id == id)
}

/// G910 full-size ANSI layout. Main block starts at x = 1.5 (G1–G5 column on the left).
/// Codes are USB HID keyboard usages (group 0x01); G-keys and logo use their own groups.
pub const G910_KEYS: &[Key] = &[
    // G-keys and logo.
    Key {
        id: "logo",
        label: "Logo",
        group: GROUP_LOGO,
        code: 0x01,
        x: 0.0,
        y: 0.0,
        w: 1.0,
        h: 1.0,
    },
    Key {
        id: "g1",
        label: "G1",
        group: GROUP_GKEYS,
        code: 0x01,
        x: 0.0,
        y: 1.5,
        w: 1.0,
        h: 1.0,
    },
    Key {
        id: "g2",
        label: "G2",
        group: GROUP_GKEYS,
        code: 0x02,
        x: 0.0,
        y: 2.5,
        w: 1.0,
        h: 1.0,
    },
    Key {
        id: "g3",
        label: "G3",
        group: GROUP_GKEYS,
        code: 0x03,
        x: 0.0,
        y: 3.5,
        w: 1.0,
        h: 1.0,
    },
    Key {
        id: "g4",
        label: "G4",
        group: GROUP_GKEYS,
        code: 0x04,
        x: 0.0,
        y: 4.5,
        w: 1.0,
        h: 1.0,
    },
    Key {
        id: "g5",
        label: "G5",
        group: GROUP_GKEYS,
        code: 0x05,
        x: 0.0,
        y: 5.5,
        w: 1.0,
        h: 1.0,
    },
    Key {
        id: "g6",
        label: "G6",
        group: GROUP_GKEYS,
        code: 0x06,
        x: 5.5,
        y: -1.25,
        w: 1.0,
        h: 1.0,
    },
    Key {
        id: "g7",
        label: "G7",
        group: GROUP_GKEYS,
        code: 0x07,
        x: 6.5,
        y: -1.25,
        w: 1.0,
        h: 1.0,
    },
    Key {
        id: "g8",
        label: "G8",
        group: GROUP_GKEYS,
        code: 0x08,
        x: 7.5,
        y: -1.25,
        w: 1.0,
        h: 1.0,
    },
    Key {
        id: "g9",
        label: "G9",
        group: GROUP_GKEYS,
        code: 0x09,
        x: 8.5,
        y: -1.25,
        w: 1.0,
        h: 1.0,
    },
    // Function row.
    k("esc", "Esc", 0x29, 1.5, 0.0, 1.0),
    k("f1", "F1", 0x3a, 3.5, 0.0, 1.0),
    k("f2", "F2", 0x3b, 4.5, 0.0, 1.0),
    k("f3", "F3", 0x3c, 5.5, 0.0, 1.0),
    k("f4", "F4", 0x3d, 6.5, 0.0, 1.0),
    k("f5", "F5", 0x3e, 8.0, 0.0, 1.0),
    k("f6", "F6", 0x3f, 9.0, 0.0, 1.0),
    k("f7", "F7", 0x40, 10.0, 0.0, 1.0),
    k("f8", "F8", 0x41, 11.0, 0.0, 1.0),
    k("f9", "F9", 0x42, 12.5, 0.0, 1.0),
    k("f10", "F10", 0x43, 13.5, 0.0, 1.0),
    k("f11", "F11", 0x44, 14.5, 0.0, 1.0),
    k("f12", "F12", 0x45, 15.5, 0.0, 1.0),
    k("print_screen", "PrtSc", 0x46, 16.75, 0.0, 1.0),
    k("scroll_lock", "ScrLk", 0x47, 17.75, 0.0, 1.0),
    k("pause", "Pause", 0x48, 18.75, 0.0, 1.0),
    // Number row.
    k("grave", "`", 0x35, 1.5, 1.5, 1.0),
    k("1", "1", 0x1e, 2.5, 1.5, 1.0),
    k("2", "2", 0x1f, 3.5, 1.5, 1.0),
    k("3", "3", 0x20, 4.5, 1.5, 1.0),
    k("4", "4", 0x21, 5.5, 1.5, 1.0),
    k("5", "5", 0x22, 6.5, 1.5, 1.0),
    k("6", "6", 0x23, 7.5, 1.5, 1.0),
    k("7", "7", 0x24, 8.5, 1.5, 1.0),
    k("8", "8", 0x25, 9.5, 1.5, 1.0),
    k("9", "9", 0x26, 10.5, 1.5, 1.0),
    k("0", "0", 0x27, 11.5, 1.5, 1.0),
    k("minus", "-", 0x2d, 12.5, 1.5, 1.0),
    k("equal", "=", 0x2e, 13.5, 1.5, 1.0),
    k("backspace", "Backspace", 0x2a, 14.5, 1.5, 2.0),
    k("insert", "Ins", 0x49, 16.75, 1.5, 1.0),
    k("home", "Home", 0x4a, 17.75, 1.5, 1.0),
    k("page_up", "PgUp", 0x4b, 18.75, 1.5, 1.0),
    k("num_lock", "Num", 0x53, 20.0, 1.5, 1.0),
    k("kp_slash", "/", 0x54, 21.0, 1.5, 1.0),
    k("kp_asterisk", "*", 0x55, 22.0, 1.5, 1.0),
    k("kp_minus", "-", 0x56, 23.0, 1.5, 1.0),
    // Top letter row.
    k("tab", "Tab", 0x2b, 1.5, 2.5, 1.5),
    k("q", "Q", 0x14, 3.0, 2.5, 1.0),
    k("w", "W", 0x1a, 4.0, 2.5, 1.0),
    k("e", "E", 0x08, 5.0, 2.5, 1.0),
    k("r", "R", 0x15, 6.0, 2.5, 1.0),
    k("t", "T", 0x17, 7.0, 2.5, 1.0),
    k("y", "Y", 0x1c, 8.0, 2.5, 1.0),
    k("u", "U", 0x18, 9.0, 2.5, 1.0),
    k("i", "I", 0x0c, 10.0, 2.5, 1.0),
    k("o", "O", 0x12, 11.0, 2.5, 1.0),
    k("p", "P", 0x13, 12.0, 2.5, 1.0),
    k("left_bracket", "[", 0x2f, 13.0, 2.5, 1.0),
    k("right_bracket", "]", 0x30, 14.0, 2.5, 1.0),
    k("backslash", "\\", 0x31, 15.0, 2.5, 1.5),
    k("delete", "Del", 0x4c, 16.75, 2.5, 1.0),
    k("end", "End", 0x4d, 17.75, 2.5, 1.0),
    k("page_down", "PgDn", 0x4e, 18.75, 2.5, 1.0),
    k("kp_7", "7", 0x5f, 20.0, 2.5, 1.0),
    k("kp_8", "8", 0x60, 21.0, 2.5, 1.0),
    k("kp_9", "9", 0x61, 22.0, 2.5, 1.0),
    Key {
        id: "kp_plus",
        label: "+",
        group: GROUP_KEYS,
        code: 0x57,
        x: 23.0,
        y: 2.5,
        w: 1.0,
        h: 2.0,
    },
    // Home row.
    k("caps_lock", "Caps", 0x39, 1.5, 3.5, 1.75),
    k("a", "A", 0x04, 3.25, 3.5, 1.0),
    k("s", "S", 0x16, 4.25, 3.5, 1.0),
    k("d", "D", 0x07, 5.25, 3.5, 1.0),
    k("f", "F", 0x09, 6.25, 3.5, 1.0),
    k("g", "G", 0x0a, 7.25, 3.5, 1.0),
    k("h", "H", 0x0b, 8.25, 3.5, 1.0),
    k("j", "J", 0x0d, 9.25, 3.5, 1.0),
    k("k", "K", 0x0e, 10.25, 3.5, 1.0),
    k("l", "L", 0x0f, 11.25, 3.5, 1.0),
    k("semicolon", ";", 0x33, 12.25, 3.5, 1.0),
    k("quote", "'", 0x34, 13.25, 3.5, 1.0),
    k("enter", "Enter", 0x28, 14.25, 3.5, 2.25),
    k("kp_4", "4", 0x5c, 20.0, 3.5, 1.0),
    k("kp_5", "5", 0x5d, 21.0, 3.5, 1.0),
    k("kp_6", "6", 0x5e, 22.0, 3.5, 1.0),
    // Bottom letter row.
    k("left_shift", "Shift", 0xe1, 1.5, 4.5, 2.25),
    k("z", "Z", 0x1d, 3.75, 4.5, 1.0),
    k("x", "X", 0x1b, 4.75, 4.5, 1.0),
    k("c", "C", 0x06, 5.75, 4.5, 1.0),
    k("v", "V", 0x19, 6.75, 4.5, 1.0),
    k("b", "B", 0x05, 7.75, 4.5, 1.0),
    k("n", "N", 0x11, 8.75, 4.5, 1.0),
    k("m", "M", 0x10, 9.75, 4.5, 1.0),
    k("comma", ",", 0x36, 10.75, 4.5, 1.0),
    k("period", ".", 0x37, 11.75, 4.5, 1.0),
    k("slash", "/", 0x38, 12.75, 4.5, 1.0),
    k("right_shift", "Shift", 0xe5, 13.75, 4.5, 2.75),
    k("up", "↑", 0x52, 17.75, 4.5, 1.0),
    k("kp_1", "1", 0x59, 20.0, 4.5, 1.0),
    k("kp_2", "2", 0x5a, 21.0, 4.5, 1.0),
    k("kp_3", "3", 0x5b, 22.0, 4.5, 1.0),
    Key {
        id: "kp_enter",
        label: "Enter",
        group: GROUP_KEYS,
        code: 0x58,
        x: 23.0,
        y: 4.5,
        w: 1.0,
        h: 2.0,
    },
    // Space row.
    k("left_ctrl", "Ctrl", 0xe0, 1.5, 5.5, 1.25),
    k("left_meta", "Win", 0xe3, 2.75, 5.5, 1.25),
    k("left_alt", "Alt", 0xe2, 4.0, 5.5, 1.25),
    k("space", "Space", 0x2c, 5.25, 5.5, 6.25),
    k("right_alt", "Alt", 0xe6, 11.5, 5.5, 1.25),
    k("right_meta", "Win", 0xe7, 12.75, 5.5, 1.25),
    k("menu", "Menu", 0x65, 14.0, 5.5, 1.25),
    k("right_ctrl", "Ctrl", 0xe4, 15.25, 5.5, 1.25),
    k("left", "←", 0x50, 16.75, 5.5, 1.0),
    k("down", "↓", 0x51, 17.75, 5.5, 1.0),
    k("right", "→", 0x4f, 18.75, 5.5, 1.0),
    k("kp_0", "0", 0x62, 20.0, 5.5, 2.0),
    k("kp_period", ".", 0x63, 22.0, 5.5, 1.0),
];

pub const KEYBOARD_LAYOUT: &str = "keyboard";
pub const MACRO_KEYS_LAYOUT: &str = "macro_keys";

/// Key id of a key in per-key lighting v2 (0x8081). From the key table of Solaar's
/// `special_keys.KEYCODES` (facts only): A = 1 … KP . = 96, Menu = 98, LeftCtrl = 104 …
/// RightMeta = 111, G1–G5 = 180–184, logo = 210. Over HID usages that is usage − 3 for
/// 0x04..=0x66 and usage − 120 for the modifiers; ids the table lists without a key here
/// (media keys, light key) are left out, as are G6–G9 (not in the table).
pub fn v2_key_id(key: &Key) -> Option<u8> {
    match (key.group, key.code) {
        (GROUP_KEYS, c @ 0x04..=0x66) => Some(c - 3),
        (GROUP_KEYS, c @ 0xe0..=0xe7) => Some(c - 120),
        (GROUP_GKEYS, c @ 1..=5) => Some(179 + c),
        (GROUP_LOGO, _) => Some(210),
        _ => None,
    }
}

/// The keys of `physical` that `keep` keeps, at non-negative coordinates (G6–G9 sit above
/// the function row).
pub fn keyboard_layout(physical: Physical, keep: impl Fn(&Key) -> bool) -> DeviceLayout {
    let all: Vec<Key> = keyboard_keys(physical).into_iter().filter(keep).collect();
    let min_y = all.iter().map(|k| k.y).fold(0.0, f32::min);
    let keys: Vec<LayoutKey> = all
        .iter()
        .map(|k| LayoutKey::new(k.id, k.x, k.y - min_y, k.w, k.h).label(k.label))
        .collect();
    let width = keys.iter().map(|k| k.x + k.w).fold(0.0, f32::max);
    let height = keys.iter().map(|k| k.y + k.h).fold(0.0, f32::max);
    DeviceLayout {
        id: KEYBOARD_LAYOUT.into(),
        width,
        height,
        keys,
    }
}

/// Layout of the macro keys (G1–G9, M1–M3, MR), which are `ogm.controls` controls.
pub fn macro_keys_layout(gkeys: bool, mkeys: bool, mr: bool) -> DeviceLayout {
    let mut keys = Vec::new();
    if mkeys {
        for i in 0..3 {
            keys.push(
                LayoutKey::new(format!("m{}", i + 1), i as f32, 0.0, 1.0, 1.0)
                    .label(format!("M{}", i + 1)),
            );
        }
    }
    if mr {
        keys.push(LayoutKey::new("mr", 3.0, 0.0, 1.0, 1.0).label("MR"));
    }
    if gkeys {
        for i in 0..9 {
            keys.push(
                LayoutKey::new(format!("g{}", i + 1), i as f32, 1.0, 1.0, 1.0)
                    .label(format!("G{}", i + 1)),
            );
        }
    }
    DeviceLayout {
        id: MACRO_KEYS_LAYOUT.into(),
        width: 9.0,
        height: 2.0,
        keys,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(p: Physical) -> Vec<&'static str> {
        keyboard_keys(p).iter().map(|k| k.id).collect()
    }

    fn overlaps(keys: &[Key]) -> Vec<(&'static str, &'static str)> {
        let mut out = Vec::new();
        for (i, a) in keys.iter().enumerate() {
            for b in &keys[i + 1..] {
                let e = 1e-3;
                if a.x + a.w > b.x + e
                    && b.x + b.w > a.x + e
                    && a.y + a.h > b.y + e
                    && b.y + b.h > a.y + e
                {
                    out.push((a.id, b.id));
                }
            }
        }
        out
    }

    #[test]
    fn shapes() {
        let (ansi, iso, auto) = (ids(Physical::Ansi), ids(Physical::Iso), ids(Physical::Auto));
        assert!(!ansi.contains(&"intl_backslash") && ansi.contains(&"backslash"));
        assert!(iso.contains(&"intl_backslash") && iso.contains(&"non_us_hash"));
        assert!(!iso.contains(&"backslash"));
        // Auto has every key of both.
        assert!(ansi.iter().chain(&iso).all(|id| auto.contains(id)));
        assert_eq!(key("intl_backslash").map(|k| k.code), Some(0x64));
        assert_eq!(key("non_us_hash").map(|k| k.code), Some(0x32));
        for p in [Physical::Ansi, Physical::Iso, Physical::Auto] {
            let keys = keyboard_keys(p);
            assert_eq!(overlaps(&keys), [], "{p:?}");
            // Ids and (group, code) pairs are unique.
            let mut seen: Vec<_> = keys.iter().map(|k| k.id).collect();
            seen.sort_unstable();
            seen.dedup();
            assert_eq!(seen.len(), keys.len());
            let mut codes: Vec<_> = keys.iter().map(|k| (k.group, k.code)).collect();
            codes.sort_unstable();
            codes.dedup();
            assert_eq!(codes.len(), keys.len());
            // 0x8081 ids are unique too.
            let mut v2: Vec<_> = keys.iter().filter_map(v2_key_id).collect();
            let mapped = v2.len();
            v2.sort_unstable();
            v2.dedup();
            assert_eq!(v2.len(), mapped);
        }
    }

    #[test]
    fn v2_ids() {
        // Spot checks against Solaar's table.
        let id = |k: &str| key(k).and_then(|k| v2_key_id(&k));
        assert_eq!(id("a"), Some(1));
        assert_eq!(id("enter"), Some(37));
        assert_eq!(id("f1"), Some(55));
        assert_eq!(id("kp_period"), Some(96));
        assert_eq!(id("menu"), Some(98));
        assert_eq!(id("left_ctrl"), Some(104));
        assert_eq!(id("right_meta"), Some(111));
        assert_eq!(id("g5"), Some(184));
        assert_eq!(id("logo"), Some(210));
        assert_eq!(id("g6"), None);
    }
}
