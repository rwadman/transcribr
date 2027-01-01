# transcribr

Reads PDFs, scans and photos of sheet music and writes a score that MuseScore
opens. In the desktop app you check the bars and the notes, then
export MusicXML. There is also a command-line tool.

> [!NOTE]
> **transcribr is vibe coded.** AI (Claude) wrote practically all of it: the
> code, the tests and the documentation, directed by a human. There are
> automated tests, but don't assume that a person has reviewed the code. Check
> the scores it makes before you rely on them.

## Installing

| System | Download |
|---|---|
| [macOS](#macos) 13.4 or later, Apple silicon | [transcribr-macos-arm64.dmg](https://github.com/rwadman/transcribr/releases/latest/download/transcribr-macos-arm64.dmg) |
| [Windows](#windows) 10 and 11, 64-bit | [transcribr-windows-x64-setup.exe](https://github.com/rwadman/transcribr/releases/latest/download/transcribr-windows-x64-setup.exe) |
| [Ubuntu](#ubuntu-and-debian) 24.04 or later, [Debian](#ubuntu-and-debian) 13 | [transcribr-linux-x64.deb](https://github.com/rwadman/transcribr/releases/latest/download/transcribr-linux-x64.deb) |
| [Fedora](#fedora) | [transcribr-linux-x64.rpm](https://github.com/rwadman/transcribr/releases/latest/download/transcribr-linux-x64.rpm) |

To open scores in MuseScore straight from the app, also install
[MuseScore 4](https://musescore.org).

### macOS

1. Open the downloaded `.dmg` and drag transcribr to Applications.
2. Open transcribr. macOS blocks it, because it isn't signed by an identified
   developer. Close the message.
3. Go to System Settings → Privacy & Security, scroll down to the message about
   transcribr and choose "Open Anyway".

macOS asks again after an update, but not otherwise. Intel Macs aren't supported.

### Windows

1. Run the downloaded installer.
2. Windows warns about it, because it isn't signed. Choose "More info", then
   "Run anyway".

It installs for your user only, so it doesn't need an administrator.

### Ubuntu and Debian

In the folder you downloaded it to:

```bash
sudo apt install ./transcribr-linux-x64.deb
```

### Fedora

In the folder you downloaded it to:

```bash
sudo dnf install ./transcribr-linux-x64.rpm
```

### Updating

Download the [latest release](https://github.com/rwadman/transcribr/releases/latest) and install it the same way, over the
old one. To try what's new before it's released, get the
[latest build from main](https://github.com/rwadman/transcribr/releases/tag/main-build). It may be unfinished, and work
saved with it may not open in the released version.

### Other systems, and the command-line tool

[Build them from source](docs/building.md). ARM versions of Linux and Windows
should work, but aren't tested.

## Using the app

1. Drop in a PDF or an image (PNG, JPEG, TIFF or BMP). To make one score of
   several parts, drop in a PDF for each.
   Photos are turned the right way up and flattened. If a page still isn't
   right, point at it and choose "Adjust page" to turn it or set its corners.
2. Check the bars, then the notes. Those transcribr isn't sure of are orange.
3. Export the score, or open it in MuseScore.

"Save progress" keeps unfinished work in a `.transcribr` file, which you can
open later to go on. Each window has a piece of its own: open another in a new
window from the ☰ menu.

The instruments are found in the sheet, and can be changed in the list of
staves when you check the bars, or when you export. Parts of different lengths
or in different keys are made to fit where that can be done without changing
what they play, or can go in files of their own.

In Settings (⌘, or Ctrl+,) you can choose a light or dark window, a MuseScore
file as the template for the look of your scores, where MuseScore is if the app
can't find it, and the keys. Scores can be saved for MuseScore without having it
installed. The command line only needs it to merge `.mscz` files, and finds it by the
environment variable `MSCORE_BIN`, the full path of its program file.

## Using the command line

```bash
transcribr sheet.pdf -o sheet.musicxml   # transcribe to MusicXML
transcribr --review sheet.pdf            # open the sheet in the app
transcribr --help                        # all options
```

To read scans and photos well, the command-line tool needs the
[models](docs/building.md#the-models). `cargo xtask install` includes them; a
plain `cargo install` doesn't.

## Developing

- [docs/building.md](docs/building.md): building the app and the command-line
  tool from source
- [crates/transcribr-app/README.md](crates/transcribr-app/README.md): running
  and checking the desktop app, and releasing a new version
- [ml/README.md](ml/README.md): training the symbol detector and the text reader
- [PLAN.md](PLAN.md): design, testing strategy and milestones

## License

transcribr is free software under the GNU Affero General Public License,
version 3 or later: see [LICENSE](LICENSE). [NOTICE.md](NOTICE.md) has the
credits and the licenses of the software and fonts it includes. The scores you
make with it are yours.
