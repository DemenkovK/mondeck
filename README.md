# mondeck

Monitor controls in the Windows notification area: brightness, volume, the
active input, and switches such as the USB port of a built-in KVM. mondeck
talks to the monitor over DDC/CI, the control channel that runs alongside the
picture in the video cable, so it needs no extra cable and no vendor software.

It was written for one monitor shared by two computers, a laptop on USB-C and a
desktop on HDMI. A copy runs on each of them, and either one can hand the
monitor to the other or take it back.

<p align="center">
<picture>
<source media="(prefers-color-scheme: dark)" srcset="docs/flyout-dark.png">
<img src="docs/flyout-light.png" width="360" alt="The mondeck panel with two monitors: sliders for brightness and volume, buttons for the inputs, and the USB and PBP switches of an LG 38WR85QC">
</picture>
</p>

[![Made with Slint](https://raw.githubusercontent.com/slint-ui/slint/master/logo/MadeWithSlint-logo-whitebg.png)](https://slint.dev)

## What it does

- A panel next to the notification area with sliders for brightness and
  volume, mute, buttons for the inputs, and the switches of the monitor's
  profile.
- Global hotkeys for the same actions.
- `mondeckctl`, the same from the command line, plus tools for finding out
  what a monitor supports and which values change when a setting does.
- Dark and light colours as Windows is set, in English or Russian.

It does not set the brightness of a laptop's own screen, which has no DDC/CI
and has keys of its own, and it does not reach another computer over the
network: each computer talks to the monitor through its own cable.

## Which monitors

| Feature | Works with |
|---|---|
| Brightness, volume, mute | Any monitor that answers DDC/CI. These are standard codes. |
| Inputs | Any monitor that switches on the standard code `0x60`. For the LG 38WR85QC, which does not, a profile is built in; see [LG](#lg-inputs-and-the-usb-port). |
| USB port of the KVM | LG 38WR85QC, built in. Other LG monitors with the feature most likely take the same command, with a profile of your own. |
| Picture by picture | LG 38WR85QC, built in. |

Everything was tried on one LG 38WR85QC with two computers: a laptop that has
both Intel and NVIDIA graphics, each behind a USB-C port of its own, and a
desktop with NVIDIA graphics on HDMI. Inputs were switched between USB-C and
HDMI 1, through Intel and through NVIDIA. Reports about other monitors and
graphics cards are welcome.

## Install

Download `mondeck-<version>-x64.msi` from the
[latest release](https://github.com/DemenkovK/mondeck/releases/latest) and run
it. Windows asks for administrator consent once; the installer has no
questions of its own. When it is done, the mondeck icon is in the notification
area and the panel is open.

The installer

- copies `mondeck.exe` and `mondeckctl.exe` to `C:\Program Files\mondeck`,
- adds mondeck to the Start menu,
- puts that folder on the search path, so that `mondeckctl` works in every
  terminal opened afterwards,
- makes mondeck start with Windows for the user who installs it. The menu of
  the icon switches that off.

The installer is not signed. Windows may therefore say that it "protected
your PC": choose "More info", then "Run anyway".

To update, run the installer of the newer version; your settings stay. To
remove mondeck, use "Installed apps" in the Windows settings. The
configuration and the log stay in `%APPDATA%\mondeck` and
`%LOCALAPPDATA%\mondeck`.

For an unattended installation, which does not start the program:

```powershell
msiexec /i mondeck-<version>-x64.msi /qn
```

The release also has the two programs in a zip file, for use without
installing. "Run as administrator" is only offered for an installed copy.

## Use

- A click on the icon opens the panel. Escape, a click elsewhere or another
  click on the icon closes it.
- Drag a slider, or turn the mouse wheel over it.
- A click on the speaker mutes and unmutes.
- A right click on the icon gives the menu: start with Windows, run as
  administrator, the configuration, quit.

A monitor takes about 50 ms for a command. While a slider moves, the values in
between are skipped and the monitor gets the latest one.

### Run as administrator

Some graphics drivers let only administrators send the command that certain
monitors need for switching inputs. Intel's driver is one of them; NVIDIA's is
not. When that is the case, the panel says so on the first attempt, and
`mondeckctl list` shows it in its `direct I2C` line.

"Run as administrator" in the menu of the icon then makes mondeck run with
those rights. Windows asks for consent once. After that mondeck starts as
before, without a prompt: it registers a scheduled task named `mondeck` that
starts it with the highest privileges, and every ordinary start hands over to
that task. Switching the menu item off removes the task.

The item is there for a copy installed under `Program Files`, where other
programs cannot replace the file that gets the rights. The task belongs to one
user account, which must be an administrator of the computer.

## Configuration

`%APPDATA%\mondeck\config.toml` is created on the first start and consists of
examples with explanations. The menu of the icon opens it; "Reload
configuration" applies it. To check it without the program:

```powershell
mondeckctl config check
```

Without a profile, mondeck shows what the monitor says about itself. A profile
gives the inputs names of your own, leaves out inputs that do not exist, and
adds switches. For monitors that cannot do without one, the profile is built
in, and a profile of yours for the same monitor replaces it.

```toml
[general]
language = "auto"   # or "en", "ru"

[hotkeys]
"Ctrl+Alt+Up" = "brightness:+10"
"Ctrl+Alt+Down" = "brightness:-10"
"Ctrl+Alt+1" = "input:usbc"
"Ctrl+Alt+2" = "input:hdmi1"
"Ctrl+Alt+U" = "control:usb:usbc"

[[monitor]]
# A monitor has a different id on each of its inputs: list all of them.
match = ["GSM77D2", "GSM77D3", "GSM77D4"]
name = "LG 38WR85QC"

[[monitor.input]]
id = "usbc"
name = "USB-C"
code = 0xF4
source = 0x50
value = 0xD1
seen_as = "GSM77D4"

[[monitor.input]]
id = "hdmi1"
name = "HDMI 1"
code = 0xF4
source = 0x50
value = 0x90
seen_as = "GSM77D2"

[[monitor.control]]
id = "usb"
name = "USB"
code = 0x55
toggle = 3
options = [{ id = "usbc", name = "USB-C", value = 1 }, { id = "usbb", name = "USB-B", value = 0 }]
```

Fields of an input:

| Field | Meaning |
|---|---|
| `id` | Name for actions and hotkeys. |
| `name` | Label of the button. |
| `code` | VCP code that selects the input. The standard `0x60` unless given. |
| `value` | Value for this input. |
| `source` | DDC source address, for a monitor that wants another one than the standard `0x51`. Such a command bypasses Windows and goes directly through the graphics driver. |
| `seen_as` | Hardware id under which the monitor appears on this input. It tells mondeck which input is this computer's own, when the monitor does not say. |

Fields of a control:

| Field | Meaning |
|---|---|
| `id`, `name` | As for an input. |
| `code` | VCP code of the switch. |
| `options` | The positions of the switch, each with an `id`, a `name` and the `value` to write. An option may also name a `resolution`, such as `"2560x1600"`: the size this computer's picture gets when the option is chosen, if Windows offers it. That is for options that change how much of the screen the computer has. |
| `toggle` | For a feature that only flips, whatever is written to it: the value to write for a flip. The `value` of each of the two options is then what the code reads back in that position, and mondeck writes only when the monitor is in the other one. |
| `source` | As for an input. |

Actions: `brightness:40`, `brightness:+10`, `volume:-5`, `mute`, `mute:on`,
`mute:off`, `input:<id>`, `control:<id>:<option>`, `flyout`. A hotkey for a
relative action (`+10`, `-5`) repeats while it is held.

## mondeckctl

```text
mondeckctl list                 monitors, current values, ids of inputs and switches
mondeckctl caps                 what a monitor says it supports
mondeckctl get brightness       read a value, by name or by code: 0x10
mondeckctl set 0x62 30          write a VCP code directly
mondeckctl set 0xF4 0x90 --source 0x50
                                the same from another source address
mondeckctl do input:hdmi1       run an action, as a hotkey would
mondeckctl dump                 read every code the monitor lists
mondeckctl watch                print the codes whose values change
mondeckctl config path|check    where the configuration is; check it
```

`-m N` picks a monitor by its number in `list`; `-v` reports what goes wrong
on the way. Where input switching needs administrator rights, so does
`mondeckctl`: run it from a terminal opened as administrator.

## Finding the codes of your monitor

MCCS, the standard, defines brightness (`0x10`), volume (`0x62`), mute (`0x8D`)
and the input (`0x60`). Everything else is the manufacturer's own.

**The input.** `mondeckctl list` shows the values the monitor lists for
`0x60`. To see whether writing one really switches:

```powershell
mondeckctl set 0x60 0x11
```

If the monitor does not react, it wants a command of its own; the section on
LG below shows one.

**A switch.** Start

```powershell
mondeckctl watch --all
```

and change the setting in the monitor's own menu. A line such as
`0xE7: 1 (0x0001) -> 2 (0x0002)` gives the code and both values. One pass over
all codes takes a while, so leave the setting in each position for some time.
`--all` is needed for codes the monitor does not list, and vendor codes often
are not listed. What you find goes into the profile as a `[[monitor.control]]`.

## LG: inputs and the USB port

Found on an LG 38WR85QC. Other LG monitors are reported to behave alike.

**Inputs**

- The monitor lists the standard input select `0x60` and answers reads of it,
  but ignores writes. What it reads does not change with the input either.
- LG's own command switches: VCP code `0xF4`, sent from DDC source address
  `0x50` instead of the standard `0x51`. The values are `0x90` for HDMI 1,
  `0x91` for HDMI 2, `0xD0` for DisplayPort and `0xD1` for USB-C. The first and
  the last were confirmed on the device; the other two are what the
  [ddcutil wiki](https://github.com/rockowitz/ddcutil/wiki/Switching-input-source-on-LG-monitors)
  reports for the 38BR85QC, the same monitor under its business name. That
  page lists the values for many other LG models.
- The same `0xF4` from the standard address is ignored, and the DDC interface
  of Windows cannot send from another one. So the command is written straight
  to the monitor's I2C bus through the library of the graphics card's maker:
  `ControlLib.dll` for Intel, `nvapi64.dll` for NVIDIA.
- Intel allows that write only to a process with administrator rights; hence
  [Run as administrator](#run-as-administrator).
- The command also arrives while the monitor shows another input, so a
  computer can take the monitor back.
- After a switch the monitor shows its input list for a few seconds.

**USB port**

- The monitor moves its USB port along with the input by itself. To move it
  alone, VCP code `0x55` flips it between USB-C and USB-B on any write, from
  the standard address and without special rights.
- The code reads `1` on USB-C and `0` on USB-B, as seen from the USB-C input.
- LG's own software writes `3` and offers the feature when bit `0x2000` of VCP
  `0xA1` is set, which is how to tell whether another LG monitor has it.
- For several seconds after a flip the monitor answers DDC slowly or not at
  all.

**Picture by picture**

- VCP code `0xD7`, from the standard address: `1` is off, `5` splits the
  screen into two halves, `3` into two thirds and a third. The code reads
  back the value that is set. This monitor ignored every other value that
  was tried (`0`, `2`, `4`, `6` to `12`, `16`, `17`, `32`). Its menu also
  has picture in picture, which this code does not reach; no command for it
  was looked for.
- Which input fills the second part is a setting of its own in the monitor's
  menu. Set it there once; the monitor keeps it. No command for it is known.
- Switching the main input to the one that fills the second part swaps the
  two parts. With both computers on screen, the button of the other
  computer's input therefore changes sides.
- In each mode the monitor describes itself differently to the computers.
  For two halves it asks for `1920x1600`. For two thirds it keeps asking for
  the whole `3840x1600` and fits that picture into its part itself, with
  unused space above and below; there is nothing a computer can do about
  that.
- Whether Windows follows the change depends on the graphics driver, not on
  the cable. With NVIDIA graphics it does at once, over HDMI and over USB-C
  alike: the resolution changes when the mode does, and changes back.
- With Intel graphics it does not. This was seen with Iris Xe, driver
  31.0.101.4502, on the USB-C port of the same laptop whose other USB-C port,
  wired to its NVIDIA card, behaves well with the same cable. The monitor's
  new description is there to be read over I2C, but the driver keeps the one
  it read when the cable was plugged in, and nothing short of pulling the
  cable made it look again: asking Windows to enumerate the modes, polling
  the outputs, turning the display or the monitor off and on, flipping the
  USB port, restarting the graphics driver, and the EDID management of
  Intel's own library, which this driver refuses. A smaller resolution chosen
  in Windows does not help either: the graphics card scales it into the old
  signal, and the picture ends up with bars on every side.
- mondeck sets the resolution itself where that helps: each option of the
  built-in control names the size of the picture, and it is applied when
  Windows offers it. With Intel graphics, Windows has to learn the monitor's
  timing for two halves first, once, as a custom resolution: `1920x1600` at
  59.95 Hz, pixel clock 205.25 MHz, horizontal front porch 48, sync 32,
  blanking 160, vertical front porch 3, sync 10, blanking 46, sync polarity
  positive horizontal and negative vertical. Until then the picture keeps its
  shape in its half, with unused space above and below. If the computer has
  an output on an NVIDIA card as well, using that one is the simpler cure.
- The command and its values come from the same ddcutil wiki page.

The profile for this model is built in; there is nothing to configure.

## How it is built

Four crates and a small fifth:

| Crate | Contents |
|---|---|
| `mondeck-core` | All logic that needs no hardware: parsing of MCCS capabilities and EDID, the configuration and the built-in profiles, actions, the state of a monitor, the queue of writes, the engine, the command loop. It works through the traits `Ddc` and `Backend`. |
| `mondeck-win` | The calls into Win32: DDC/CI through dxva2, direct I2C through Intel and NVIDIA, hotkeys, start with Windows, the scheduled task, windows. All `unsafe` code of the project is here. |
| `mondeckctl` | The command line tool. |
| `mondeck` | The program for the notification area: the Slint interface and what ties it to the rest. |
| `mondeck-icon` | The icon, drawn by code: for the notification area at the size needed, and as the `.ico` of the program. |

How the program works:

- The interface thread never talks to a monitor. It changes its own idea of
  the state at once and sends the writes to the DDC thread, which reports back
  with events.
- The DDC thread merges pending writes per monitor and code, and writes before
  it reads, so that what it reports already includes them.
- A monitor's capabilities take about two seconds to ask for, and the request
  sometimes fails. The answer is kept, and a failed request is repeated later.
- The panel is shown after it has drawn a first frame unseen: only then is the
  height of its content known.
- mondeck notices monitors coming and going and reads the state again, so that
  hotkeys work right after an input switch.

The interface is drawn in software, without the graphics card: the program
sits in the notification area all day and should not wake a laptop's discrete
graphics.

Libraries of the graphics card makers are loaded from the system directory
only, and programs of Windows are started by their full path: mondeck may run
with administrator rights, and a file of the same name planted somewhere else
must not get them.

## Development

```powershell
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all
```

The tests need no monitor: the engine is tested against the simulated one in
`mondeck_core::mock`. The `snapshot` test draws the panel without a screen and
saves the pictures to `target\tmp\flyout-*.png`; CI keeps them with every run.
The two pictures at the top of this page are `flyout-readme-dark.png` and
`flyout-readme-light.png` from there, copied to `docs`.

For a detailed log, set the environment variable `MONDECK_DEBUG`; the log is
`%LOCALAPPDATA%\mondeck\mondeck.log`. A copy that runs as administrator logs
to `mondeck.log` in its own folder instead, and does not create the
configuration file: the folders of the user are open to every program the
user runs, and nothing written with administrator rights should be theirs to
redirect.

The installer is built with [WiX Toolset](https://wixtoolset.org) 3.14 from
`installer\mondeck.wxs`:

```powershell
winget install WiXToolset.WiXToolset
.\scripts\build-installer.ps1
```

CI builds it on every push, then installs, updates and removes it on the
runner and checks what each step leaves behind (`installer\test.ps1`). A tag
`vX.Y.Z`, matching the version in `Cargo.toml`, publishes a release with the
installer and the zip file.

CI also holds every file to `.editorconfig` (encoding, line endings, trailing
whitespace, final newline) and searches the whole history for tokens, keys and
passwords with [gitleaks](https://github.com/gitleaks/gitleaks).

## License

mondeck is released under the [MIT License](LICENSE).

The interface is made with [Slint](https://slint.dev), used under the Slint
Royalty-free Desktop, Mobile, and Web Applications License. That license covers
Slint as part of this application; Slint itself is not under the MIT License.
