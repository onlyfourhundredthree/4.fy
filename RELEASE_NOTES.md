# 4.fy 0.2.0-alpha.1

Alpha pre-release with everything added since 0.1.8. Expect hotfixes before a stable 0.2.0. In-app updates stay on the stable 0.1.8 channel, so download this build manually.

## What’s new

- **Spotify-style interface and playback:** Spotify desktop skin with sidebar, side panel strip/peek/resize, scroll bars, page edges, profile header and now-playing view; Home keeps its place while you are away, shelves drag-scroll with inertia, and cover morphs, page transitions and mini-player layout match the new interface. Liquid Glass mini-player shows a blurred artwork backdrop tinted by the track, BPM/key appear in the bottom bar on both skins, lyric lines seek on click, and DJ details toggle the DJ panel. Mix adds BPM/key/beat analysis, crossfade transition editor and preview, A/B repeat, progressive playback, streaming-quality and lossless fixes, equalizer polish and more reliable audio.
- **Settings, colors and typography:** Settings search works across all six languages (matching translated and original English names), and the collapsible Element colors section lets you pick or reset 12 interface colors live in Spotify and Liquid Glass. Refreshed action buttons for both skins, scrollable release notes, fixed page jumps between Search and other pages in Liquid Glass, fixed hover jitter on play/download/heart icons, and proper Spotify Mix UI Cyrillic fonts so Russian and other Cyrillic text keeps normal letter spacing at every weight and in titles.
- **Lyrics, downloads, local files and platforms:** karaoke word sweep from LRCLIB timings with furigana and romanization, simultaneous overlapping duet lines, LRC word tags/offset, OpenLyrics XML, a timing fallback for plain matches and the same word animation in the mini-player; offline playlist and album downloads with saved library fallback and progress UI, Spotify-style download from the album menu, green downloaded badges on saved track rows, clean Vorbis Ogg export that standard players accept, and safe cleanup of incomplete downloads; drop audio files on the window, local tags including Windows-1251, custom playlist covers, global hotkeys and proxy settings; French and Indonesian localization, podcast sorting; Windows taskbar thumbnail buttons and SMTC artwork, macOS Now Playing metadata, titlebar and Keychain sessions, Linux PipeWire/PulseAudio, MPRIS2 volume and Wayland clipboard, plus tray, single-instance, packaging and auto-updater fixes.

## Updating from 0.1.8

This alpha is a manual download. Open **Settings → Check for updates** only after a stable release is published.

## Downloads

| Platform | Files |
| --- | --- |
| Windows x64 | `4.fy-0.2.0-alpha.1-windows-x86_64-Setup.exe` (installer) or `4.fy-0.2.0-alpha.1-windows-x86_64.exe` (portable) |
| macOS 12+ (Apple Silicon and Intel) | `4.fy-0.2.0-alpha.1-macos-universal.dmg` or `.zip` |
| Linux x86_64 (glibc 2.39+) | `.deb`, `.rpm`, Arch `.pkg.tar.zst`, AppImage, `.tar.gz`, or the standalone binary |
| NixOS / Nix | `nix run github:Davidonchik/rustify` or `nix profile install github:Davidonchik/rustify` |

The macOS app is ad-hoc signed. See the [macOS guide](https://github.com/Davidonchik/rustify/blob/v0.2.0-alpha.1/MACOS.md#running-on-a-mac) for first-launch instructions.

[Full changelog](https://github.com/Davidonchik/rustify/compare/v0.1.8...v0.2.0-alpha.1) · [License and third-party resources](https://github.com/Davidonchik/rustify/tree/v0.2.0-alpha.1#license-and-third-party-resources)
