# Set up Lilt

Choose your terminal below. The installer detects x64 or ARM64, downloads the latest release, checks its SHA-256 hash and connects to mpv before replacing the player. You don't need Rust, Git, MPD or a GitHub account.

## Linux and macOS

Open a terminal and run this as your normal user. You can [read the shell script](https://github.com/sansnow/lilt/blob/main/install.sh) first.

```sh
curl -fsSL https://github.com/sansnow/lilt/releases/latest/download/install.sh | sh
```

Run `~/.local/bin/lilt` immediately, or open a new terminal and type `lilt`.

- **Linux** needs curl, tar and a SHA-256 tool. The installer uses apt, dnf, pacman, zypper or apk for missing audio packages. You may get a password prompt from your package manager. If you use a different distribution, install mpv, FFmpeg with ffprobe, and unzip first.
- **Apple silicon** uses [Homebrew](https://brew.sh/) for missing audio packages. If Homebrew is missing, the script starts its official interactive installer. Follow the prompts to finish. Run from a native Terminal window.
- **Intel Mac** uses a private [mpv bundle](https://github.com/mpv-player/mpv/releases/tag/v0.42.0) and [FFmpeg and ffprobe](https://evermeet.cx/ffmpeg/) if needed. Use macOS 15 or later for the prebuilt Mac setup.
- The script adds a PATH entry for Bash, Zsh, Fish or a login shell only if needed. Use `--no-path` to manage your own PATH.

## Windows

Use PowerShell in Windows Terminal on 64-bit Windows 10 or 11. A regular account is enough. [Review the PowerShell script](https://github.com/sansnow/lilt/blob/main/install.ps1) or run it directly.

```powershell
& ([scriptblock]::Create((irm https://raw.githubusercontent.com/sansnow/lilt/main/install.ps1)))
```

Type `lilt` in the same window. If another open window cannot find the command, close and reopen Windows Terminal. You can always start it with `& "$env:LOCALAPPDATA\Programs\Lilt\bin\lilt.exe"`.

The script uses existing mpv and FFmpeg commands when available. Otherwise it fetches portable [mpv](https://github.com/mpv-player/mpv/releases) and [FFmpeg](https://github.com/BtbN/FFmpeg-Builds/releases) builds. It updates your user PATH for Lilt. It doesn't change your PowerShell execution policy or register file associations.

## Play your first song

1. Start `lilt`. Lilt looks in your Music folder. Press **a** to pick another folder, **Enter** to open it, then **Space** to import it. Music stays where it is.
2. Press **1**, type **/** and a few letters, then press **Enter**. Use **Space** to pause and **n** to skip.
3. For YouTube, press **y**, type a song and press **Enter** to search. Select a result and press **Enter** again to stream it. Press **d** to download music you have permission to save.
4. Press **f** for Now Playing, **w** for the next visualizer, **9** for lyrics, **?** for shortcuts and **q** to save and quit.

You can also start with a path, such as `lilt "C:\Music\Album"` on Windows or `lilt ~/Music` in a Unix shell. See the [player guide](GUIDE.md) for playlists, themes, lyrics and Discord.

## Choose what gets installed

Local playback uses **mpv**. Lilt uses **FFmpeg** for visualizers and audio matching. For YouTube, the full installer adds a private [yt-dlp](https://github.com/yt-dlp/yt-dlp) and uses [Deno 2.3+ or Node.js 22+](https://github.com/yt-dlp/yt-dlp/wiki/EJS). It installs Deno if needed, or Node.js on musl Linux. These downloads can be larger than the player.

| Goal | Linux or macOS | PowerShell |
| --- | --- | --- |
| Skip YouTube tools | `--local-only` | `-LocalOnly` |
| Install only Lilt and check its version | `--no-deps` | `-NoDeps` |
| Leave PATH alone | `--no-path` | `-NoPath` |
| Read the archive and checksums from a local folder | `--from-dir DIR` | `-FromDir DIR` |

To install for local listening only, run one of these commands.

```sh
curl -fsSL https://github.com/sansnow/lilt/releases/latest/download/install.sh | sh -s -- --local-only
```

```powershell
& ([scriptblock]::Create((irm https://raw.githubusercontent.com/sansnow/lilt/main/install.ps1))) -LocalOnly
```

For an offline install, download the matching installer, archive and [SHA256SUMS](https://github.com/sansnow/lilt/releases/latest/download/SHA256SUMS) from the same release. Use the local folder option with the no-dependencies option. Have mpv available before you play music.

## Manual downloads

If your system isn’t listed, see [Build and test](GUIDE.md#build-and-test).

Use x64 for Intel or AMD computers. Use ARM64 for Apple silicon, Windows on Arm or a 64-bit ARM Linux system. On Linux and macOS, `uname -m` prints `x86_64`, `arm64` or `aarch64`. On Windows, see **Settings → System → About → System type**.

| System | x64 | ARM64 |
| --- | --- | --- |
| Linux | [tar.gz](https://github.com/sansnow/lilt/releases/latest/download/lilt-linux-x64.tar.gz) | [tar.gz](https://github.com/sansnow/lilt/releases/latest/download/lilt-linux-arm64.tar.gz) |
| macOS | [Intel tar.gz](https://github.com/sansnow/lilt/releases/latest/download/lilt-macos-x64.tar.gz) | [Apple silicon tar.gz](https://github.com/sansnow/lilt/releases/latest/download/lilt-macos-arm64.tar.gz) |
| Windows | [ZIP](https://github.com/sansnow/lilt/releases/latest/download/lilt-windows-x64.zip) | [ZIP](https://github.com/sansnow/lilt/releases/latest/download/lilt-windows-arm64.zip) |

Download [SHA256SUMS](https://github.com/sansnow/lilt/releases/latest/download/SHA256SUMS) and compare the line for your file. Run `sha256sum lilt-*.tar.gz` on Linux, `shasum -a 256 lilt-*.tar.gz` on macOS or `Get-FileHash .\lilt-*.zip -Algorithm SHA256` in PowerShell. Stop if the hashes differ.

Extract the archive. Put `lilt` or `lilt.exe` in a folder on PATH, or run `./lilt` or `.\lilt.exe` from that folder. The archives contain Lilt, documentation and an example configuration. Install the audio tools separately if you skip the installer. These builds have no publisher certificate or Apple notarization.

## Fix a setup problem

Run `lilt --doctor` first. It opens the mpv control connection, reports helper versions and prints your library path without reading your music or connecting to YouTube.

| Symptom | What to try |
| --- | --- |
| The command is missing or starts an older build | Run `command -v lilt` or `Get-Command lilt`. Check the install paths above and restart the terminal. |
| The installer reports a hash mismatch | Download the archive and checksums again from the same release. Never skip the check. |
| mpv fails to start | Rerun the installer or install a current [mpv](https://mpv.io/installation/) and make it available on PATH. Run `lilt --doctor` again. |
| No sound | Check the system audio device, press **m** to unmute and raise the volume with **+**. Unset `LILT_AO` if it was set to `null` for tests. |
| YouTube fails or an MP3 cannot be saved | Rerun the full installer to refresh yt-dlp. Check the JS runtime and make sure your FFmpeg build includes MP3 encoding and ffprobe. Some videos require access Lilt doesn't have. |
| Missing art or odd characters | Use a UTF-8 terminal and a font with Braille and block characters. Try `LILT_ART=blocks lilt` or `$env:LILT_ART='blocks'; lilt` in PowerShell. |
| Desktop audio mode is unavailable | The optional **M** mode needs PulseAudio or PipeWire's PulseAudio service and `parec`. Song visualizers work independently on all platforms. |

## Update, back up or uninstall

Quit Lilt with **q**. Rerun the same installer to update. Check `lilt --version` afterwards. To back up a library, copy `library.json` while Lilt is closed. Keep a separate copy of your music.

| System | Library and private tools | Settings |
| --- | --- | --- |
| Linux | `~/.local/share/lilt/` | `~/.config/lilt/config.toml` |
| macOS | `~/Library/Application Support/lilt/` | `~/Library/Application Support/lilt/config.toml` |
| Windows | `%LOCALAPPDATA%\lilt\` | `%APPDATA%\lilt\config.toml` |

Linux respects `XDG_DATA_HOME` and `XDG_CONFIG_HOME`. By default, downloaded songs are in the **Lilt** subfolder of your Music directory. The installer leaves this folder and `library.json` alone.

To uninstall, delete the executable listed above and remove only the `tools` subfolder if you want to remove the private helpers. On Windows remove Lilt's bin folder from your user PATH. In a Unix shell, remove the line marked `# Lilt` from your shell profile if you no longer need it. Other programs may use that path or the system packages, so keep shared tools you still use.
