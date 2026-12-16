# Lilt

A terminal music player for **Windows, Linux and macOS**. Play your own music offline or stream from YouTube. Browse albums by cover, build playlists and follow synced lyrics while you listen.

## Install once

Open the app listed for your system, paste the command and press **Enter**. Follow any prompts. The installer sets up Lilt and the tools it needs for playback and YouTube.

**Linux or macOS** · Open Terminal

```sh
curl -fsSL https://github.com/sansnow/lilt/releases/latest/download/install.sh | sh
```

**Windows** · Open PowerShell

```powershell
& ([scriptblock]::Create((irm https://raw.githubusercontent.com/sansnow/lilt/main/install.ps1)))
```

Prefer to install it yourself? [Download a build](INSTALL.md#manual-downloads) for Intel, AMD or ARM computers.

## Start Lilt

- **Windows** — Open **PowerShell** from the Start menu.
- **Linux or macOS** — Open a new **Terminal** window.

Type the following and press **Enter** each time you want to listen.

```sh
lilt
```

Lilt opens on **Home** with recent songs, searches and artists. Press **Space** to resume where you left off.

## Play your first song

- **From your computer** — Press **1** to see tracks from your Music folder. Use **↑** and **↓** to pick a song, then press **Enter**.
- **From another folder** — Press **a**. Use **Enter** to open folders and **Space** to add the highlighted folder. Your files stay where they are.
- **From YouTube** — Press **y**, type a song name and press **Enter**. Choose a result and press **Enter** to stream it. Press **d** on a result to download music you have permission to save.

## Keyboard shortcuts

Uppercase letters mean **Shift** plus the letter. Press **?** for all shortcuts or **Ctrl+K** to find an action by name.

| Section | Shortcuts |
| --- | --- |
| Playback | `Space` Play or pause · `p` Previous · `n` Next |
| Sound | `-` Quieter · `+` Louder · `m` Mute |
| Play order | `s` Shuffle · `r` Repeat |
| Search | `/` Filter this view · `F` Search the library · `y` YouTube |
| Library | `1` Tracks · `2` Albums · `3` Artists · `6` Playlists |
| Favorites | `L` Like a song · `7` Liked songs · `Ctrl+P` Add to playlist |
| Queue | `e` Add to end · `E` Play next · `8` View queue |
| Mixes | `o` Start a personalized mix · `Shift+O` Keep this song and mix what plays next |
| Now Playing | `f` Open full screen, then `w` Switch visualizer or `c` Show lyrics |
| Lyrics | `9` Open lyrics, then `d` Fetch missing lyrics |
| Appearance | `t` Change theme · `V` Switch between grid and list |
| Navigation | `Esc` Go back · `H` Home · `q` Save and quit |

## Help and updates

If your terminal can’t find `lilt`, close and reopen it. If playback fails, run `lilt --doctor` and check the [troubleshooting guide](INSTALL.md#fix-a-setup-problem).

To update, quit Lilt and run the same install command again. See the [player guide](GUIDE.md) for downloads, custom themes, Discord and more.

## Credits

Created by [sansnow](https://github.com/sansnow), inspired by [rmpc](https://github.com/mierak/rmpc) and [kew](https://github.com/ravachol/kew).

Built with [Ratatui](https://ratatui.rs/), [mpv](https://mpv.io/), [FFmpeg](https://ffmpeg.org/) and [yt-dlp](https://github.com/yt-dlp/yt-dlp). Lyrics via [LRCLIB](https://lrclib.net/), [Better Lyrics](https://docs.betterlyrics.org/reference/get-lyrics) and [lyrics.ovh](https://github.com/NTag/lyrics.ovh).
