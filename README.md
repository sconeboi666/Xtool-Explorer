# xTool Explorer

See what your xTool laser or printer is doing, and everything it reports about itself, in one Windows app.

<p align="center">
  <a href="https://paypal.me/batmanbroom"><img src="docs/images/coffee.png" alt="Buy me a coffee through PayPal" width="400"></a>
</p>

![The Live screen during a job: the design, 40% done, time spent, time left and finish time](docs/images/live.png)

- **Watch a job:** its picture, percent done, time left and finish time.
- **Get a Windows pop-up** when a job finishes, an alarm goes off, or the connection drops.
- **Scan the machine** for its firmware, temperatures, settings, ink levels and more, and save the results.
- **Make a test grid tag** to find the best settings for a material, such as power, speed or lines per cm, ready to open in xTool Studio.
- **Keep your results:** save the settings that worked for each material, back them up, and swap them with xTool Studio.
- **Stay in control:** it never fires the laser, starts a job or updates firmware. See [Safety](#safety).

It doesn't replace xTool Studio, which you still need for designing and sending jobs. It talks straight to the machine over USB or your own network, with no cloud account.

> **Please read this first.** I made this for myself, and it's still being developed. Things may or may not get fixed, and there's no promise of support. You're very welcome to use it, change it or build on it.
>
> It's unofficial, and not made or supported by xTool. Check [which machines work](#which-machines-work) before you start. The screenshots show a simulated F2 Ultra UV, so the serial number and readings are made up.

## Contents

[Screens](#screens) · [Get started](#get-started) · [If it won't connect](#if-it-wont-connect) · [Which machines work](#which-machines-work) · [Safety](#safety) · [Privacy](#privacy) · [Build on it](#use-it-change-it-build-on-it) · [Support the project](#support-the-project)

## Screens

### Dashboard

Press **Scan** to read everything the machine will report, in plain English. Save it as a web page, a spreadsheet (CSV) or a full report (JSON). Saved files go to your Downloads folder, and hide network details, names and most of each serial number.

![The Dashboard after a scan, showing model, state, firmware, jobs run, temperature and work area](docs/images/dashboard.png)

### Test grid

Makes a tag covered in small test shapes, to hang by your laser. It works for every xTool laser that Studio supports, except the MetalFab metal cutter: the F1, F2, M, P, S1 and D1 families, the X1 and the Retail Marker.

![The Test grid screen, with the settings on the left and the finished tag shown on wood on the right](docs/images/grid.png)

1. Choose your machine and laser, then **Engrave** or **Cut**. When the app connects to your machine, it picks it for you. If your machine takes more than one laser, check that the right one is chosen.
2. Type your material, which is printed on the tag.
3. Choose what changes across the grid and what changes down it: power, speed, passes, frequency or lines per cm (engraving only). You only see the settings your laser has. Then set the ranges, the values that stay the same, and the grid size. Some lasers also have air assist, which is the same for every shape.
4. Check the preview, then press **Save for xTool Studio**. The file goes to your Downloads folder.
5. Open the file in xTool Studio. Every shape already has its own settings.
6. Check the settings, material and focus in Studio, then start it there.

Each test shape is a honeycomb cell with the logo inside. An engraved tag fills the cell and leaves the logo bare. A cut tag scores the logo (a light line that doesn't go through) and cuts round the cell.

The app only makes the file and never starts the laser. The starting numbers aren't recommended settings for any material. The lettering, the scored logos and the cut-out line (the hole and the tag's edge) aren't part of the test, and have their own boxes. They start at 1% power, which is too low for most things, so set those for your material.

The app remembers your numbers. To go back to a tag you saved before, choose it from **Earlier tags**. When the tag is done, press **Save a result** to keep the best setting.

### Materials

Your own list of what worked: the material, the laser settings, how it turned out and any notes.

![The Materials screen, with a list of saved settings and how each one turned out](docs/images/materials.png)

- **Add a result** by hand, or from the Test grid screen.
- **Export** one result, or tick several. Each one is saved as its own `.mxs` file. To bring it into xTool Studio, open **Materials** there and press **Import**.
- **Import** `.mxs` files exported from Studio. You can pick several at once. Pictures inside them aren't kept.
- **Back up** everything to one file, and **Restore** it later or on another PC. Restoring only adds what's missing.

Your results are kept in a folder called `xTool Explorer` in your user folder, not with the app, so updating the app doesn't touch them. The app also puts a copy in the `backups` folder there on each day you change something. That's on the same PC, so keep a backup file somewhere else too.

### Tools

![The Tools screen, with autofocus, screen control, files and search](docs/images/tools.png)

- **Autofocus:** runs the machine's own autofocus. The head moves, so it asks first and only works when the machine is idle.
- **Machine screen:** wakes the machine's screen or puts it to sleep.
- **Files on the machine:** saves the machine's log and framing path, and the job's G-code on machines that keep it.
- **Find a value:** searches every answer from the last scan.
- **Compare two scans:** shows what changed, such as ink levels.
- **Safe write test:** writes the buzzer setting back unchanged, to check that writing works.

### Camera

Takes still photos, or a new one about every second. The F2 Ultra UV has no live video, because xTool turned it off in the firmware.

## Get started

### Download it

1. Open the [latest release](https://github.com/sconeboi666/Xtool-Explorer/releases/latest) and download `xtool-explorer.exe`.
2. Open it. There's nothing to install.
3. The app isn't signed, because signing costs money, so Windows may say it protected your PC. If you're happy to go on, press **More info**, then **Run anyway**.

To update, download the newer one and replace the old one.

### Or build it yourself

1. Install Rust, the language it's written in, from [rustup.rs](https://rustup.rs). Accept the Visual Studio C++ tools if it offers them.
2. On this page, press **Code**, then **Download ZIP**, and unzip it.
3. Open the unzipped folder, right-click an empty space and choose **Open in Terminal**.
4. Run `cargo build --release`. The first build takes several minutes.
5. Open `target\release\xtool-explorer.exe`. You can copy it anywhere, or pin it to the taskbar.

### Connect to your machine

1. Close xTool Studio, and make sure the machine is on and idle.
2. Plug the machine in by USB, or put it on the same network as your PC.
3. Press **Find machines** and pick yours, or type its IP address. If Windows asks about network access, allow it.
4. If the app asks, press the button on the machine within about 15 seconds.

If xTool Studio on the same PC has already paired with the machine, the app reuses that pairing and you can skip the button. USB doesn't need the button either.

## If it won't connect

- **Close xTool Studio.** It can hold the connection to the machine, and it locks the saved pairing while it's open.
- **Turn off any VPN.** It can block the link.
- **Using USB:** use a data cable, and connect one machine at a time. Windows also needs the RNDIS driver, which makes USB act like a small network. Look in xTool Studio under **Settings > Device** to check or install it.
- **Still asked for the button:** open **Tools**, press **Get token from xTool Studio**, and paste the token beside the IP address.
- **The window won't open:** run `xtool-explorer.exe --browser` in a terminal to use the older web page version.

The **Help** screen in the app covers more problems.

## Which machines work

The app is for machines on xTool's newer "V2" firmware, including the F2 Ultra UV (firmware 40.130.021.02 or later), X1 and M2. It knows about 20 models, and can try to scan any other V2 machine with **Try everything**. Older V1 machines, such as the D1, S1 and P1, aren't supported yet.

What has been tested so far:

| Feature | F2 Ultra UV | X1 | Other V2 models |
| --- | --- | --- | --- |
| Connect and scan | Tested on a real machine, in earlier versions | Untested | Untested |
| Job picture, percent and time left | Tested on a simulated machine | Not supported | Untested |
| Test grid file | Test files in the same format open correctly in xTool Studio 1.12.8. Not yet run on a machine | Based on xTool's own X1 sample files. Not yet opened in xTool Studio or run on a machine | Settings and limits come from xTool Studio. Not yet opened there or run on a machine. Works without connecting, so older V1 machines are included |
| Materials files | Import tested with 23 files made for Studio. Exported files match them, but haven't been opened in Studio yet | Not yet opened in xTool Studio | Not yet opened in xTool Studio |
| Job state, time spent and pop-ups | Tested on a simulated machine | Untested | Untested |

If you try another model, feel free to [open an issue](https://github.com/sconeboi666/Xtool-Explorer/issues) and say what worked. Read [Privacy](#privacy) first.

## Safety

The app reads from the machine. Only three things change anything, and each one happens only when you click it:

- **Screen wake or sleep:** changes only the machine's screen.
- **Safe write test:** writes the buzzer setting back with the same value.
- **Autofocus:** runs the machine's own focus routine. The head moves, so keep clear. The app never tells the head where to go.

All three are refused unless the machine is idle. While connected, the app also checks the machine's state every 5 seconds, which only reads. It lists other commands the machine accepts, but never sends them.

Never leave a running laser unattended. A pop-up is a convenience, not a safety alarm. You use this app at your own risk.

## Privacy

Nothing goes to the cloud or to the author. Pairing tokens, which let a computer connect without the button, are only sent to your own machine.

Keep these private, because they can contain pairing tokens:

- the machine log you save from **Tools**
- `.xtool-explorer.json` in your user folder

Your materials stay on your PC. An exported result or a backup has your notes in it, but nothing about your machine except its model.

Saved dashboards, spreadsheets and reports leave tokens out, but look through them before you post one. Check screenshots for serial numbers too.

## For developers

[PROTOCOL.md](PROTOCOL.md) explains how the machines communicate, what each command does and where each fact came from.

To add a machine or a command:

1. Run `cargo run --release -- --export my-machines.json`.
2. Edit the file. `machines` links a model code to sets of commands, and `reads` lists the commands in each set.
3. Run `cargo run --release -- --machines my-machines.json`.

Only plain read commands are accepted. The app won't start if one looks like it could change something. Please don't experiment with write or movement commands on a machine you rely on, because unexpected input can move the head, fire the laser or break the firmware.

## Use it, change it, build on it

Fork it, add your own machine, or take it somewhere new. The [MIT license](LICENSE) lets you do all of that, as long as you keep the license text with it.

Bug reports, ideas and pull requests are welcome too. I work on this in my spare time and mostly for my own machines, so I may not get to everything.

## Support the project

If this helped you out, a coffee is always appreciated. Thank you!

<p align="center">
  <a href="https://paypal.me/batmanbroom"><img src="docs/images/coffee.png" alt="Buy me a coffee through PayPal" width="400"></a>
</p>

## License

MIT, see [LICENSE](LICENSE).

## Credit

The lettering on the test tags is [Inter](https://github.com/rsms/inter), SIL Open Font License 1.1 (see `LICENSE-inter`).

The window uses [GPUI Kit](https://github.com/longbridge/gpui-kit) and its Tokyo Moon theme, Apache License 2.0 (see `LICENSE-gpui-kit`).

The connection format and command list come from [ha-xtool](https://github.com/thecodingdad/ha-xtool), MIT License, Copyright (c) 2026 thecodingdad.
