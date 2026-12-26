<p align="center"><img src="assets/icon.png" width="112" alt=""></p>
<h1 align="center">Groundswell</h1>
<p align="center">A calm, dark taskbar for Windows, written in Rust and drawn by the graphics card.<br>Your music runs along it as a wave of blue dust.</p>

![The bar with the start menu, quick settings and the day panel open](docs/desktop.png)

![The bar in motion](docs/demo.webp)

## Get it

Download `Groundswell-…-windows.zip` from [Releases](https://github.com/WTJEE/groundswell/releases/latest), unpack it and start `Groundswell.exe`. It is made for Windows 11; Windows 10 is untested. The program is not signed, so Windows may ask before the first start: **More info**, then **Run anyway**.

To end it, right-click an empty spot on the bar and choose **Quit Groundswell**. The Windows taskbar comes right back.

## What it does

**Bar**
- Your pinned programs, taken over from the Windows taskbar in the same order, and everything else that is open. The grouping comes from Windows itself, so it matches.
- Rest on a program for live previews, right-click for its menu, middle-click for another window.
- Processor and memory, the song that is playing, volume (turn the wheel over it), network, battery, clock.
- One bar on every screen. It steps aside for games and films in full screen.
- Sound starts a wave in the middle that travels to both ends.

**Start** (or the Windows key)
- Type to find programs and files, or to search the web. Arrow keys and Enter are enough.
- Pinned programs, recent files, all programs, lock and power.

**Quick settings**
- Wi-Fi, Bluetooth, sound output and power mode, brightness and volume.
- Focus timer, dark mode, screenshot, colour picker, night light, stay awake, cast, accessibility.

**Day**
- Clock, music, timers ("1h 30" works), what you copied, to-dos, and a calendar that understands "lunch 13:00" and reminds you.

## Good to know

- **It changes nothing in Windows.** The Windows taskbar is only hidden, and Groundswell stands in the space it reserves, so no window moves. A second tiny process brings it back if Groundswell ever ends unexpectedly. By hand: `Groundswell.exe --restore`.
- **The tray** still belongs to Windows. The arrow next to the network symbol brings the Windows taskbar back while you use it.
- **Your data stays here.** Nothing is sent anywhere. The list of copied text lives in memory only and skips what password managers mark as secret. Pins, to-dos and plans are in `%APPDATA%\Groundswell\groundswell.json`.
- **File names** are read when you first search and forgotten after three minutes without a search.
- **Brightness** works for screens that can be controlled through their cable, and for laptop screens.

## Build it

With [Rust](https://rustup.rs) and the Visual Studio build tools:

```powershell
cargo build --release
```

`cargo test` runs the checks. `groundswell --stage start,quick,day` opens the pictures above far off screen with made-up contents, and `--trial` does the same with the real programs, without touching the taskbar.

Every new version number in `Cargo.toml` that reaches `main` is built and released by GitHub Actions.

## Family

Groundswell shares its dust with [Slipcurrent](https://github.com/WTJEE/slipcurrent), a lossless music player.

The font is [Inter](https://rsms.me/inter/), under the SIL Open Font License.
