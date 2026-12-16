[한국어](../ko/getting-started.md)

# Getting started

## Download and start refdesk

refdesk runs on 64-bit Linux with glibc 2.39 or newer (Ubuntu 24.04 or newer) and on 64-bit
Windows 11 and Windows 10 22H2. There is no build for ARM processors.

### Linux

This is the only part of the guide that uses a terminal.

1. Open the [Releases page](https://github.com/desafin/refdesk/releases) and download
   `refdesk-<version>-x86_64-linux.tar.gz`.
2. Unpack it and start refdesk:

   ```sh
   tar xzf refdesk-<version>-x86_64-linux.tar.gz
   cd refdesk-<version>
   ./bin/refdesk
   ```

3. Optional: run `./install.sh` in the same folder. It copies refdesk to `~/.local/bin` and adds it
   to the application menu, so you can start it from there and choose it in the file manager's
   **Open With** list. `./install.sh --set-default` also makes it the default PDF viewer;
   `./uninstall.sh` removes it again.

On Debian or Ubuntu you can install the `.deb` package from the same page instead:
`sudo apt install ./refdesk_<version>_amd64.deb`.

### Windows

1. Open the [Releases page](https://github.com/desafin/refdesk/releases) and download
   `refdesk-<version>-x86_64-windows-setup.exe` (the installer) or
   `refdesk-<version>-x86_64-windows.zip` (nothing to install: unpack it anywhere and run
   `refdesk.exe` in the folder).
2. Run the installer. It installs refdesk for your user only, in
   `%LOCALAPPDATA%\Programs\refdesk`, without asking for administrator rights. It adds
   **refdesk** and **Install the translation model** to the Start menu (in a **refdesk** folder),
   and a desktop shortcut if you tick it.
3. refdesk is not signed, so the first time Windows may show **Windows protected your PC**
   (SmartScreen) for the installer or for `refdesk.exe`. Click **More info**, check that the app is
   `refdesk-<version>-x86_64-windows-setup.exe` or `refdesk.exe`, then click **Run anyway**.

The installer puts refdesk in the **Open with** list of PDF and Markdown files, but it does not make
refdesk the default app; Windows leaves that choice to you. To open PDFs with refdesk by default:

- **Settings ▸ Apps ▸ Default apps**, search for **refdesk**, and set it for `.pdf` (and `.md`,
  `.markdown` if you like), or
- right-click a PDF in Explorer ▸ **Open with** ▸ **Choose another app**, select **refdesk** and
  click **Always**.

With the zip, choose **Choose another app** ▸ **Choose an app on your PC** and pick `refdesk.exe`.

To update, run the installer of the new version; a running refdesk is closed first. To uninstall,
use **Settings ▸ Apps ▸ Installed apps ▸ refdesk ▸ Uninstall** (with the zip, delete the folder).
Your settings, sessions and models stay; see [Settings and data](settings.md#where-refdesk-keeps-its-data).

If refdesk is already running, a file opened from the file manager opens as a tab in the running
window.

## The start screen

When no document is open, refdesk shows the start screen.

<img src="../../images/start-page.png" width="800" alt="The start screen with the 'New to refdesk?' line, the open buttons and the shortcut list">

1. The first time, a line **New to refdesk?** appears at the top. Click **Getting Started** to open
   a short in-app guide with a button for each first step. **Help ▸ Getting Started** opens it at
   any time.
2. Click **Open a file**, **Open a folder** or **New project** to begin.
3. Once you have used refdesk, the lists **Recent projects**, **Recent folders** and **Recent
   documents** appear. Click an entry to open it again. A file that no longer exists is dimmed.

## Opening files and folders

To read a few documents (PDF or Markdown):

1. Choose **File ▸ Open File…** (`Ctrl+O`).
2. Select one or more files in the file chooser and confirm.
3. Each document opens in a tab. A document that is already open is not opened twice; refdesk goes
   to its tab.

To work with a folder of documents:

1. Choose **File ▸ Open Folder…** (`Ctrl+Shift+O`) and pick the folder.
2. The **Explorer** on the left lists the folder's documents and sub-folders. Folders without
   documents are hidden. Type in **Filter file names** to narrow the list.
3. Click a file to open it in a *preview tab* (its title is in italics). The next file you click
   replaces it. Double-click a file, or double-click the tab title, to keep the tab.
4. Right-click a file for more: **Open in Background Tab**, **Open in Split Beside**,
   **Open in New Window**, **Copy Path** and **Show in File Manager**.

On Windows you can also drag PDF and Markdown files, or a folder, from Explorer onto a refdesk
window. (On Linux, Wayland does not pass dragged files to refdesk.)

To open something you had open before, choose **View ▸ Quick Open…** (`Ctrl+P`) and type part of
its name. The list contains the open tabs, recent documents and the files of the open folder.

refdesk remembers what was open. When you start it again, your windows, tabs and reading
positions come back, and a document you open again starts where you left it.

## The parts of the window

<img src="../../images/overview.png" width="900" alt="A window with the menu bar, the sidebar with explorer and outline, two documents side by side and the status bar">

- **Menu bar**: **File**, **Edit**, **View**, **Go**, **Tab**, **Window** and **Help**. Every
  command is also in the **Command Palette…** (`Ctrl+Shift+P`): type part of its name and press
  `Enter`.
- **Sidebar** on the left (**View ▸ Toggle Sidebar**, `F9`). The buttons at its top switch between
  four views:
  - **Files**: the **Explorer** above and the **Contents** (outline of the current document)
    below. Click a section's header to fold it; drag the border between them to resize.
  - **Search**: search in all open documents (see [Searching](search.md)).
  - **Pages**: page thumbnails (see [Reading](reading.md#page-thumbnails)).
  - **Marks**: bookmarks, marks and highlights (see [Bookmarks, marks and highlights](marks.md)).
- **Tabs**: one per document. Each window can be split into several panes, each with its own tabs
  (see [Reading](reading.md#tabs-splits-and-windows)).
- **Section path** above the page: where you are in the outline, for example
  `4 Process lifecycle › 4.1 Startup`. Click a part to go to that section.
- **Status bar** at the bottom: back and forward buttons, the page number (click it to go to a
  page), the zoom controls, the **Translate** switch, and short messages at the right end.

## Getting help

The **Help** menu, the last one in the menu bar:

- **Getting Started**: the first steps, each with a button that does it.
- **Keyboard Shortcuts** (`F1`): every command with its shortcut, by menu. Type in the filter box
  to find a command by name or key.
- **User Guide (online)**: opens this guide in your browser, in the language of the interface. If
  no browser can be started, the status bar shows the address.
- **Report an Issue**: opens the project's issue tracker.
- **About refdesk**: the version, the licence and the address of the project.

Next: [Reading](reading.md).
