<div align="center">

<img src="assets/icon.svg" width="96" height="96" alt="Rustgram">

# Rustgram

**An unofficial Telegram desktop client for Windows and Linux, written entirely in Rust.**

Its own MTProto protocol, encryption, sync and interface. No TDLib, no Qt, no C++.

[**Download**](https://github.com/murmaider227/rustgram/releases) · [Supported systems](#supported-systems) · [What works](#what-works) · [Code signing policy](#code-signing-policy) · [Privacy](docs/PRIVACY.md)

[![Latest release](https://img.shields.io/github/v/release/murmaider227/rustgram?include_prereleases&label=release)](https://github.com/murmaider227/rustgram/releases)
[![CI](https://github.com/murmaider227/rustgram/actions/workflows/ci.yml/badge.svg)](https://github.com/murmaider227/rustgram/actions/workflows/ci.yml)
[![Coverage](https://codecov.io/gh/murmaider227/rustgram/graph/badge.svg)](https://codecov.io/gh/murmaider227/rustgram)
[![crates.io](https://img.shields.io/crates/v/rustgram-desktop?label=crates.io)](https://crates.io/crates/rustgram-desktop)
[![License: GPL v3](https://img.shields.io/badge/license-GPLv3-blue.svg)](LICENSE)

<img src="assets/screenshots/hero.webp" alt="Rustgram in the day and the night theme" width="960">

</div>

> **Alpha.** Rustgram is under active development. Use it beside the official app, not instead of it, and read
> [what works](#what-works) before you sign in with your main account.

## Why Rustgram

- **Rust all the way down.** Other Telegram apps in Rust put an interface on [TDLib](https://github.com/tdlib/td),
  Telegram's C++ library. Rustgram speaks the Telegram protocol itself.
- **Feels like Telegram Desktop.** It is a port of [Telegram Desktop](https://github.com/telegramdesktop/tdesktop): the
  same layout, shortcuts, themes and behaviour, and it reads and writes the same `tdata` format.
- **Fast and light.** In our measurements it opens its window in half the time of Telegram Desktop 7.4.6 and takes less
  than half the memory ([numbers and method](#performance)).
- **Made to keep your messages.** Text you typed or sent without a connection is back after a restart, and the window
  does not freeze while the server is slow.
- **Checked in the open.** About 3,900 tests run on Windows and Linux for every change, and every release file carries a
  proof that GitHub built it from this repository.

## Supported systems

| System | State | How to install |
|---|---|---|
| **Windows 11 and 10**, 64-bit (x64) | Main platform | Installer or portable `.zip` from [Releases](https://github.com/murmaider227/rustgram/releases), or [Scoop](#install) |
| **Ubuntu 22.04+, Debian 12+, Linux Mint 21+**, x64 | Experimental | `.deb` package |
| **Arch Linux** and systems based on it, x64 | Experimental | Portable `.tar.gz` |
| **Other Linux**, x64, glibc 2.35 or newer | Experimental | Portable `.tar.gz` |
| **macOS** | Not yet | |
| **ARM** (Windows or Linux) | Not yet | |

**Tested on Linux:** Arch Linux (Omarchy with Hyprland), Ubuntu 22.04 and Debian, on Wayland and X11. All automated tests
pass on Arch and Ubuntu, and the `.deb` and the portable build are started on Ubuntu before every release.

On Linux, Mini Apps, Instant View and screen sharing do not work yet, files cannot be dropped into the window on Wayland,
and Rustgram does not update itself.

## Install

**Windows:** run `Rustgram-Setup-<version>-win-x64.exe` from the [releases page](https://github.com/murmaider227/rustgram/releases),
or unpack the portable `.zip` anywhere. With [Scoop](https://scoop.sh):

```powershell
scoop bucket add rustgram https://github.com/rustgram-app/scoop-rustgram
scoop install rustgram
```

**Debian, Ubuntu, Mint:**

```sh
sudo apt install ./rustgram-<version>-linux-amd64.deb
```

**Arch and other Linux:** unpack `rustgram-<version>-linux-x64.tar.gz` and run `rustgram/rustgram`.

**With Cargo** (Windows and Linux; downloads the finished build, checks it and starts it):

```sh
cargo install rustgram-desktop
rustgram-desktop
```

The installer is not signed with a Windows certificate yet, so SmartScreen may warn. See
[how to check a download](#code-signing-policy).

## Screenshots

<table>
  <tr>
    <td width="50%"><img src="assets/screenshots/main.webp" alt="A group with photos and a voice message"></td>
    <td width="50%"><img src="assets/screenshots/night.webp" alt="A chat in the night theme"></td>
  </tr>
  <tr>
    <td><img src="assets/screenshots/channel.webp" alt="A channel with its profile"></td>
    <td><img src="assets/screenshots/media_viewer.webp" alt="The media viewer"></td>
  </tr>
  <tr>
    <td><img src="assets/screenshots/panel.webp" alt="A poll and the emoji panel"></td>
    <td><img src="assets/screenshots/call.webp" alt="A call"></td>
  </tr>
</table>

The people and messages are invented; the photos are in the public domain ([credits](assets/showcase/CREDITS.md)).

## What works

| Area | Works | Not finished |
|---|---|---|
| **Account** | Phone, code, QR and passkey login, two-step verification, several accounts, sessions, privacy, passcode | |
| **Chats** | Folders, archive, contacts, pins, unread counters, search, drafts, Saved Messages, scheduled messages | |
| **Topics, comments, channel direct messages** | The same messages, menus and message field as in a chat | Search inside a topic |
| **Messages** | Formatting, replies, forwards, edits, reactions, polls, checklists, translation, rich messages, view-once media | |
| **Files** | Sending with the file dialog, drag and drop or paste; opening, saving, a list of downloads | |
| **Media** | Photos, videos, albums, voice and round messages, stickers, animated emoji, GIFs, streaming | |
| **Groups and channels** | Admin rights, permissions, invite links, join requests, statistics, stories | |
| **Calls** | One-to-one and group voice calls, screen sharing on Windows | Video of the other side |
| **Bots** | Keyboards, inline mode, payments, Mini Apps on Windows | Stories from Mini Apps |
| **System** | Notifications with reply, tray, themes, data export, updates on Windows | |

"Works" means that it is built, tested and leads somewhere when you click it. Most of it has been tried on Telegram's test
servers, not yet for months of daily use. The notes of each [release](https://github.com/murmaider227/rustgram/releases)
list the known faults. Found another one? Please [open an issue](https://github.com/murmaider227/rustgram/issues).

## Performance

Rustgram 0.1.0-alpha.2 measured against Telegram Desktop 7.4.6 on 2026-11-26 on one Windows 11 PC
(Ryzen 7 9700X, 31 GiB RAM), both clients on Telegram's test servers with the same test account;
medians of 5 runs. Method, raw runs and what was not measured: [docs/BENCHMARKS.md](docs/BENCHMARKS.md).

| Metric | Telegram Desktop 7.4.6 | Rustgram |
|---|---:|---:|
| Start → first window | 771 ms | **368 ms** |
| Start → chat list ready | 1568 ms | **847 ms** |
| Open a chat → history ready | 217 ms | **38 ms** |
| Private memory after start | 311.3 MiB | **117.7 MiB** |
| Working set after start | 285.8 MiB | **140.5 MiB** |
| Start → first window, no account | 1232 ms* | **272 ms** |
| Idle private memory, no account | 288.1 MiB* | **92.8 MiB** |

\* Telegram Desktop's no-account numbers are from 2026-11-25 (same version): without an account it
connects to the production servers, which these test runs do not use.

The test account has two chats, so scrolling and memory with many chats were not measured against
Telegram Desktop yet.

## Building

### Requirements

- Windows 10 or 11, x64
- [Rust](https://rustup.rs) stable (2024 edition) with the MSVC toolchain
- Visual Studio Build Tools (MSVC) and the Windows SDK
- [FFmpeg](https://ffmpeg.org) shared libraries for video and audio, with `FFMPEG_DIR` pointing at them

On Linux you need Rust stable, the same FFmpeg libraries (version 7 or newer), `pkg-config` and the ALSA headers
(`libasound2-dev`); `packaging/linux` holds the scripts that make the release files.

### Telegram API credentials

Every Telegram client needs its own API credentials. Get an `api_id` and `api_hash` at
[my.telegram.org](https://my.telegram.org) (see Telegram's
[guide](https://core.telegram.org/api/obtaining_api_id)) and provide them at build or run time:

```powershell
$env:RUSTGRAM_API_ID = "12345"
$env:RUSTGRAM_API_HASH = "0123456789abcdef0123456789abcdef"
```

### Build and run

```powershell
git clone https://github.com/murmaider227/rustgram.git
cd rustgram
cargo run --release -p tg-app
```

Run the tests:

```powershell
cargo test --workspace
```

To try the client without a real account, start it with `-testmode`: it then connects only to
Telegram's [test servers](https://core.telegram.org/api/auth#test-accounts).

## Architecture

About 1.2 million lines of Rust in 48 crates that mirror Telegram Desktop's own modules:

```
tg-tl-gen ─▶ tg-tl ─┐
tg-crypto ──────────┼─▶ tg-transport ─▶ tg-mtproto ─▶ tg-api ─▶ tg-session ─┐
tg-text ─▶ tg-data ─┘                                                       │
tg-storage ─▶ tg-core ─▶ tg-app-core ─▶ media · settings · info · live ─▶ history ─▶ window ─▶ tg-app
tg-theme · tg-style ─▶ tg-ui ──────┘
```

| Layer | Crates |
|---|---|
| Protocol | `tg-tl` (generated layer-237 schema), `tg-crypto`, `tg-transport`, `tg-mtproto` |
| Data & API | `tg-data`, `tg-api`, `tg-session`, `tg-storage`, `tg-core` |
| Features | `tg-calls`, `tg-voip`, `tg-media`, `tg-video`, `tg-audio`, `tg-lottie`, `tg-iv`, `tg-webview`, `tg-wallet`, `tg-payments`, `tg-stories`, `tg-export`, … |
| Interface | `tg-style`, `tg-theme`, `tg-ui`, and the `tg-app-*` crates |

More detail is in [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md).

## Code signing policy

Release builds are made only by the [release workflow](.github/workflows/release.yml) on GitHub Actions from a
tagged commit of this repository and published as a draft that a maintainer reviews before release. Each release
lists the SHA-256 of every file in `SHA256SUMS.txt`. Pre-releases are not Authenticode-signed yet, so Windows
SmartScreen may warn when you run the installer. Update packages (`.tupdate`) are signed with the project's
Ed25519 update key, and Rustgram installs an update only after verifying that signature. Details:
[CODE_SIGNING.md](CODE_SIGNING.md).

Every release file also carries a GitHub build provenance attestation, which proves it was built by this
repository's release workflow from the tagged commit. Check a download with the GitHub CLI:

```sh
gh attestation verify rustgram-<version>-win-x64-portable.zip -R murmaider227/rustgram
```

The `.exe` and `.zip` files of each published release are scanned on VirusTotal; the report links are added to the
release notes.

## Privacy

Rustgram has no servers of its own and collects no analytics or telemetry. See the
[privacy policy](docs/PRIVACY.md).

## Contributing

Contributions are welcome. Please read [CONTRIBUTING.md](CONTRIBUTING.md) first. In short: port
behaviour from the matching Telegram Desktop source, keep `cargo fmt` and
`cargo clippy -- -D warnings` clean, and add tests. Network code is tested against fakes or the test
servers, never against real accounts.

To report a security issue, see [SECURITY.md](SECURITY.md).

## License

Rustgram is a port of Telegram Desktop and is licensed under the
[GNU General Public License v3.0 or later](LICENSE), with the OpenSSL exception, like Telegram
Desktop itself. See [LEGAL](LEGAL) for the full notice.

### Third-party: emoji images

The emoji images in `crates/tg-emoji/assets/` are taken from Telegram Desktop's repository, which draws them from
Apple's "Apple Color Emoji" font, so Rustgram's emoji look the same as Telegram Desktop's. They are not covered by the
GPL and the Rustgram authors do not license them. See [LICENSE-EMOJI](crates/tg-emoji/LICENSE-EMOJI). The
Apache-2.0 Noto Emoji set can replace them if needed.

## Disclaimer

Rustgram is an independent, unofficial client. It is not affiliated with, endorsed by or connected to
Telegram FZ-LLC or Telegram Messenger Inc. "Telegram" is a trademark of its respective owner. Use of
the Telegram API is subject to the [Telegram API Terms of Service](https://core.telegram.org/api/terms).
