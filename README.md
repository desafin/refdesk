<img src="assets/refdesk.svg" width="96" alt="refdesk icon">

# refdesk

[한국어](README.ko.md)

A desktop viewer for Linux and Windows for reading and comparing large technical PDFs and Markdown
documents side by side. Built with Rust, MuPDF and egui.

<img src="docs/images/overview.png" width="900" alt="refdesk showing two documents side by side">

## Quick start

refdesk runs on 64-bit Linux (Ubuntu 24.04 or newer; GNOME on Wayland is what it is tested on) and
on 64-bit Windows 11 and Windows 10 22H2.

### Linux

Download `refdesk-<version>-x86_64-linux.tar.gz` from
[Releases](https://github.com/desafin/refdesk/releases), then:

```sh
tar xzf refdesk-<version>-x86_64-linux.tar.gz
cd refdesk-<version>
./bin/refdesk
```

Optional: `./install.sh` adds refdesk and its icon to the application menu (`--set-default` also
makes it the default PDF viewer). On Debian or Ubuntu you can install the `.deb` instead:
`sudo apt install ./refdesk_<version>_amd64.deb`. Release builds need glibc 2.39 or newer
(Ubuntu 24.04 or newer).

### Windows

Download `refdesk-<version>-x86_64-windows-setup.exe` from
[Releases](https://github.com/desafin/refdesk/releases) and run it: it installs refdesk for your
user, without administrator rights, and adds it to the Start menu and to the **Open with** list of
PDF and Markdown files. Or download `refdesk-<version>-x86_64-windows.zip`, unpack it anywhere and
run `refdesk.exe`.

- refdesk is not signed, so Windows may show **Windows protected your PC** the first time. Click
  **More info**, then **Run anyway**.
- To make refdesk the default PDF viewer: **Settings ▸ Apps ▸ Default apps ▸ refdesk**, or
  right-click a PDF ▸ **Open with** ▸ **Choose another app** ▸ **refdesk** ▸ **Always**. The
  installer leaves your default apps alone.
- The built-in translation engine needs a model: refdesk downloads it after you accept its
  license (**View ▸ Translation Model ▸ Download a Model…**, or **Install the translation model**
  in the Start menu).
- Uninstalling (**Settings ▸ Apps ▸ Installed apps**) removes the program and keeps your data in
  `%APPDATA%\refdesk` and `%LOCALAPPDATA%\refdesk`.
  ([More](docs/guide/en/getting-started.md#windows))

Everything else is done in the app. **Help ▸ Getting Started** walks you through the first steps.

## The first five minutes

1. **Open a folder**: **File ▸ Open Folder…** (`Ctrl+Shift+O`). Its PDFs and Markdown files appear in
   the explorer on the left. ([More](docs/guide/en/getting-started.md#opening-files-and-folders))
2. **Choose a document**: click it in the explorer. Its outline appears below the explorer; click a
   heading to go there. ([More](docs/guide/en/reading.md#outline-and-section-path))
3. **Preview a link**: rest the pointer on a link. A popup shows the target; click the pin to keep
   it. Click the link to go there and press `Alt+←` to come back.
   ([More](docs/guide/en/reading.md#links-and-previews))
4. **Search everything**: **Edit ▸ Find in All Documents** (`Ctrl+Shift+F`) and type. Results from
   every open document are listed in the sidebar. ([More](docs/guide/en/search.md#searching-all-open-documents))
5. **Translate**: **View ▸ Translation Mode** (`F2`), then drag over a sentence. This needs a
   translation engine such as Ollama. ([More](docs/guide/en/translation.md))

<img src="docs/images/start-page.png" width="420" alt="The start screen on the first run"> <img src="docs/images/link-preview.png" width="420" alt="A pinned link preview">

## Features

- **Read across documents**: tabs, splits (**Tab ▸ Split Right**) and windows
  (**Window ▸ Move Tab to New Window**); the session and every reading position are restored.
- **Follow references**: link previews that can be pinned, link hints (**Go ▸ Link Hints**), and
  **Go ▸ Back** to the exact spot.
- **Search everywhere**: one document (**Edit ▸ Find…**) or all open documents at once, with
  options, scopes and a history.
- **Compare versions**: **View ▸ Compare Documents…** aligns two versions by text and lists the
  changes by section.
- **Translate as you read**: a word under the pointer or a selected passage, through Ollama, an
  OpenAI-compatible service or a built-in engine; projects can translate in the background.
- **Keep project notes**: projects that collect documents (**File ▸ New Project…**), bookmarks, marks
  and highlights with notes, stored without changing the files.
- **Read Markdown too**: `.md` files open as pages with an outline, links and images, and every
  feature above works on them.

<img src="docs/images/compare.png" width="900" alt="Two versions of a document compared, with the list of changes">

<img src="docs/images/find-all.png" width="440" alt="Results of a search in all open documents"> <img src="docs/images/translate-selection.png" width="440" alt="A selected sentence with its translation">

<img src="docs/images/marks.png" width="440" alt="Highlights and the Marks view"> <img src="docs/images/projects.png" width="440" alt="Recent projects and a project's explorer">

The screenshots use fictional PDFs in [`assets/demo/`](assets/demo/). More in the
[user guide](docs/guide/en/index.md).

## User guide

| Topic | |
|---|---|
| [Getting started](docs/guide/en/getting-started.md) | Starting refdesk, the start screen, opening files and folders, the window |
| [Reading](docs/guide/en/reading.md) | Tabs, splits and windows, zoom, links, outline, history, thumbnails, copying, Markdown documents |
| [Searching](docs/guide/en/search.md) | Find in a document and in all open documents |
| [Bookmarks, marks and highlights](docs/guide/en/marks.md) | Places and notes kept outside the PDF |
| [Comparing versions](docs/guide/en/compare.md) | Two versions side by side and the list of changes |
| [Projects](docs/guide/en/projects.md) | Collecting and importing documents, the project trash |
| [Translation](docs/guide/en/translation.md) | Using translation and setting up a translation engine |
| [Keyboard shortcuts](docs/guide/en/shortcuts.md) | Every shortcut, by menu |
| [Settings and data](docs/guide/en/settings.md) | The settings file and where data is kept |
| [Command line](docs/guide/en/command-line.md) | Options for starting refdesk from a terminal |
| [Building from source](docs/guide/en/building.md) | Building refdesk and the built-in translation engine |

Common shortcuts (all of them: **Help ▸ Keyboard Shortcuts**, `F1`):

| Shortcut | Action |
|---|---|
| `Ctrl+O` / `Ctrl+Shift+O` | Open file / folder |
| `Ctrl+P` / `Ctrl+Shift+P` | Quick open / command palette |
| `Ctrl+F` / `Ctrl+Shift+F` | Find in this document / in all documents |
| `Alt+←` / `Alt+→` | Back / forward |
| `Ctrl+D` / `Ctrl+H` | Bookmark / highlight |
| `F2` / `Shift+F2` | Translation mode / translate selection |
| `Ctrl+\` | Split right |
| `F1` | Keyboard shortcuts |

## Limitations

- Linux and Windows on x64 only (no ARM64). On Linux, tested primarily on Ubuntu with GNOME on
  Wayland.
- File-manager drag-and-drop is unavailable on Wayland; use the Open or project import commands.
  On Windows, files dragged from Explorer open.
- On Windows, window positions on the screen are not restored, and the downloads are not signed.
- The built-in translation engine of the release downloads needs a processor with AVX2 (most PCs
  from 2013 on); on older processors use Ollama or another server.
- Shortcuts cannot yet be customized.
- Highlights stay at their page positions if the PDF content changes.
- Comparison is text-based; changes inside images are not detected.
- Documents cannot be edited or printed.

## License and acknowledgements

AGPL-3.0-or-later. See [`LICENSE`](LICENSE) and
[`THIRD-PARTY-NOTICES.md`](THIRD-PARTY-NOTICES.md) (Linux) and
[`THIRD-PARTY-NOTICES-windows.md`](THIRD-PARTY-NOTICES-windows.md) (Windows) for license details. The
demo PDFs are fictional.

Design references and their licenses are listed in [`docs/REFERENCES.md`](docs/REFERENCES.md).
