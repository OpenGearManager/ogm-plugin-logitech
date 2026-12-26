# Logitech HID++ 2.0 (as implemented in `crates/ogm-hidpp`)

Status: implemented against a simulation; **not yet verified on hardware**.
Sources: libratbag `src/hidpp20.c`, `src/hidpp20.h` (MIT, commit `f77322f`, used for protocol
logic), Solaar `lib/logitech_receiver/hidpp20.py` (GPL-2.0, commit `e7304c4`, facts only),
g810-led `src/classes/Keyboard.cpp` (GPL-3.0, commit `efa3c35`, facts only).

## Framing

| Byte | Meaning |
|---|---|
| 0 | report id: `0x10` short (7 B), `0x11` long (20 B), `0x12` very long (64 B) |
| 1 | device index (`0xFF` = wired) |
| 2 | feature index (sub id); `0xFF` (2.0) / `0x8F` (1.0) = error |
| 3 | `function << 4 \| software id` (we use sw id `0xB`; kernel `0x1`, libratbag `0x8`) |
| 4.. | parameters, big-endian |

- Error report: byte 3 = original feature index, params[0] = original byte 3, params[1] = code.
- Devices answer short requests with long reports.
- Device-initiated events (G-keys, ...) use software id 0.
- HID++ lives on a vendor usage page: `0xFF00` on mice/receivers (usage 1 = short,
  2 = long), `0xFF43` on G keyboards such as the G810/G910 (usage `0x0602` = long,
  `0x0604` = very long; **no short report**, so requests go out as long reports).
  Source: OpenRGB's Logitech detectors (GPL-2.0, facts only).
- Windows exposes each report type as its own HID collection/path; Linux lists every
  collection of an interface with the same hidraw path. The plugin opens each path once
  and routes reports by the collection's usage.
- The G910 was missing on Windows (2026-12-12) because only `0xFF00` was accepted.

## Devices and links (generic driver)

- Every HID interface of vendor `046d` with a HID++ collection is a *link*: no product id
  list. The plugin keeps a link open while its interfaces exist.
- Index `0xFF` answers `getProtocolVersion` with 2.0 or higher: a device on a cable or
  Bluetooth. It answers with a HID++ 1.0 error: a receiver (Unifying, Bolt, Lightspeed,
  Nano). Its slots 1–6 are pinged on every scan; a slot that answers with HID++ 2.0 is a
  device, an empty or sleeping slot answers with a HID++ 1.0 error (no timeout).
- Name: `0x0005`; device type (`0x0005` function 2) gives the class; the unit id (`0x0003`
  function 0, bytes 1–4) identifies a device over every transport, so one that is seen
  twice (cable and receiver, or the Linux kernel's per-device node of a receiver) is listed
  once. Device ids: `logitech:<slug of the name>:<usb serial | n | unit id>`; the four
  models in `models.rs` keep their old keys.
- A handler per feature group (`src/features`) builds the descriptor.
  Features without a handler are named in state `unsupported_features`; the device action
  `diagnostics` returns the feature list and raw replies of read-only getters.
- HID++ 1.0 devices (old mice and keyboards behind Unifying) are not supported.

## Keyboard shape

The G910 layout was ANSI only. Setting `lighting.per_key.physical_layout`: `ansi`, `iso`
(adds HID usages `0x64` and `0x32`, ISO Enter, drops `0x31`) or `auto` (default: the ANSI
block plus both ISO keys, so every key can be addressed). Feature `0x4540` returns a HID
country code (Solaar); it is in the diagnostics dump but not mapped to a shape yet.

## Features used

| Id | Name | Functions used |
|---|---|---|
| `0x0000` | Root | 0 getFeature(id) → index; 1 getProtocolVersion |
| `0x0001` | Feature set | 0 count; 1 featureId(index) |
| `0x0005` | Device name | 0 length; 1 chunk(offset) |
| `0x2201` | Adjustable DPI | 0 sensorCount; 1 dpiList(sensor) — u16 list, `0xE000+step` = range step; 2 getDpi → (current, default); 3 setDpi(sensor, dpi) |
| `0x8060` | Report rate | 0 list → bitmap (bit n = n+1 ms); 1 get; 2 set(ms) |
| `0x8070` | Color LED effects | 0 info → zone count; 1 zoneInfo(zone) → location, effect count; 2 effectInfo(zone, i) → effect id; 3 setZoneEffect(zone, **effect index**, 10 param bytes, persist) |
| `0x8080` | Per-key lighting (G910 era) | 3 setKeys([0, group, 0, n, (code, r, g, b)…]); 5 commit. Groups: 0x01 keys (HID usages), 0x04 G-keys, 0x10 logo |
| `0x8010` | G-keys | 2 software control on/off; event: bitmask, bit 0 = G1 |
| `0x8020` | M-keys | 1 set LEDs (bitmask); event: bitmask |
| `0x8030` | MR key | 0 set LED; event: bitmask |
| `0x8100` | Onboard profiles | 2 getMode (1 onboard, 2 host); 4 currentProfile (read-only for now) |

Added with the generic driver; byte layouts from Solaar (`hidpp20.py`,
`settings_templates.py`, read 2026-12-15) and the kernel's `hid-logitech-hidpp.c`, facts
only, **none verified on hardware**:

| Id | Name | Functions used | Exposed as |
|---|---|---|---|
| `0x0003` | Device information | 0 → unit id (bytes 1–4), model id (7–12) | identity |
| `0x0005` | Device name | 2 → type (0 keyboard, 2 numpad, 3 mouse, 4 trackpad, 5 trackball, 8 headset) | class |
| `0x1000` | Battery status | 0 → level %, next level, status (1, 2, 4 = charging); event 0 same | `ogm.battery` |
| `0x1001` | Battery voltage | 0 → mV (2), flags (bit 7 = external power); % from a Li-ion curve | `ogm.battery`, `battery_voltage` |
| `0x1004` | Unified battery | 1 → state of charge %, level bits (8 full, 4 good, 2 low, 1 critical), charging (1, 2); event 0 same | `ogm.battery` |
| `0x1814` | Change host | 0 → host count, current; 1 set(host), **no reply** | action `switch_host`, state `host` |
| `0x1b04` | Reprogrammable controls v4 | 0 count; 1 info(i) → cid, task, flags (0x20 divertable, 0x80 virtual); 3 setReporting(cid, bit 0 divert + bit 1 valid, remap 0); event 0 → up to 4 held cids | `ogm.controls` (`button_<cid>`), switches `buttons.*` |
| `0x2110` / `0x2111` | SmartShift (enhanced) | get 0 / 1 → mode, threshold; set 1 / 2 (mode 0 = keep, threshold 1–49, `0xFF` = always ratchet) | `ogm.pointer.wheel` `smart_shift` |
| `0x2121` | Hi-res wheel | 0 caps (byte 1 bit 3 = invert); 1 getMode; 2 setMode: bit 0 diverted, bit 1 hi-res, bit 2 invert | `ogm.pointer.wheel` |
| `0x2150` | Thumb wheel | 1 get → divert, invert; 2 set | `ogm.pointer.wheel` `thumb_invert` |
| `0x40a0` / `0x40a2` | Fn inversion | 0 get (byte 0 bit 0); 1 set | `keyboard.fn_swap` |
| `0x8061` | Extended report rate | 1 → bitmap; 2 → index; 3 set(index); index 0–6 = 125 Hz … 8 kHz | `ogm.pointer.report_rate` |
| `0x8100` | Onboard profiles | 1 setMode (1 onboard, 2 host) | `profiles.mode` |
| `0x0000` | Root | 0 getFeature → index, type, **version** (byte 2; libratbag `hidpp_root_get_feature`) | gates `0x1982` level and delays |
| `0x8071` | RGB effects | 0 info `(ff, ff, 0)` → zone count (byte 2), caps (5–6); 0 `(zone, ff, 0)` → location (2–3), effect count (4); 0 `(zone, i, 0)` → zone, i, effect id (2–3), caps, period; 1 set `(zone, effect index, 10 param bytes, 0x01)`; 5 software control: `01 03 04` take, `01 00 00` give back, get = reply byte 1 (3 = host) | `ogm.lighting.zone` per zone (same settings as `0x8070`), `lighting.host_control` |
| `0x8081` | Per-key lighting v2 | 0 `(0, page)` pages 0–2 → key bitmap in bytes 2–15 (bit i = key id i, ids 1–254); 1 setKeys, up to four `(id, r, g, b)`; 7 frame end `(0)` | `ogm.lighting.per_key` (same `lighting.per_key.colors`; only reported keys in the layout) |
| `0x1982` | Backlight 2 | 0 get → (little-endian) enabled, options, supported, effects (2), level, delays hands out / hands in / powered (2 each, 5 s units); 1 set `(enabled, options, 0xff = effect unchanged, level, 3 delays)`; 2 → level count | `keyboard.backlight`, `keyboard.backlight_level`, `keyboard.backlight_hands_out` / `_hands_in` / `_powered` |

Sources for the three lighting features, read 2026-12-15 (raw files, facts only):
Solaar master `lib/logitech_receiver/settings_templates.py` (`RGBControl`,
`RGBEffectSetting`, `LEDZoneSetting.setup`, `PerKeyLighting`, `Backlight2*`),
`hidpp20.py` (`LEDEffects`, `LEDEffectSetting`, `LEDZoneInfo`, `RGBEffectsInfo`,
`Backlight`), `rgb_power.py` (`SW_ACTIVE`, `SW_RELEASE`, `_push_static_effect`),
`special_keys.py` (`KEYCODES`); libratbag master `src/hidpp20.c` (0x8071 function
numbers: 0 info, 1 set cluster effect, 5 software control; MIT); OpenRGB master
`Controllers/LogitechController/LogitechG915Controller/LogitechG915Controller.cpp`
(GPL-2.0, facts only: the same function numbers for 0x8071 1 and 5 and 0x8081 1, 6, 7, and
the set request `(zone, effect, params…, byte 12 = 0x01)`).

- `0x8071`: effect ids and the 10 parameter bytes are those of `0x8070` (Solaar uses one
  table for both). Breathing is effect `0x0A` only: `0x8071` pulse (`0x02`) has a speed byte
  where our `0x8070` pulse has a period, so it is not offered. Zone effects cannot be read
  back (Solaar has no read function for them); the settings keep what was last applied.
  `lighting.host_control` (default off, read from the device) takes the lighting with
  function 5; Solaar and OpenRGB both do so before writing effects, so effects may not show
  without it. Solaar also switches onboard profiles to host mode when it takes control:
  here that is the separate `profiles.mode` setting.
- `0x8081` key ids (Solaar `KEYCODES`): A = 1 … KP . = 96, Menu = 98, modifiers 104–111,
  G1–G5 = 180–184, logo = 210. Over HID usages: usage − 3 for `0x04`–`0x66`, usage − 120
  for `0xE0`–`0xE7` (`models::v2_key_id`). Only keys in the device's bitmap are offered.
  Solaar's per-key colours show only over a static keys effect while it holds software
  control; it also has a range update (5) and one-colour-many-keys update (6), not used.
- `0x1982` modes: `options` bits 3–4. Solaar offers off (enabled = 0), automatic (mode 1,
  when supported bit `0x08`), manual (mode 3, when bit `0x20`), and plain "enabled" when
  neither temporary (`0x10`), automatic nor manual is supported. Its class-level choice
  list says manual = 2, but the choices it builds per device and the write path use 3:
  we use 3. Here "on" is offered whenever neither automatic nor manual is (so also for
  temporary-only devices; it keeps the mode bits). The level is written only in manual
  mode (else 0), as Solaar does. Level count and delays only from feature version 3
  (Solaar's `min_version`). Delays are offered 5–600 s in 5 s steps.

Not implemented, wire facts not confirmed: `0x2202` extended DPI, `0x6501` gestures,
onboard profile editing. Not used although seen: `0x8071` functions 2–4 and 6–8
(multi-LED pattern, NV config, LED bin info, sync, power mode: layouts not read), `0x8081`
functions 5 and 6, `0x1982` effects field (written as `0xff`, no change).

### `0x8070` effect parameters (10 bytes after zone + effect index)

| Effect id | Name | Layout |
|---|---|---|
| `0x00` | off | – |
| `0x01` | static | `r g b ramp` |
| `0x02` | pulse (G910 "breathing") | `r g b period(2)` |
| `0x03` | cycle | `_ _ _ _ _ period(2) intensity` |
| `0x0A` | breathing | `r g b period(2) waveform intensity` |

Intensity: 1–99 %, 0 = 100 %. Byte 12 of the request = persist (store on device).

Important: `setZoneEffect` takes the zone's **effect index** (position in its effect
list), not the effect id (Solaar `LEDEffectSetting.to_bytes`; g810-led's G910 values
off=0, color=1, breathing=2 match the index). libratbag passes the effect id; it only uses
this path for devices without `0x8100`.

## How OGM exposes the macro keys (`ogm.controls`)

- G1–G9, M1–M3 and MR are controls `g1`.. `g9`, `m1`.. `m3`, `mr` (layout `macro_keys`)
  with a `press` part, from the `0x8010` / `0x8020` / `0x8030` bitmask events (down and up
  on each bit change). G-keys report only while `controls.gkeys_software` is on.
- With per-key lighting `0x8080` G1–G9 also have a `light` (rgb) part (not with `0x8081`:
  G-key colours there are only the configured per-key ones): `control.light`
  writes that key (group `0x04`, code = G number) and commits. It is transient: not saved,
  shown over the configured per-key colour, and written again after the driver rewrites
  the frame (per-key colours applied, keys effect changed). Released (no colour), the key
  gets its configured per-key colour back; without one the keys effect is set again and the
  configured colours and other lit keys are written over it.

## Open points (need hardware)

- Everything in "Added with the generic driver" above.
- Diverted buttons (`0x1b04`) are diverted until the device restarts; they are not
  diverted again when a device behind a receiver wakes up.
- Receivers are scanned by pinging slots: a sleeping device is listed when it wakes and a
  scan runs. Pairing and receiver notifications (`0x41`) are not used.

- G502 Proteus Spectrum has onboard profiles (`0x8100`). libratbag configures such devices
  through profile memory, not through `0x2201`/`0x8070` directly. Whether direct writes
  stick in onboard mode, or the device must be switched to host mode, has to be tested.
- G-key / M-key event layouts are inferred (bitmask, bit 0 = first key).
- Whether setting the keys effect clears per-key colours (assumed, hence the rewrite after
  it) and whether G-keys belong to the keys zone.
- G910 indicator LEDs (caps lock etc.) use a different feature index in g810-led; not supported.
- `0x8071`: meaning of request byte 12 (`0x01`; Solaar's comment calls its write
  "non-persistent"), so whether effects survive a power cycle; software control flags
  (Solaar `0x04`, OpenRGB `0x07`); whether effects show without software control; whether
  software control must be given back (we never do it by ourselves) and what the firmware
  does with idle dimming while the host has it (Solaar runs its own dimming then).
- `0x8081`: id of the backslash key (Solaar gives it the id of `]`, 45; we use 46 by
  the HID usage rule), the ISO key `0x64` (97, not in Solaar's table), Pause (69, which
  Solaar names "PASTE"); whether frame end is needed after each write; reply bytes 0–1 of
  the bitmap pages (ignored).
- `0x1982`: behaviour of mode 2 / temporary; whether level writes need manual mode on
  every model.
