# EDSpotify

Turns Spotify down while things are happening in Elite Dangerous, then fades it
back up. One small Windows tray app, with no Spotify login and no contact with
the game process: it reads the journal files Elite writes for tools like this
and uses the normal Windows volume mixer.

## Install

Download `EDSpotify-Setup-<version>.exe` from
[Releases](https://github.com/MFKeegan/EDSpotify/releases) and run it. It installs for your user only, so there is no
administrator prompt, and offers to start EDSpotify with Windows. Everything the
app keeps lives in one folder, `%LOCALAPPDATA%\Programs\EDSpotify` unless you
pick another:

| File | What it is |
| --- | --- |
| `EDSpotify.exe` | The program |
| `config.ini` | Your settings, kept when you install a newer version |
| `state.txt` | What to put back if the app or PC crashes |
| `elite-audio-settings.backup` | Your Elite audio settings before the first change |

Run a newer setup over the top to update. Remove it from Windows Settings >
Apps, which also deletes your settings.

## What turns Spotify down

| Kind | When | Spotify volume |
| --- | --- | --- |
| Jumps | FSD charging until just after arrival, dropping out of supercruise | 25% |
| Combat | Combat music, being shot at, interdictions | 30% |
| Ship alerts | Hull damage, shields, heat, being scanned | 40% |
| Docking | Docking replies, docking, undocking | 45% |

Percentages are of your own Spotify volume.

## Settings

Click the tray icon, or start EDSpotify again while it is running, to open the
settings window. Changes apply straight away. Right-click the icon for a quick
menu.

**Edit event list** opens `config.ini`, where you can add any event from Elite's
journal or change how long each one lasts.

## Updates

Once a day the app asks GitHub for the newest version number and shows a
notification if there is one. It never downloads or installs anything by itself.
You can check right away from the tray menu, or turn the daily check off in
settings.

## Game music

While Spotify is playing, the app switches on the music mute in Elite's own
audio settings, and switches it off again when Spotify stops or the app exits.
It never undoes a mute you set yourself.

Elite mixes its music into the same stream as everything else, so the settings
file is the only way in. Elite may only read that file when it starts. If so,
what counts is whether Spotify was playing when you launched the game.

## Credits

Icons made by [Delapouite](https://delapouite.com), from
[game-icons.net](https://game-icons.net), used under
[CC BY 3.0](https://creativecommons.org/licenses/by/3.0/). The "headphones" and
"starfighter" icons were recoloured and combined.

## Building

Needs Rust's GNU toolchain, which brings its own linker, and
[Inno Setup 6](https://jrsoftware.org/isinfo.php):

```
rustup toolchain install stable-x86_64-pc-windows-gnu --component rustfmt,clippy
```

This runs the tests and writes `dist\EDSpotify-Setup-<version>.exe`. To run
`cargo` yourself, set `RUSTUP_TOOLCHAIN` to that toolchain first.

```
.\build.ps1
```

Two commands help with tuning. Both print text, so pipe them to see it:

```
EDSpotify.exe --replay | more      what your old journals would have triggered
EDSpotify.exe --meter 30 | more    live Spotify level and volume
```

## Changes and releases

Changes to `main` go through a pull request. CI checks formatting and lints,
runs the tests, then builds the installer and tries it out.

To release, raise `version` in `Cargo.toml`, merge that, and push a matching tag
such as `v0.2.0`. CI then publishes a GitHub release with the installer.
