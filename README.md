<p align="center"><img src="assets/icon.png" width="112" alt=""></p>
<h1 align="center">Groundswell</h1>
<p align="center">A calm, dark taskbar for Windows, written in Rust and drawn by the graphics card.<br>Your music runs along it as a wave of blue dust.<br>With its own file explorer, task manager and disk cleaner.</p>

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
- Rest on the song for its cover, place and buttons.
- Programs that run in the background gather out of the dust when you click the arrow beside the clock, right on the bar.
- One bar on every screen. It steps aside for games and films in full screen.
- The sea of dust always moves a little. Sound starts a wave in the middle that travels to both ends.

**Make it yours**

<img src="docs/editor.png" width="640" alt="The editor, with the screenshot on the bar chosen">

Right-click an empty spot on the bar and choose **Make it yours**. Then click anything on the bar and change its size with the slider or the wheel, while you watch. The bar, the start button, every group of icons, the song, the clock, the waves and the panels each have sizes of their own. One slider changes everything at once, there are four sizes to start from, nine colours or any other, and undo.

**Screenshots**

<img src="docs/screenshots.png" width="420" alt="The panel with the latest screenshots">

Take a picture of the screen as you always do. It appears on the bar, and from there you can drag it into a chat, a mail or a folder. A click shows the latest ones. Copies are kept for a day, an hour or a week, as you like; your own Screenshots folder is left alone.

**Start** (or the Windows key)
- Type to find programs and the files on all your drives, or to search the web. Arrow keys and Enter are enough.
- Pinned programs, recent files, all programs, lock and power.

**Quick settings**
- Wi-Fi, Bluetooth, sound output and power mode, brightness and volume.
- Focus timer, dark mode, screenshot, colour picker, night light, stay awake, cast, accessibility.

**Day**
- Clock, music, timers ("1h 30" works), what you copied, to-dos, and a calendar that understands "lunch 13:00" and reminds you.

## Three programs come with it

They are in the menu of the bar and in the search. Each runs on its own and costs nothing while it is closed.

**Files**

![Files](docs/files.png)

A quick file explorer: tabs, list and grid with previews, a search that is faster than typing, and a look inside with the space bar. The first files of a folder with 100,000 of them are there as soon as the window is. Rename, move and delete can be undone, and deleting goes to the Recycle Bin unless you ask for more.

While the bar runs, Files stands in for File Explorer: the Windows key with E, the icon of File Explorer and folders on the desktop or in other programs open it, as a tab if a window is there already. When the bar ends, folders open in File Explorer again. **Files instead of File Explorer** in the menu of the bar switches this off. Some programs ask File Explorer directly, and still get it.

Ctrl+Shift+F finds names on all drives while you type, Ctrl+F in this folder and with Enter below it. Several words may stand in any order, `*.pdf` works, and nobody has to type marks: `lodz` finds `Łódź`. On a computer with four drives, four million names on the first of them are looked through in 2 to 30 ms.

**Tasks**

![Tasks](docs/tasks.png)

Everything that runs, grouped by program, with processor, memory, disk and graphics. End a program, change its priority, or let it run in efficiency mode. Two more pages show how busy the computer is and what starts with Windows.

**Cleaner**

![Cleaner](docs/cleaner.png)

Looks for what can go: temporary files, crash reports, previews, caches of browsers and tools. It shows what it found, says what happens when it is gone, and asks before it deletes. Files in use, links and everything of Windows stay. **What takes space** shows the largest folders and files of a drive.

## Good to know

- **It leaves Windows as it was.** The Windows taskbar is only hidden, and Groundswell stands in its place. If the bar is higher, it asks Windows for the difference, so windows end where the bar begins. That folders open in Files is written in your own part of the registry, only while the bar runs. A second tiny process gives everything back if Groundswell ever ends unexpectedly. By hand: `Groundswell.exe --restore`.
- **Background programs** tell Groundswell about their icon, and Groundswell tells Windows. Those that run as administrator do not take clicks from it; **Show the Windows taskbar** in the menu of the bar helps there.
- **It rests when you do.** The waves stop in battery saving, during a game or a film in full screen, and after a minute without a key or the mouse.
- **Your data stays here.** Nothing is sent anywhere. The list of copied text lives in memory only and skips what password managers mark as secret. Pins, to-dos, plans and sizes are in `%APPDATA%\Groundswell\groundswell.json`, copies of screenshots in `%LOCALAPPDATA%\Groundswell\Shots`.
- **File names** are collected once by a program of its own that runs for a minute or two behind everything else, and are packed into one file for each drive. After that nothing watches the disk: Windows keeps a journal of what changed, and a search reads only that. Drives without a journal, often external ones, are read again twice a day. The names never leave your computer.
- **It is light.** Panels and programs draw only when something changes. The waves are most of the work; **Waves** in the editor can turn them off or tie them to music.
- **Brightness** works for screens that can be controlled through their cable, and for laptop screens.

## Build it

With [Rust](https://rustup.rs) and the Visual Studio build tools:

```powershell
cargo build --release
```

`cargo test` runs the checks. `groundswell --stage start,quick,day` opens the pictures above far off screen with made-up contents, and `--trial` does the same with the real programs, without touching the taskbar.

`vendor` holds GPUI's Windows part with a small change: windows rest completely while nothing in them moves.

Every new version number in `Cargo.toml` that reaches `main` is built and released by GitHub Actions.

## Family

Groundswell shares its dust with [Slipcurrent](https://github.com/WTJEE/slipcurrent), a lossless music player.

The font is [Inter](https://rsms.me/inter/), under the SIL Open Font License.
