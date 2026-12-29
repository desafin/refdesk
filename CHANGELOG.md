# Changelog

All notable changes to refdesk are listed here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow
[Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Translation

- refdesk now downloads the translation model itself. **View ▸ Translation Model ▸ Download a
  Model…** (also in the command palette, and as a button where a translation fails for want of
  the model) shows the model, its size, its source and its license, and downloads it (about
  2.5 GB) only after you click **Accept and Download**. The status bar shows the progress with
  **Stop**, refdesk stays usable meanwhile, and a stopped or broken download continues the next
  time. The file is checked (size and SHA-256) before it is used, and is used right away.
- `refdesk --install-model` opens the same dialog, in the refdesk that is already running if there
  is one. The Start menu's **Install the translation model**, the new **Download the translation
  model** choice on the last page of the Windows installer (off by default, not shown when a model
  is there), `refdesk-install-model` (.deb) and `install-model.sh` (tar.gz) all run it.
  `install-model.ps1` is gone from the Windows downloads.
- This download is the only time refdesk connects to the internet. A proxy is taken from
  `HTTPS_PROXY`, `ALL_PROXY` and `NO_PROXY`.

### Capture

- A capture whose save takes longer than its notice lasts (a slow disk, or a save line busy with
  a capture series) now keeps the notice up until the save is done, and then shows where the file
  went or why it was not saved. The notice used to disappear after six seconds and the outcome was
  lost, including an error.

### Bookmarks, highlights and translations

- Bookmarks, marks and highlights are no longer lost when saving them fails once (a full disk, or
  another program holding the file). refdesk used to give up until the next change, and quitting
  before that lost them; it now tries again every few seconds and once more when you quit. The same
  goes for remembered translations.

### For developers

- `docs/OVERVIEW.md` shows how refdesk is built in ten diagrams, from the two crates and the
  threads to the build and release. It is in Korean, like `docs/ARCHITECTURE.md`.
  `scripts/render-diagrams.sh` redraws the diagrams from their Mermaid sources.
- The session, the marks and the remembered translations are saved by one implementation
  (`crates/app/src/persist.rs`), and work that runs once on a thread and hands back one result
  goes through `crates/app/src/task.rs`. The tests of a long source file are now in a file next
  to it (`foo/tests.rs`). Apart from the fix above, refdesk behaves as before.

## [0.6.0] - 2026-12-18

### Capture

- **Edit ▸ Capture Series**: every rectangle you drag is saved straight into the capture folder,
  until `Esc`, a right click or the command again ends it. The view shows how many were saved, and
  you can scroll to other pages between drags. The files are numbered in the order you dragged.
- Saved captures are now named `document_p12_L8_001.png`: the page, the line (the topmost text
  line the rectangle covers, counted as you see the lines from the top of the page: a table row
  or two columns side by side are one line) and a number that counts the captures of that
  document in the folder and goes on after a restart. Existing files are never overwritten.
  Captures saved under the old names (`document-p12-20260102-030405.png`) are left as they are.
- **Edit ▸ Capture Settings** saves captures as PNG or JPEG (`[capture] format`, `jpeg_quality` in
  the settings file); the clipboard still gets the image itself. The same menu has **Choose
  Capture Folder…** and **Open Capture Folder**. The folder chosen in the menu wins over
  `[capture] dir`.

## [0.5.1] - 2026-12-17

The first release for Windows. 0.5.0 was tagged but never published because a test failed on
the build machine, so its changes, listed below, are released here. Nothing else changed.

### Windows

- refdesk now runs on Windows 11 and Windows 10 22H2 (x64). Download
  `refdesk-0.5.1-x86_64-windows-setup.exe` (installs for your user only, without administrator
  rights) or the portable `refdesk-0.5.1-x86_64-windows.zip` (unpack it and run `refdesk.exe`).
- Every feature works as on Linux, including the built-in translation engine, which uses the
  graphics card through Vulkan when its driver provides it and the processor otherwise. Download
  its model with **Install the translation model** in the Start menu, or run `install-model.ps1`
  from the refdesk folder.
- The installer adds refdesk to the Start menu, to the **Open with** list of PDF and Markdown
  files and to **Settings ▸ Apps ▸ Default apps**. It does not change your default apps: choose
  refdesk there, or right-click a PDF ▸ **Open with** ▸ **Choose another app** ▸ **Always**.
  Uninstalling removes the program but keeps your settings, sessions and models.
- refdesk is not signed. The first time, Windows may show "Windows protected your PC": click
  **More info**, then **Run anyway**.
- What is different on Windows: settings are kept in `%APPDATA%\refdesk`, sessions, history and
  models in `%LOCALAPPDATA%\refdesk`, captures in `Pictures\refdesk` and new projects in
  `Documents\refdesk`. The menus follow the Windows display language, Korean text uses Malgun
  Gothic, and PDF and Markdown files dragged from Explorer onto a window open there (Wayland does
  not allow this on Linux). No console window opens with refdesk; `refdesk --help` and
  `--version` print in the terminal they are run from.
- Link safety on Windows: links never start programs or files that Windows runs (`.exe`, `.bat`,
  `.cmd`, `.ps1`, `.lnk`, `.msi`, `.js`, `.vbs`, `.reg` and the other types Windows marks as
  dangerous), and links and Markdown images never reach another computer (`\\server\share\…`,
  `file://server/…`), so Windows does not send your sign-in to it. Other local files open only
  after you confirm, as on Linux.
- File names: project, folder and capture names that Windows cannot store (`\ / : * ? " < > |`,
  a dot or space at the end, `CON`, `NUL`, `COM1` …) are refused or adjusted, renaming that only
  changes upper and lower case works, and the same document opened through paths that differ in
  case is one document. Files with the hidden attribute are hidden like dot files.
- Not yet on Windows: window positions are not restored, and there is no ARM64 build.

### Also changed

- Markdown documents that name fonts the system does not have open at once; on Windows this took
  minutes before. Missing characters are looked up in the system fonts once per script, so pages
  with many of them draw faster on Linux too.
- A project name made only of dots is no longer accepted (it created the project in the parent
  folder), and pasted `file://` lines with characters that are not UTF-8 now find their file.
- Only a Korean language setting (`ko`, `ko_KR` …) shows the Korean interface; other languages
  whose code starts with `ko` get English.
- Each download lists the third-party software it contains in `THIRD-PARTY-NOTICES.md`. The
  Windows list differs (Windows libraries, the Microsoft Visual C++ runtime next to `refdesk.exe`);
  in the repository it is `THIRD-PARTY-NOTICES-windows.md`.

## [0.5.0] - 2026-12-16

Tagged but not published. Its changes were first released in 0.5.1.

## [0.4.1] - 2026-12-15

### Installing

- `install.sh` and `uninstall.sh` rebuild the icon cache in `~/.local/share/icons/hicolor` when
  there is one. A cache left by another program (Chrome makes one) hid the app icon after
  installing 0.4.0 from the tarball. The `.deb` was not affected.

## [0.4.0] - 2026-12-11

### Markdown

- Markdown files (`.md`, `.markdown`) open for reading wherever a PDF opens: the file chooser, the
  command line (with `#page=N`), the file manager (`text/markdown`), the explorer, quick open,
  recent documents and projects. MuPDF lays them out into pages of a fixed width, shown without
  gaps as one sheet, so search, links, the outline, bookmarks, marks, highlights, translation,
  comparison and captures work on them as on a PDF.
- Supported: CommonMark with tables, task lists, strikethrough, footnotes, autolinks and heading
  ids (`{#id}`); front matter is hidden and `<script>` dropped. Local PNG, JPEG, GIF and SVG images
  are shown (also from HTML `<img>` with `width`/`height`), shrunk to the page; internet images are
  not downloaded and show their description.
- The outline comes from the headings and goes to the heading itself. Links to `#heading` stay in
  the document; links to another `.md` or `.pdf` open it in a tab (at `#heading` or `#page=N`);
  other local files open with their default program after a confirmation (never files that can
  run).
- **View ▸ Markdown Line Length** (`markdown_line_length` in `config.toml`): narrow, normal or wide
  pages. Changing it lays open Markdown documents out again.
- Importing a Markdown document into a project also copies the local images it shows from its
  folder, at the same relative place; the summary counts images outside the folder.
- Characters missing from a document's fonts (Korean, symbols) are now taken from the system's fonts
  instead of showing as boxes, in PDFs too.

### App icon

- A new app icon, two pages side by side on a blue tile, replaces the placeholder. It appears in the
  application menu, the dock and the window switcher once refdesk is installed (`install.sh` or the
  `.deb`).
- The README, the user guide, **Help ▸ About** and the application menu entry now mention
  Markdown.

## [0.3.0] - 2026-12-02

### Help

- Added a **Help** menu: **Getting Started** opens an in-app page with the first steps, each with a
  button that does it; **Keyboard Shortcuts** (F1) lists every command with its shortcut, by menu,
  with a filter; **User Guide (online)** opens the guide in the interface language; **Report an
  Issue** and **About refdesk** (version and licence).
- The start screen links to **Getting Started**, and on the first run it shows a "New to refdesk?"
  line at the top.
- Added a user guide in English and Korean (`docs/guide/`), from download to every feature. It is
  included in the release bundles under `share/doc/refdesk/guide/` (`/usr/share/doc/refdesk/guide/`
  in the `.deb`).
- The README now covers the quick start and the first five minutes and links to the guide.
- Shortcuts are written the same way everywhere (menus, command palette, tooltips, start screen,
  help pages and guide): `Alt+←`, `Ctrl+=`, `Ctrl+\` instead of `Alt+Left`, `Ctrl+Equals`,
  `Ctrl+Backslash` in the menus.

## [0.2.0] - 2026-11-28

### Translation

- Added HTTPS and environment-variable bearer-token support for OpenAI-compatible servers.
- Added automatic local-model fallback when the configured server is unavailable; release builds
  include the llama.cpp engine without bundling model weights.
- Added an installer that asks users to accept the Gemma Terms and verifies the downloaded model.

## [0.1.0] - 2026-11-27

The first public release: a desktop viewer for reading several software documentation PDFs at
once, for Linux x86_64 (GNOME on Wayland; built on Ubuntu 24.04).

### Opening documents

- Open PDFs from the file chooser (several at once), from the command line
  (`refdesk a.pdf b.pdf`, `a.pdf#page=12`) or from the file manager through the `.desktop` entry.
- A single instance: opening a file while refdesk runs adds a tab to the running window.
- Opening a document that is already open goes to its tab. Broken or missing files show the
  error and the path in the tab instead of closing the app. Password-protected PDFs ask for
  the password.

### Reading

- Continuous vertical scrolling with the wheel, touchpad, scroll bar and keyboard; adjustable
  scroll speed that is remembered.
- Zoom to fit width, fit page or a given ratio; Ctrl+wheel zooms around the pointer; − / +
  buttons and a zoom menu in the status bar; area zoom (Z) and back to the previous zoom
  (Shift+Z). The view never goes blank while zooming.
- Every page is rendered in the background when a document opens, so jumping anywhere shows
  the page at once. Rendering and text extraction never block the window.
- Go to page (Ctrl+G), page labels (i, ii, A-1 …) and the current page and zoom in the status
  bar.
- Light, dark or system theme, and a dark page mode that inverts brightness only, keeping
  colours and leaving pictures as they are.
- A thumbnail grid of the pages in the sidebar, optionally only the pages with search results.

### Tabs, splits and windows

- Tabs that can be reordered and closed, and split left, right, up or down by dragging.
- Duplicate a view to read two places of the same document side by side.
- Move a tab to a new window or to another window, and merge all windows, from the tab menu or
  with shortcuts. Each window has its own sidebar.
- Reopen closed tabs (Ctrl+Shift+T).

### Links, history and outline

- Internal links jump to the exact place on the target page; links to other PDFs open them.
  Ctrl+click or middle click opens in a new tab, Ctrl+Shift+click in the split beside.
- Back and forward (Alt+← / Alt+→, mouse buttons) per view, across documents, kept across
  restarts. The arrival point is briefly highlighted.
- Hover previews of link targets, which can be pinned, moved, resized and scrolled.
- Keyboard link hints: one key labels every visible link; typing the label follows it.
- An outline panel that follows the current section, with a filter, expand and collapse all,
  and a remembered expansion state per document. The current section path is shown above the
  view and can be clicked.
- Copy the current location as `path#page=87` (opens again from the command line) or as
  "document, page, section".

### Search

- A search bar (Ctrl+F) that searches as you type, highlights every match and finds phrases
  across line breaks and end-of-line hyphens. Options: match case, whole word, regular
  expression. A result list with the page, section and context. Search can be narrowed to the
  current chapter or section.
- Search all open documents at once (Ctrl+Shift+F) in the sidebar, with results grouped by
  document, matches highlighted in every view, and F4 / Shift+F4 to step through them.
  `refdesk --find TEXT` starts such a search from the command line.
- A search history shared by both searches: ↑ / ↓ in the input, a history list, and the last
  search filled in when a tab is searched for the first time.

### Selection, copying and capture

- Select text in reading order by dragging, double click for a word and triple click for a
  line; copying joins the lines of a paragraph and words split by a hyphen.
- Copy the text of the current section or chapter.
- Capture an area of a page to the clipboard, rendered again at high resolution so it stays
  sharp at low zoom; save it as PNG (default `~/Pictures/refdesk/`).

### Comparing documents

- Compare two versions of a document (`refdesk --diff old.pdf new.pdf`, from tabs or from the
  file explorer). The comparison follows the text, so pages shifted by added content still line
  up.
- Side-by-side view with deleted, added and changed text marked and changed words emphasised,
  synchronised scrolling, and a list of changes grouped by section with next and previous
  change (F7 / Shift+F7).
- Repeated headers, footers and page numbers are left out automatically; page margins can be
  excluded by hand.

### Folders and projects

- Open a folder and browse its PDFs in a file explorer in the sidebar, with filtering,
  keyboard navigation, the current document highlighted and automatic refresh. A single click
  opens a preview tab; a double click keeps it.
- Projects: folders managed by refdesk into which PDFs are imported (copied), with duplicate
  detection, new folders, renaming and a project trash. Recent projects on the start screen.

### Translation with a local model

- A translation mode that shows the Korean meaning of the word under the pointer and the
  translation of selected text in a popup. Selected text can also be translated once from the
  menu.
- Works with Ollama or any OpenAI-compatible local server (llama.cpp's `llama-server`, LM
  Studio, vLLM). Models can be switched from the menu. Translations are cached on disk.
- `refdesk --translate TEXT` checks the setup from the command line.
- The release builds do not contain the optional built-in engine (`--features embedded-vulkan`
  when building from source).

### Memory and commands

- The session (windows, splits, tabs, positions and zoom) is saved within seconds of a change
  and restored on start. Each document reopens where it was read last, even after it was moved
  or renamed. A start screen lists recent documents, folders and projects.
- Bookmarks, one-letter marks (`m` / `'`) and highlights with notes, listed in the sidebar.
  Highlights are stored separately and never change the PDF.
- A command palette (Ctrl+Shift+P) and quick open (Ctrl+P).
- Korean and English user interface.

[0.1.0]: https://github.com/desafin/refdesk/releases/tag/v0.1.0
[0.2.0]: https://github.com/desafin/refdesk/releases/tag/v0.2.0
[0.3.0]: https://github.com/desafin/refdesk/releases/tag/v0.3.0
[0.4.0]: https://github.com/desafin/refdesk/releases/tag/v0.4.0
[0.4.1]: https://github.com/desafin/refdesk/releases/tag/v0.4.1
[0.5.0]: https://github.com/desafin/refdesk/releases/tag/v0.5.0
[0.5.1]: https://github.com/desafin/refdesk/releases/tag/v0.5.1
[0.6.0]: https://github.com/desafin/refdesk/releases/tag/v0.6.0
