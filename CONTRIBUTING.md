# Contributing

You need Rust 1.90 or newer and the libraries listed in
[Building from source](README.md#building-from-source).

```sh
cargo test --locked --workspace
```

The tests need no Spotify account, network, or sound card. Those marked
`#[ignore]` do, or need files named in the reason given there. The **Test**
workflow runs the others on Linux, Windows, and macOS for every push and pull
request.

| Path | Contents |
| --- | --- |
| `crates/rustify` | Desktop app |
| `crates/rustify-cli` | Command-line client |
| `crates/rustify-player` | Queue, playback, and track loading |
| `crates/rustify-audio` | Decoding, output, and effects |
| `crates/rustify-core` | Sign-in, Spotify requests, and the audio cache |
| `crates/rustify-proto` | Spotify message definitions |
| `vendor/rust-glass` | UI library |
| `themes` | Themes and color themes of the gallery, see its [README](themes/README.md) |

Please add a test for a bug you fix, and keep tokens, account names, and device
IDs out of issues and logs.

Releases are described in [MACOS.md](MACOS.md#building-with-github-actions).
