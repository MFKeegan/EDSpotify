# EDSpotify

Turns Spotify down when something's happening in Elite Dangerous, then brings it back up.

It's a small Windows tray app. It reads Elite's journal files and changes Spotify's volume in the Windows mixer, so there's no Spotify login and nothing touches the game process.

## Install

Grab the setup exe from [Releases](https://github.com/MFKeegan/EDSpotify/releases) and run it. It isn't signed, so Windows may warn you about it.

## What it ducks for

| Event | Spotify volume |
| --- | --- |
| Jumps | 25% |
| Combat and interdictions | 30% |
| Hull damage, shields, heat, scans | 40% |
| SRV and suit warnings (health, oxygen, temperature, shields) | 40% |
| Docking | 45% |

Click the tray icon to change any of this. For specific journal events, use **Edit event list**.

## Game music

EDSpotify can mute Elite's music while Spotify is playing by changing the game's audio settings file. Elite might only read that file at startup, so start Spotify first.

## Building

You need [Inno Setup 6](https://jrsoftware.org/isinfo.php) and Rust's GNU toolchain:

```
rustup toolchain install stable-x86_64-pc-windows-gnu --component rustfmt,clippy
.\build.ps1
```

To release, bump the version in `Cargo.toml`, merge it, and push a matching tag like `v0.2.0`.

## License

[MIT](LICENSE). The icons are by [Delapouite](https://delapouite.com) from [game-icons.net](https://game-icons.net), recolored and combined, under [CC BY 3.0](https://creativecommons.org/licenses/by/3.0/).

Not affiliated with Frontier Developments or Spotify.
