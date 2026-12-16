# Lilt

Lilt is a terminal music player for Linux, macOS and Windows. Browse cover art, organize playlists and play local music with mpv. Stream YouTube songs directly or queue downloads while listening. Local playback works offline and needs no MPD setup.

## Install

**Linux or macOS** · Run in a terminal as your usual user.

```sh
curl -fsSL https://github.com/sansnow/lilt/releases/latest/download/install.sh | sh
```

**Windows** · Run in PowerShell.

```powershell
& ([scriptblock]::Create((irm https://raw.githubusercontent.com/sansnow/lilt/main/install.ps1)))
```

Open a new terminal and type **`lilt`**. Press **a** to add music or **y** to search YouTube. Press **?** for help.

Both installers pick the x64 or ARM64 build, verify the download and set up playback. No compiler or GitHub account needed. Rerun the same command to update. Use `lilt --doctor` to check your setup.

[Setup and troubleshooting](INSTALL.md) · [Download a release](https://github.com/sansnow/lilt/releases/latest) · [Inspect the shell script](install.sh) · [Inspect the PowerShell script](install.ps1)

## First listen

```sh
lilt
lilt "artist name"
lilt ~/Music/Album
lilt song.flac another.mp3
lilt mix.m3u8
lilt --add ~/Downloads/Music
```

On first launch Lilt looks for your desktop Music directory, usually `~/Music`. Press **a** for the file picker. **Enter** opens a folder, **Space** imports a selection and **/** lets you type a path. You can also paste a path into the picker. Added folders are scanned recursively, then checked again at launch and with **R**.

For path completion, press **a** then **/** and start typing, for example `~/Mu`. Choose a suggestion with **↑/↓** or **Ctrl+P/Ctrl+N**. **Tab** or **→** completes the name and shows the next folder's contents. Press **Enter** to import the completed path. Use **Ctrl+W** to remove the last component or **Ctrl+U** to clear the field. Suggestions include directories, supported audio files and M3U playlists. Type a leading dot to see hidden entries.

Press **/** to filter the current view or **F** to search the entire library. Enter a few words in any order, move with ↑ and ↓, then press **Enter**. Playing a song from the library puts the visible list in the queue and starts at that song. **e** and **E** add music to the existing queue.

Press **:** or **Ctrl+K** to find an action by name. Type part of a name, move with **↑/↓**, then press **Enter** to run it. **Tab** completes a command so you can add an argument, such as `:theme Sumi`. **Esc** cancels the prompt. The shortcut for each action appears on the right.

Use **Tab** or **Shift+Tab** to move between views. Tracks, Albums, Artists, Genres, Folders, Playlists and Liked remember your filter and selection during the session. Press **Esc** while searching to return to your previous position. Opening a filtered album or artist and going back restores the filter.

Press **q** to save and exit. On your next launch, **Space** resumes the saved track and position. Passing a search or paths on the command line starts playback immediately. Use `--add` to import without opening the player.

## Home

Open Lilt without arguments, press **H**, or type `:home`. **1** goes straight to Tracks. **Jump back in** brings the current song and recent listens to the front. The shelf fills remaining spaces from liked songs, the queue and the library. **In rotation** ranks artists by recent listens. Before you have a listening history, Home shows artists by library track count.

Use **← →** or **h l** to browse covers. Move down to recent searches and artists with **↓** or **j**, then press **Enter** to open a result. **Esc** returns to Home. Clicking a cover starts playback. Click the heart beside the song title to like that song, or click its cover to open Now Playing.

Lilt saves the last eight confirmed library and YouTube searches locally. It skips pasted URLs and cancelled searches. Reopening a YouTube search runs it again online. Use `:clearsearches` to erase the saved searches. You can also type `:search Blue` to show local results without starting playback.

## Artist and album mixes

Open **6** for Playlists. Your saved playlists come first. **Artist mixes** and **Album mixes** group recordings from your library automatically. **Enter** browses a folder or mix, **A** plays the selected mix, and **Esc** goes back. Press **Ctrl+P** on a mix to save an editable copy. You can still add individual songs from inside it.

A mix appears when at least two distinct tracks match. Lilt sorts albums by disc and track number and skips duplicate downloads in automatic mixes. Scans, downloads and removals update the groups. **2** and **3** also include single-track albums and artists. Songs with missing or generic album labels appear under **Loose tracks**.

Lilt groups variations in capitalization, common channel suffixes and guest credits. It keeps recording details such as live versions and remixes. Search still finds the original tags and filenames, and **i** shows the file details. Grouping leaves the music files and saved playlists untouched.

## Mixing the queue

Press **Shift+O** or use `:mixnext` while listening. Lilt keeps the current song, playback position and everything before it in **8** Queue. It replaces the upcoming tracks with up to 20 matches. Press **Shift+O** again during matching to cancel. Skipping or editing the queue cancels the pending mix too. If there are no matches, the queue stays as it was.

For local songs Lilt considers the current recording, your recent artists and the audio similarities described below. For a stream it asks YouTube for related tracks using the current video ID and ranks them on your machine. Familiar artists get a boost and recent repeats move down the list. Your listening history stays local. A successful mix turns off shuffle and repeat-one.

Press **o**, click **Random** on Home, or use `:random`. Lilt builds a queue of up to 20 local songs and starts playing. Press **o** again while matching to cancel, or open **8** to see the queue. Starting a mix replaces the current queue and switches off shuffle and repeat-one so the chosen order plays through. Saved playlists stay intact.

For **o**, Lilt starts from the playing local song after eight seconds, or from your most recent longer listen. With no history it uses the current track, a liked song or a song from your library. It looks for a shared artist, album, genre or playlist and favors liked tracks. It skips generic genre tags like “Music” and gives recently played songs lower priority.

Lilt uses FFmpeg locally to compare short excerpts for bass, brightness, energy, dynamics and rhythm. It checks each candidate against the starting song and orders matches for smoother transitions. A sparse library can produce a short queue or just the starting song. The last 80 listens and a small set of measurements per analyzed track stay in the local library. No recordings or listening history are sent to a recommendation service.

## Now Playing

Press **f** or click the playing track in the bottom bar to fill the terminal with the cover, song and playback controls. Press **Esc** or **f** to return to your previous view and filter. **F11** also works if your terminal passes it through. In graphics terminals such as Kitty, Lilt renders large titles using your system fonts. Other terminals use wrapped text and block artwork.

Click the playback icons or use **p** for previous, **n** for next, **Space** for play or pause, **s** for shuffle and **r** for repeat. **b** still goes back one track. **Ctrl+←** and **Ctrl+→** also skip tracks. Repeat cycles through off, all (∞) and one (1).

The background takes its tint from the cover. Press **w** to cycle through **Wave**, **Sphere**, **Cube** and **Spectrum**. Open a specific visualizer directly with `:sphere`, `:wave`, `:cube` or `:spectrum`. **W** expands it across the terminal. Use **v** to hide or show it and **z** to toggle the cover. Lilt remembers your chosen visualizer and visibility settings.

Move the mouse through a wave, sphere, cube or spectrum. Nearby dots scatter around the pointer and spring back as it passes. Hold the pointer still to keep a small clearing open. Move out of the panel to let it close. Click the visualizer in Now Playing to cycle modes.

Lilt analyzes the decoded song before playback volume and mute. It estimates the dominant pitch and tempo, tracks changes in the frequency spectrum and uses transients to follow the beat. Wave models a damped string with a twisting ribbon. Sphere projects a rotating, shaded wire globe with a rim that flares on hits. Cube rotates in perspective, and the peaks in Spectrum fall between hits. The theme and artwork supply the colors.

Press **c** in Now Playing or enter `:captions` to swap the cover for a scrolling lyrics panel. The visualizer stays alongside it when space allows. Click a line, scroll over the lyrics or use **PgUp** and **PgDn** to seek between timed lines or read plain text. Press **c** again to restore the cover. Outside Now Playing, **c** still asks before clearing the queue.

With the cover visible, a matching `Song.lrc` file or embedded synced lyrics show the current line above the timeline. Enhanced LRC timestamps such as `[00:05.00]<00:05.00>First <00:05.50>light` also highlight each word.

### Game and desktop audio

Press **M** in Now Playing to follow your default desktop audio output, including games and other apps. Pause Lilt if you want to follow a game on its own. The visualizer then expands automatically. The playback buttons and volume keys still control Lilt. Change the game's volume in the game or your desktop mixer.

On Linux this optional mode uses `parec` with PulseAudio or PipeWire's PulseAudio service. It reads the default output mix in memory and never requests the microphone, saves audio or sends it to Discord. Press **M** again to return to the song. Hiding the visualizer, exiting Now Playing or quitting stops monitoring. Lilt always starts with song audio.

| Keys in Now Playing | Action |
| --- | --- |
| **Space** or **Enter** | Play or pause |
| **w**, **W** | Switch visualizer, expand or shrink it |
| **M**, **m** | Switch between song and desktop output, mute or unmute Lilt |
| **p** or **b**, **n** | Previous or next track |
| **h**, **l** or **←**, **→** | Seek five seconds. You can also drag the timeline |
| **j**, **k** or **↓**, **↑** | Lower or raise the volume |
| **L**, **Ctrl+P**, **i** | Like the playing track, add it to a playlist or see its tags |
| **c**, **PgUp** or **PgDn** | Swap the cover and lyrics, move between lines |
| **8**, **9** | Open the queue or dedicated lyrics view |
| **d**, **Y** | Download lyrics or find the song on YouTube |

## Lyrics

Press **9**, **Ctrl+L** or `:lyrics` to open Lyrics. Ghostty and other graphics terminals show the cover and playback controls alongside large, synchronized lyrics on a blurred version of the artwork. Terminals without graphics support use wrapped text, block artwork and the same playback keys. **z** hides the artwork.

Click **Download lyrics** or press **d** in Lyrics or Now Playing. Lilt looks for timed lyrics using [LRCLIB](https://lrclib.net/docs), then tries QQ and Kugou through [Better Lyrics](https://docs.betterlyrics.org/reference/get-lyrics). It can use plain lyrics from LRCLIB or [lyrics.ovh](https://github.com/NTag/lyrics.ovh) if no timed version matches. Only a requested lookup sends song metadata such as title, artist, album and duration to these services. Audio stays local. No account or API key is needed.

For missing or misleading tags, enter `:lyrics Artist - Title` with the correct credit. If a synced file already exists, a successful timed correction goes into `Song.lilt.lrc`. Lilt reads that file first. Move it aside to restore your original or try another correction. Pressing **d** with plain lyrics already present looks for a timed upgrade.

For streams, lyrics stay in memory for the current song. For local music, Lilt saves word or line timing in `Song.lrc`, or plain lyrics in `Song.txt`, beside the audio file. It keeps existing files intact. Lyrics appear immediately for the current song and load offline next time. If you skip during a lookup, the download stays with the original song. Click a timed line to seek, or use **j** and **k** to select one and **Enter** to jump. **Esc** resumes following playback after manual scrolling. Press **9** again or **Esc** while following playback to return to the previous view.

## Discord Rich Presence

Sharing starts **off**. Press **C** to turn it on or off. Lilt remembers your choice. Type `:discord` for connection status. Keep the Discord desktop client running with activity sharing enabled.

During playback, Lilt sends the title, artist and playback times over [Discord's local RPC connection](https://docs.discord.com/developers/topics/rpc). For tracks downloaded through Lilt it can include the album and a public YouTube thumbnail URL. Local audio and cover files stay on your machine. Pausing, stopping, disabling sharing or quitting clears Lilt's activity. If the desktop client is closed, Lilt retries in the background while music plays.

For maintainers, the build reads Lilt’s public numeric Application ID from [discord-app-id.txt](https://github.com/sansnow/lilt/blob/main/discord-app-id.txt). Override it at build time with `LILT_DISCORD_CLIENT_ID` or locally with `discord_client_id` in [config.example.toml](config.example.toml). Never include a token or secret.

## Covers, thumbnails and themes

Press **v** to turn off the animated visualizer for a quieter layout. Press **V** to switch between the cover grid and list. **T** switches to thumbnail rows from the grid, then toggles between thumbnails and plain rows. It also works in the queue, YouTube search, open playlists, download activity and installed music. **z** hides or restores artwork. Lilt remembers your choices across launches.

Local rows show the cover from the audio file or its folder. With thumbnails on, visible YouTube results and pending downloads load previews from `i.ytimg.com` in the background. Lilt reuses installed artwork when available. A music note marks a loading or missing image.

Press **t** to open the theme picker. Use **j** and **k** to preview colors, **Enter** to save and **Esc** to cancel. You can also enter a command directly in Lilt, such as `:theme One Dark` or `:colorscheme Nord`.

| KURO palette | Mode | Command |
| --- | --- | --- |
| 黒 Kuro | Dark charcoal and ivory | `:KuroTheme kuro` |
| 墨 Sumi | Dark blue ink | `:KuroTheme sumi` |
| 苔 Moss | Dark woodland | `:KuroTheme moss` |
| Paradise | Dark charcoal and muted accents | `:KuroTheme paradise` |
| 紙 Paper | Light warm paper | `:KuroTheme paper` |
| 霧 Mist | Light cool gray | `:KuroTheme mist` |

The other built-in palettes are Catppuccin Mocha, Macchiato, Frappé and Latte, Tokyo Night and Tokyo Night Storm, Gruvbox Dark and Light, Nord, Kanagawa and Kanagawa Dragon, Everforest, Rosé Pine and Rosé Pine Dawn, Dracula, Solarized Dark and Light, One Dark, Ayu Dark and Monokai.

Edit [your platform’s config.toml](INSTALL.md#update-back-up-or-uninstall) and restart Lilt. [config.example.toml](config.example.toml) shows all the color keys. You can add multiple palettes and override just the colors you want.

```toml
download_dir = "~/Music/Lilt"
parallel_downloads = 2

[[themes]]
name = "Storm"
base = "Nord"
accent = "#B5DFF2"
playing = "#ABD8A9"
```

## YouTube streaming and downloads

Press **y** to search or **Y** to look up the current artist and title. Press **Enter** on a song to stream it straight away. Lilt keeps playing the previous song while yt-dlp finds the audio. Press **Esc** in the results to cancel. Once ready, the stream plays next in the current queue and the rest of the queue follows it.

Use **e** to append a stream or **E** to queue it immediately after the current song. Streams can share a queue with local tracks. Lilt remembers public watch links and song details, resolves a fresh address when you play each stream, and buffers audio in memory. Streaming uses mpv and yt-dlp, requires a connection and creates no music file or download job. Use **d** to keep a local copy.

1. Press **y** and enter a song name, artist or YouTube URL. Use **/** for another search. A URL containing `list=` opens that playlist.
2. Switch between **Songs** and **Playlists** with ← and →. Click a song or press **Enter** to listen. Open a playlist the same way to browse its tracks.
3. Press **d** on a song or a playlist to download it. Inside a playlist, **d** downloads the selected song and **A** queues the whole playlist. Confirm a full playlist with **Enter**. **Esc** goes back.
4. Press **D** to check **Activity**. Select a song or playlist and use **P** (Shift+P) to pause, resume or retry the selection. **x** cancels unfinished work. **Enter** on an unfinished song also toggles pause or retries a failed download. Use **Enter** to play a completed song or open the local playlist. Press **→** for **Installed**, which includes all indexed local music. Use **/** to filter it and **←** to return.

Cancelling with **x** removes the entry and its partial files. Cancelling a playlist keeps finished music and songs still needed by other playlists. To start a cancelled download again, select it in YouTube search. On startup Lilt also clears cancelled entries from earlier versions.

Downloads run while Lilt is open, including when you change views or play music. Quitting saves the queue. On the next launch unfinished jobs resume and paused jobs stay paused. Each song is downloaded once per video ID, even when multiple playlists share it. Completed files appear immediately in the library. The local playlist follows the source order. Radio mixes are limited to 100 entries because they can keep generating more tracks.

Lilt uses yt-dlp and FFmpeg to save variable-bitrate MP3s with available tags and artwork. It keeps source metadata including title, artist, album, date, genre and track number when supplied. For missing album or track tags on a new playlist download, Lilt uses the playlist name and position. The channel and upload date can stand in for missing artist and release date. Some uploads have limited metadata.

By default, music goes in the **Lilt** subfolder of your Music directory, usually `~/Music/Lilt`. Set `parallel_downloads` from 1 to 4. Lilt stages partial transfers under `.lilt-partial` and publishes finished audio without overwriting other files. If the configuration is invalid, downloads wait until you fix it and restart. Select a failed transfer to see the error. Check your connection, yt-dlp, Deno or Node.js, and FFmpeg, then press **Enter**. Unavailable, private or restricted videos may fail.

Search terms and URLs are sent to YouTube via yt-dlp. Lilt ignores external yt-dlp configuration. Only download music you have permission to save.

## Controls

| Keys | Action |
| --- | --- |
| **:** or **Ctrl+K** | Find an action or enter a command |
| **H**, **/** or **F** | Home, filter the current view, search the library |
| **Ctrl+L**, **Q** | Lyrics, Queue |
| **1** through **9** | Tracks, Albums, Artists, Genres, Folders, Playlists, Liked, Queue, Lyrics |
| **gt**, **gT**, **Tab**, **Shift+Tab** | Next or previous view |
| **h j k l** | Move left, down, up or right in the grid. In local lists **h** goes back and **l** opens or plays the selection. Online, **h** and **l** switch panels |
| **gg**, **G**, **0**, **$** | Jump to first or last item, or the start or end of a grid row |
| **Ctrl+D**, **Ctrl+U** | Move down or up half a page |
| **Ctrl+F**, **Ctrl+B**, **PgDn**, **PgUp** | Move down or up one page |
| **:theme**, **:help**, **:q** | Open themes, show shortcuts or quit |
| **f**, **F11**, **:now** | Open Now Playing |
| **C**, **:discord** | Toggle Discord sharing, check status |
| **o**, **Ctrl+R**, **:random** | Start a personalized mix or cancel matching |
| **Shift+O**, **:mixnext** | Keep this song and mix what plays next |
| **Enter**, **A** | Open a group or play a song. A plays a whole group |
| **Esc**, **Backspace** | Clear the filter or leave a group |
| **Space**, **X** | Play or pause, stop |
| **p n**, **[ ]** | Previous or next track, seek five seconds |
| **← →** | Move across the grid, switch online panels or seek in the local list |
| **y**, **D** | YouTube search, downloads |
| **+ −**, **m** | Adjust volume, toggle mute |
| **s**, **r** | Shuffle, cycle repeat through off, all and one |
| **L**, **i**, **S** | Like the selection, inspect tags, cycle sort order |
| **e**, **E** | Append to the queue, play next |
| **J K**, **d**, **c** | Move a track down or up in a queue or playlist, remove, clear the queue |
| **Ctrl+P** or **Insert**, **P** | Add the selection or the entire queue to a playlist. In download activity **P** controls transfers |
| **N**, **w**, **x** | Create a playlist, rename it, export the view or selected group to M3U |
| **V**, **T**, **z**, **v**, **t** | Switch grid/list, toggle thumbnails, toggle artwork, toggle visualizer, preview themes |
| **?**, **q** | Show shortcuts, save and quit |

Lilt draws its own input caret and keeps the terminal cursor parked during repainting. This lets you keep cursor trail shaders enabled in Ghostty.

For named commands, try `:play`, `:pause`, `:previous`, `:next`, `:volume 60`, `:like`, `:playlist`, `:shuffle`, `:repeat` or `:queue`.

Click a sidebar item, cover, track, playback button, volume bar or timeline. Wide lists put cover art on the right. The bottom bar follows playback. Scroll to move the selection. Right-click goes back. Linux media keys and MPRIS clients such as `playerctl -p lilt play-pause` work on a desktop session bus.

## Files and privacy

- Lilt indexes files in place. It stores its catalog, queue, playlists, transfer history and preferences in [your local library.json](INSTALL.md#update-back-up-or-uninstall). Only one player can write to a library at once.
- **d** removes the selected entry from Queue, Liked or an open playlist. Deleting a playlist or removing a song from the library asks for confirmation. Removing from the library also removes that song from playlists and the queue. Your audio file stays on disk. Import it again to undo the library exclusion.
- Open an M3U or M3U8 file directly to import a playlist. Relative paths are resolved from that file. Lilt skips remote URLs. Export writes absolute paths and refuses to overwrite an existing file.
- MP3, FLAC, WAV, M4A, Ogg, Opus, AAC, AIFF and other local formats play through mpv. Tag support varies by format. Lilt reads embedded covers and nearby images such as `cover.jpg`, `folder.png` or `Song.webp` alongside `Song.mp3`.
- You can also supply your own `Song.lrc` or `Song.txt` next to `Song.mp3`. Lilt reads embedded text lyrics too.
- Song visualization uses a separate FFmpeg decode of the selected file. Desktop output monitoring requires an explicit **M** in Now Playing. Disable analysis with **v**.

## Build and test

Install Rust and mpv. For the YouTube features use a current [yt-dlp](https://github.com/yt-dlp/yt-dlp), Deno 2.3+ or Node.js 22+, FFmpeg with MP3 encoding and ffprobe. FFmpeg also powers the visualizer. For a user-local install with `cargo install`, put `~/.cargo/bin` on your PATH.

```sh
cargo build --release --locked
./target/release/lilt
# Optional user-local install
cargo install --path . --locked
```

After installing, `cargo clean` removes generated build files in `target/`. The installed binary and your music library stay in place. The next build recompiles dependencies.

Use a UTF-8 terminal. Try 140 × 44 for a spacious grid, or 80 × 24 for a compact view. The minimum size is 42 × 12. The sidebar appears at 76 columns and 24 rows or larger. On smaller terminals use **Tab** or the number keys to change views. Graphics support is detected on startup, with a Unicode block fallback.

| Environment variable | Effect |
| --- | --- |
| `LILT_ART=blocks` | Skip terminal image detection and use Unicode covers |
| `LILT_COLOR=always` or `never` | Override automatic handling of `NO_COLOR` |
| `LILT_MOUSE=off` | Keep normal terminal selection and use the keyboard for navigation |
| `LILT_NO_MPRIS=1` | Disable desktop media controls and metadata sharing |
| `LILT_AO=null` | Run mpv silently for testing |

```sh
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
```

Tests create temporary audio files and use mpv's null output. The Discord tests use a private simulated client. The live YouTube and lyrics tests are opt-in with `cargo test --locked -- --ignored`. The suite never plays sound, changes your collection or publishes to your profile.

## Publishing a release

Update Cargo.toml, Cargo.lock and the release notes. Push to `main` and wait for [Desktop builds](https://github.com/sansnow/lilt/actions/workflows/release.yml) to pass on that commit. Push a tag matching the package version, such as `v0.12.0`, within seven days while the artifacts are available.

[Publish](https://github.com/sansnow/lilt/actions/workflows/publish.yml) uses the six tested archives from that exact commit, checks the version and generates SHA-256 hashes. To retry an existing tag, use **Run workflow** with the tag name or update `.github/release-tag` on main. If artifacts expire, run Desktop builds again on the same main commit before publishing.
