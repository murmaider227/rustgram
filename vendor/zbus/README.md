# zbus 5.19.0 with the repair of RUSTSEC-2026-0724

The source of [zbus](https://github.com/z-galaxy/zbus) 5.19.0 as published on crates.io (MIT license, see `LICENSE`),
without its tests, examples and benches.

**Why it is here.** One message with an unknown header field or flag made zbus stop reading, and notifications, tray and
file dialogs on Linux went silent until the program was started again
([RUSTSEC-2026-0724](https://rustsec.org/advisories/RUSTSEC-2026-0724)). The repair was published only for zbus 6, while
eframe, ashpd and ksni still need zbus 5.

**What is changed.** Unknown header fields and flags are ignored, as the D-Bus specification asks:
`src/message/field_code.rs`, `src/message/fields.rs`, `src/message/header.rs`. The test is
`crates/tg-platform/src/linux/bus_message_tests.rs`.

**When it goes.** As soon as eframe (accesskit_unix, atspi), ashpd and ksni use zbus 6.9 or newer: remove this folder and
the `[patch.crates-io]` entry in `Cargo.toml`.
