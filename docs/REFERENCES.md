# References

Every external project, spec or document consulted for this plugin is listed here.

Usage column:
- **dep**: used as a library dependency
- **code**: code ported or adapted (license must be compatible with the target crate)
- **facts**: read only for protocol facts / behavior; no code copied
- **idea**: design inspiration only

License status: ✅ verified from the repo's LICENSE file (commit noted) · ⚠ unverified (check before relying on it).

| Project | URL | License | Usage | Notes |
|---|---|---|---|---|
| libratbag (HID++ driver) | https://github.com/libratbag/libratbag | MIT ✅ (`f77322f`) | facts | `src/hidpp20.c/.h`: framing, request/error matching, 0x2201, 0x8060, 0x8070, 0x8100 → `crates/ogm-hidpp` |
| Solaar | https://github.com/pwr-Solaar/Solaar | GPL-2.0 ✅ (`e7304c4`) | facts | Feature ids; 0x8070 uses effect *index*; LED param offsets |
| g810-led | https://github.com/MatMoul/g810-led | GPL-3.0 ✅ (`efa3c35`) | facts | G910: per-key groups/commit, G/M/MR key functions, effect order, PIDs c32b/c335 |
| OpenRGB (Logitech detectors) | https://gitlab.com/CalcProgrammer1/OpenRGB | GPL-2.0 ⚠ | facts | G keyboards expose HID++ on usage page `0xFF43` (interface 1). Not re-checked against a pinned commit yet |
| Linux kernel `hid-logitech-hidpp.c` | https://github.com/torvalds/linux/blob/master/drivers/hid/hid-logitech-hidpp.c | GPL-2.0 ⚠ | facts | `0x2121` mode bits, `0x1b04` divert, read 2026-12-15 |
| Logitech HID++ docs (published by Logitech) | via Solaar/libratbag links | n/a | facts | Official feature specs (partial) |
