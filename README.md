# ogm-plugin-logitech

Logitech mice, keyboards and headsets for
[OpenGearManager](https://github.com/OpenGearManager/OpenGearManager) (OGM), through their HID++ 2.0
protocol: on a cable, Bluetooth or a receiver.

It asks each device what it can do. Written for the G502 Proteus Spectrum and the G910 Orion
Spectrum: DPI, report rate, lighting, per-key colours, G and M keys as controls for actions (with
their lights). Not tried on hardware yet. Protocol notes:
[docs/protocols/logitech-hidpp.md](docs/protocols/logitech-hidpp.md).

## Install

The Linux packages of OGM have this plugin. Otherwise copy the library of a
[release](https://github.com/OpenGearManager/ogm-plugin-logitech/releases) into OGM's plugin folder
(`~/.local/share/ogm/plugins`, on Windows `%APPDATA%\ogm\data\plugins`) and restart the daemon. `ogm plugins` lists
what was loaded.

## Development

This repository follows [ogm-plugin-template](https://github.com/OpenGearManager/ogm-plugin-template),
which explains its files, CI and releases. How plugins work:
[ogm-sdk](https://github.com/OpenGearManager/ogm-sdk), docs/PLUGINS.md.

```sh
cargo test --workspace
cargo build --release
```

`crates/ogm-hidpp` is the protocol, without a transport, and has simulated devices for tests
(feature `sim`).

## License

MIT, see [LICENSE](LICENSE).
