# rustgram-desktop

Installs and starts [Rustgram](https://github.com/murmaider227/rustgram), an **unofficial** Telegram desktop
client written in Rust. Rustgram is not made, endorsed or supported by Telegram.

Rustgram is at an early stage. Every release so far is a pre-release: expect faults and missing features.

```sh
cargo install rustgram-desktop
rustgram-desktop
```

This package is only a small installer. The client itself is too large for crates.io, so the installer downloads the
finished build from the project's GitHub releases. It does not compile the client.

It works on 64-bit x86 Windows and Linux. On any other system it only shows the link to the
[releases page](https://github.com/murmaider227/rustgram/releases).

## Commands

| Command | What it does |
| --- | --- |
| `rustgram-desktop` | Installs Rustgram if it is missing, starts it and waits until it ends |
| `rustgram-desktop -- <arguments>` | The same, and passes the arguments to Rustgram |
| `rustgram-desktop install` | Installs the newest release if Rustgram is missing |
| `rustgram-desktop update` | Replaces the installed version with the newest release |
| `rustgram-desktop path` | Prints the folder Rustgram is installed in |
| `rustgram-desktop uninstall` | Asks, then removes that folder. `--yes` does not ask |

A plain start never looks for updates. The client has an updater of its own on Windows; `update` can then download a
version again that the client already updated to.

## What it downloads, and from where

1. The list of releases from `api.github.com`. It takes the most recently published release, pre-releases included,
   that has a file for your system.
2. `SHA256SUMS.txt` and one archive (about 130 MB) of that release from `github.com`, which sends the download on to
   `release-assets.githubusercontent.com` or `objects.githubusercontent.com`:
   - Windows: `rustgram-<version>-win-x64-portable.zip`
   - Linux: `rustgram-<version>-linux-x64.tar.gz`

It uses https only and refuses every other host, also in redirects. If `HTTPS_PROXY` or a similar variable is set, it
connects through that proxy. It sends no telemetry; GitHub sees your IP address and the User-Agent
`rustgram-desktop/<version>`. If you use the GitHub CLI, see below: `gh` makes requests of its own.

It unpacks the archive into a temporary folder beside the final one, and only a complete, checked version takes its
place. Archives with absolute paths, with `..` or with any links are refused, and so are unusually large ones. If a
download is interrupted, the installed version stays as it was; the next `install`, `update` or `uninstall` removes what
was left over.

## What the checks prove

**The checksum** proves that the archive is the one listed in the release's `SHA256SUMS.txt`, so it was not damaged on
the way. It does **not** prove who made the archive: both files come from the same place, so somebody who can change the
release on GitHub can change both. It also says nothing about whether the program is safe or free of faults.

**The build attestation** is stronger. If the [GitHub CLI](https://cli.github.com) (`gh`) is installed and logged in, the
installer also runs `gh attestation verify <file> --repo murmaider227/rustgram`. This proves that a GitHub Actions
workflow of that repository built the file. If `gh` does not confirm it for any reason, also a network fault, nothing is
installed. Without a logged-in `gh` this check is skipped, and the installer says so.

The programs in the releases are not signed with a Windows (Authenticode) certificate yet.

## Where things are, and how to remove them

| System | Folder |
| --- | --- |
| Windows | `%LOCALAPPDATA%\Programs\rustgram-desktop` |
| Linux | `$XDG_DATA_HOME/rustgram-desktop`, usually `~/.local/share/rustgram-desktop` |

```sh
rustgram-desktop uninstall        # the client
cargo uninstall rustgram-desktop  # this installer
```

The installer never touches your Rustgram profile (login, settings), and `uninstall` leaves it in place. The profile is
in `%APPDATA%\Rustgram` on Windows and in `$XDG_DATA_HOME/Rustgram` on Linux. If you made Rustgram portable, so that its
profile is inside the program's folder, `update` and `uninstall` stop and ask you to move it away first.

The installer does not register `tg://` links, autostart or menu entries. The client can do some of that itself when you
turn it on in its settings; turn it off there before you uninstall.

On Linux the client needs a few system libraries that desktop systems usually have, among them ALSA (`libasound.so.2`),
OpenGL and `libxkbcommon`.

## Building

Needs Rust 1.89 or newer and a C compiler, because the TLS library (rustls with aws-lc) contains C code.

## License

GPL-3.0-or-later with the OpenSSL exception, the same as Rustgram. See `LICENSE`.
