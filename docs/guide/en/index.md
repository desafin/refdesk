[한국어](../ko/index.md)

# refdesk user guide

refdesk is a desktop viewer for Linux and Windows for reading and comparing large technical PDFs
and Markdown documents side by side. This guide shows how to use it from its menus and buttons. Menu paths are
written as **File ▸ Open Folder…**, with the keyboard shortcut in brackets.

## Contents

| Topic | What it covers |
|---|---|
| [Getting started](getting-started.md) | Download and start refdesk, the start screen, opening files and folders, the parts of the window |
| [Reading](reading.md) | Tabs, splits and windows, zoom and page colours, links and previews, the outline, back and forward, thumbnails, copying |
| [Searching](search.md) | Searching one document and all open documents, search options and history |
| [Bookmarks, marks and highlights](marks.md) | Keeping places and notes without changing the PDF |
| [Comparing versions](compare.md) | Comparing two versions of a document and stepping through the changes |
| [Projects](projects.md) | Collecting documents in a project, importing, organising, the project trash |
| [Translation](translation.md) | Translating words and passages, background translation, setting up a translation engine |
| [Keyboard shortcuts](shortcuts.md) | Every shortcut, grouped by menu |
| [Settings and data](settings.md) | The settings file and where refdesk keeps its data |
| [Command line](command-line.md) | Options for starting refdesk from a terminal |
| [Building from source](building.md) | Building refdesk and the built-in translation engine |

Inside refdesk, **Help ▸ Getting Started** opens a short version of the next section, with a
button for each step.

<img src="../../images/getting-started.png" width="700" alt="The Getting Started page with five numbered steps and their buttons">

## Try it in five minutes

The [demo PDFs](../../../assets/demo/) in the repository are good for a first try.

1. **Open a folder.** Choose **File ▸ Open Folder…** (`Ctrl+Shift+O`) and pick a folder that
   contains documents (PDF or Markdown). The explorer on the left lists them.
2. **Open a document.** Click a file in the explorer. It opens in a preview tab with its title in
   italics; double-click the file to keep the tab. The outline of the document appears below the
   explorer. See [Opening files and folders](getting-started.md#opening-files-and-folders).
3. **Preview a link.** Rest the pointer on a link in the page. A popup shows the target. Click the
   link to go there and press `Alt+←` to come back. See [Links and previews](reading.md#links-and-previews).
4. **Search.** Press `Ctrl+Shift+F` and type a word. The sidebar lists the results of every open
   document. See [Searching all open documents](search.md#searching-all-open-documents).
5. **Translate.** Press `F2` to turn on translation mode, then drag over a sentence. A popup shows
   the translation. This needs a translation engine; see [Translation](translation.md).

<img src="../../images/overview.png" width="900" alt="refdesk with the explorer, the outline and two documents side by side">
