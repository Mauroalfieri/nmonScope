<p align="center">
  <img src="assets/icon/png/nmonscope-128.png" width="128" height="128" alt="nmonScope icon">
</p>

# nmonScope

A fast desktop application to explore, chart and analyse [nmon](https://nmon.sourceforge.io/) performance files
from AIX and Linux servers. It loads hundreds of files from several servers at once, finds the periods in which a
resource was critical, shows which signals came before them and estimates where the next problems are likely.

Written in Rust with [egui](https://github.com/emilk/egui): a single native executable for macOS, Windows and Linux,
with no runtime to install.

Documentation: the [nmonScope wiki](https://github.com/Mauroalfieri/nmonScope/wiki) explains every view, the
analysis rules, the command line and how to record nmon data.

The interface is available in **English (US)** and **Italian**, and starts in English. Other languages can be added
with a plain text file, without recompiling (see [Languages](#languages)).

## Features

**Loading**
- Open single `.nmon` files or whole folders (sub-folders included), or drag them onto the window.
- Several servers at once: files are grouped by host and merged in time order.
- Parallel parsing: about 1,800 daily files load in roughly 15 seconds on a recent laptop.

**Period strip**
- One row per server, coloured by peak load relative to the thresholds (from below 40 % to over the threshold),
  with critical events marked.
- Drag on the strip to zoom into an interval, down to the single minute; click a day or an hour to open it.
- Quick ranges: last 24 hours, 3 days, 7 days or the whole period; dates can also be typed.
- «‹ Whole period» brings the strip and the charts back to all the data.

**Trends**
- Charts for any nmon section (CPU_ALL, MEM, DISKBUSY, JFSFILE, NET, per-CPU sections…) and any of its columns,
  for one or more servers.
- Threshold lines and critical periods highlighted on the charts.
- Zoom by clicking two points on a chart (start and end), and repeat down to the minute. Horizontal scrolling
  moves the period in time; «‹ Back» returns to the previous period. The period strip follows every
  change.
- List of critical events with severity (high / medium / low). Open an event to see the indicators around it, in %
  of their thresholds, with the warning window before it.

**Processes** — needs files recorded with `nmon -T` (TOP and UARG sections)
- Processes active in the period, grouped by PID, command, or command plus arguments.
- %CPU, %Usr or %Sys, average and peak, user, number of samples, first and last time seen; search and minimum
  filter.
- Time chart of the selected processes, as lines or stacked area, with the same zoom as the trend charts.

**Predictive analysis**
- Configurable thresholds for CPU busy, CPU I/O wait, memory, swap, busiest disk, fullest filesystem and total
  network (absolute values or percentiles), plus minimum duration and merge gap.
- Signals that anticipate critical events: which indicators were elevated or rising in the minutes before.
- Recurrence: at which hours and days critical events repeat.
- Next 24 hours: hourly risk per server, resources trending towards their threshold with an estimated time,
  warnings.
- Indicators that are over threshold most of the time are reported separately, so they do not hide everything else.

**Other**
- Light and dark theme.
- Interface language menu in the top right corner; the choice is remembered.
- A command-line check mode that prints the analysis without opening the window.

## Download and install

Ready-made builds are attached to each [release](../../releases), built automatically by GitHub Actions:

| System | File | How to start it |
| --- | --- | --- |
| macOS 11+ (Apple Silicon and Intel) | `nmonScope-macos-universal.dmg` | Open the disk image and drag **nmonScope** to Applications. |
| Windows 10/11 (64-bit) | `nmonScope-windows-x86_64.zip` | Unzip (keep the `lang` folder next to the `.exe`) and double-click `nmonScope.exe`. |
| Linux x86_64 | `nmonScope-linux-x86_64.tar.gz` | `tar xzf nmonScope-linux-x86_64.tar.gz && ./nmonScope` |

Notes:
- **macOS**: the app is not signed with an Apple developer certificate. The first time, right-click the app and
  choose **Open**, or allow it in System Settings → Privacy & Security.
- **Windows**: SmartScreen may warn about an unknown publisher; choose **More info → Run anyway**.
- **Linux**: a desktop session (X11 or Wayland) with OpenGL is required. File dialogs use the XDG desktop portal,
  available on all mainstream desktops.

On Linux the archive also contains `nmonScope.png` and `nmonScope.desktop`. To add nmonScope to the applications
menu with its icon:

```bash
mkdir -p ~/.local/bin ~/.local/share/applications ~/.local/share/icons/hicolor/256x256/apps
cp nmonScope ~/.local/bin/ && cp -R lang ~/.local/bin/
cp nmonScope.png ~/.local/share/icons/hicolor/256x256/apps/
cp nmonScope.desktop ~/.local/share/applications/
```

## Usage

1. Start the application and load data with **Add nmon files** or **Add folder**, or by dragging files and folders
   onto the window.
2. Choose the period on the strip at the top: drag to zoom, click a day or an hour, or use the quick ranges.
3. **Trends**: pick servers, resources (nmon sections) and columns on the left. Click two points on a chart to zoom
   in, scroll horizontally to move in time, and use «‹ Back» to go back. Click an event on the right to highlight
   it, or open its detail.
4. **Processes**: choose the grouping and the metric, select processes in the table (or use **Select top N**) and
   press **Draw chart**.
5. **Predictive analysis**: adjust thresholds and parameters, then press **Run analysis again**.
6. To change the interface language, use the menu with the globe icon in the top right corner.

Keyboard: `Esc` cancels the first click of a chart selection, or closes an event detail.

### Command line

```bash
# open files or folders directly
nmonScope /data/nmon/server1 /data/nmon/server2/server2_261001_0000.nmon

# print an analysis summary without opening the window (files or folders)
nmonScope --check /data/nmon/server1

# also write the list of critical events to a text file
NMON_EVENTS=events.txt nmonScope --check /data/nmon/server1

# start in a given language for this run only (the saved choice is not changed)
nmonScope --lang it_IT /data/nmon/server1

# load the data, open a view, save a screenshot of the window and exit
nmonScope --screenshot out.png --view andamento [--dark] [--event] [--detail] /data/nmon/server1
```

`--view` accepts `andamento` (trends), `processi` (processes) or `analisi` (predictive analysis).

## Recording nmon data

nmonScope reads the files written by nmon in spreadsheet mode. Record on every server you want to watch, one file per
day, starting at 00:00. Full details are in the [wiki](https://github.com/Mauroalfieri/nmonScope/wiki/Recording-nmon-data).

### Options nmonScope needs

```bash
nmon -f -T -s <seconds> -c <count> -m <directory>
```

| Option | Meaning | Why it is needed |
| --- | --- | --- |
| `-f` | spreadsheet mode: writes `<host>_<YYMMDD>_<HHMM>.nmon` and runs in the background | the only format nmonScope reads |
| `-T` | top processes with their command lines (`TOP` and `UARG` sections) | without it the **Processes** view is empty |
| `-s` | seconds between samples | resolution of charts and events |
| `-c` | number of samples | `-s` × `-c` = 86,400 covers exactly 24 hours |
| `-m` | output directory | keeps each server's files together |

Everything else the analysis uses is recorded by default: `CPU_ALL` (CPU busy and I/O wait), `MEM` or `MEMNEW`
(memory, and swap on Linux), `DISKBUSY` (busiest disk), `JFSFILE` (fullest filesystem) and `NET` (network). Do not
use `-J` on Linux (it turns off `JFSFILE`), nor `-x`/`-X` (they impose their own interval).

### Daily schedule at 00:00

Create the output folder once (`mkdir -p /var/log/nmon`), then add **one** of these lines to root's crontab
(`crontab -e`). `0 0 * * *` means every day at 00:00; each run lasts 24 hours.

| Interval | crontab line |
| --- | --- |
| 1 minute (1,440 samples) | `0 0 * * * /usr/bin/nmon -f -T -s 60 -c 1440 -m /var/log/nmon >/dev/null 2>&1` |
| 5 minutes (288 samples, recommended) | `0 0 * * * /usr/bin/nmon -f -T -s 300 -c 288 -m /var/log/nmon >/dev/null 2>&1` |
| 10 minutes (144 samples) | `0 0 * * * /usr/bin/nmon -f -T -s 600 -c 144 -m /var/log/nmon >/dev/null 2>&1` |

- Check the path with `which nmon`: on AIX `/usr/bin/nmon` is the built-in `topas_nmon`; on Linux install the
  `nmon` package.
- Run it as root so that all processes and disks are recorded.
- 1 minute suits troubleshooting, 5 minutes everyday monitoring, 10 minutes long-term trends. With 10-minute data set
  the warning-sign window in **Predictive analysis** to 60 minutes or more.
- To start recording today without waiting for midnight, and to restart after a reboot, see the
  [wiki](https://github.com/Mauroalfieri/nmonScope/wiki/Recording-nmon-data#starting-today-without-waiting-for-midnight).

Delete old files with a second line, for example keeping 90 days:

```cron
30 0 * * * find /var/log/nmon -name '*.nmon' -mtime +90 -exec rm -f {} \;
```

## Building from source

On every system you need [Rust](https://rustup.rs/) stable, version 1.85 or newer (the project uses the 2024
edition). The `rust-toolchain.toml` file selects the stable toolchain automatically.

```bash
git clone https://github.com/<account>/nmonScope.git
cd nmonScope
cargo run --release
```

The executable is written to `target/release/nmonScope` (`nmonScope.exe` on Windows). It is
self-contained and can be copied to another machine running the same system.

### macOS

Install the Xcode command line tools (`xcode-select --install`), then:

```bash
cargo build --release
```

To build a universal app (Apple Silicon + Intel) and a disk image in `dist/`:

```bash
scripts/bundle_macos.sh
```

On Apple Silicon Macs make sure the native toolchain is used: `rustup show` should report
`aarch64-apple-darwin`. A toolchain running under Rosetta builds a slower Intel binary.

### Windows

Install Rust with `rustup-init.exe` and the **Desktop development with C++** workload of the
[Visual Studio Build Tools](https://visualstudio.microsoft.com/visual-cpp-build-tools/), then:

```powershell
cargo build --release
```

The release build opens no console window; `--check` still prints to the terminal it was started from.

### Linux

Install a C toolchain and the windowing libraries. On Debian or Ubuntu:

```bash
sudo apt install build-essential pkg-config libxkbcommon-dev libwayland-dev libxcb-render0-dev \
  libxcb-shape0-dev libxcb-xfixes0-dev libgl1-mesa-dev
```

On Fedora:

```bash
sudo dnf install gcc pkgconf-pkg-config libxkbcommon-devel wayland-devel libxcb-devel mesa-libGL-devel
```

Then:

```bash
cargo build --release
```

### Application icon

The icon (an «nS» monogram whose stroke turns into a load wave, inside a thin eyepiece ring) lives in
`assets/icon/`:

| File | Used for |
| --- | --- |
| `nmonscope.svg` | master drawing |
| `nmonscope-small.svg` | simplified drawing for 16–48 px (thicker strokes) |
| `png/nmonscope-{16…1024}.png` | window icon and header logo (embedded with `include_bytes!`), Linux package |
| `nmonscope.icns` | macOS app bundle (`scripts/bundle_macos.sh`) |
| `nmonscope.ico` | Windows executable resource (`build.rs`, via `winresource`) |
| `favicon.ico` | 16/32/48 px favicon |

After changing the drawing, export the PNG, `.ico` and `.icns` files again and rebuild.

### Automatic builds and releases

`.github/workflows/build.yml` builds macOS (universal `.dmg` and `.zip`), Windows (`.zip`) and Linux (`.tar.gz`)
on every push to `main` and on pull requests; the files are available as workflow artifacts. Pushing a version tag
publishes them as a GitHub Release, together with the application icon (`nmonScope-icon.svg`,
`nmonScope-icon-512.png`). Every build carries the icon: inside the macOS app, embedded in `nmonScope.exe` (plus
`nmonScope.ico`), and as `nmonScope.png` with a `nmonScope.desktop` entry in the Linux archive:

```bash
git tag v0.1.0
git push origin v0.1.0
```

## Languages

Interface texts live in the `lang` folder, one file per language named after its locale code: `en_US.lng`,
`it_IT.lng`, …

```
# comment
view.trend = Trends
status.analysis_done = Analysis complete: {events} on {servers}.
```

- One `key = text` per line; lines starting with `#` are comments; `\n` starts a new line.
- Words in braces such as `{n}` or `{server}` are placeholders filled in by the program: keep them as they are.
- `language.name` is the name shown in the language menu; `date.*` and `num.decimal` set the order of dates and the
  decimal separator; `date.short_dt` uses [strftime](https://docs.rs/chrono/latest/chrono/format/strftime/) codes;
  `count.*.one` / `count.*.other` hold the singular and plural forms.

**Where the files are read from.** At start-up the program looks for a `lang` folder next to the executable (inside
the macOS app: `nmonScope.app/Contents/Resources/lang`), then in the current folder. The English and Italian
files are also built into the executable, so it works without the folder; a file on disk always takes precedence, so
texts can be corrected without recompiling. Keys missing from a language fall back to English.

**Adding a language.** Copy `en_US.lng` to, for example, `fr_FR.lng`, translate the texts and change
`language.name`. Put the file in the `lang` folder next to the executable: it appears in the menu at the next start.
To build it into the executable as well, add it to the `BUILTIN` list in `src/i18n.rs`.

**Saved choice.** The language picked in the menu is stored in `~/Library/Application Support/nmonScope/language`
(macOS), `%APPDATA%\nmonScope\language` (Windows) or `~/.config/nmonScope/language` (Linux). Without it the
interface starts in English.

## Fonts

On macOS the interface uses the system font Avenir Next. On Windows and Linux, where it is not available, egui's
built-in font is used: everything works, but the look is slightly different.

## Project layout

```
src/main.rs      start-up, command-line options, parallel loading
src/i18n.rs      interface translations (reads lang/*.lng)
src/data.rs      nmon parser, tables, date and number formatting
src/analysis.rs  indicators, thresholds, critical events, precursors, recurrence, forecast, processes
src/app.rs       user interface (period strip, Andamento, Processi, Analisi predittiva)
src/theme.rs     colours, fonts and widget style
lang/            interface language files (en_US.lng, it_IT.lng)
scripts/         macOS app bundling
```
