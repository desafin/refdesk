[한국어](../ko/reading.md)

# Reading

## Tabs, splits and windows

To move between documents:

1. Click a tab, or press `Ctrl+Tab` / `Ctrl+Shift+Tab` (**Tab ▸ Next Tab** / **Previous Tab**).
2. Drag a tab sideways to reorder it. Close it with its **×** or **File ▸ Close Tab** (`Ctrl+W`).
3. **Tab ▸ Reopen Closed Tab** (`Ctrl+Shift+T`) brings back the last closed document at the place
   it showed.

To read two places side by side:

1. Choose **Tab ▸ Split Right** (`Ctrl+\`) or **Split Down** (`Ctrl+Shift+\`). A second view of the
   same document opens beside the first; each view scrolls on its own.
2. Or drag a tab onto the left, right, top or bottom edge of a pane to split there.
3. **Tab ▸ Focus Next Pane** (`F6`) moves between the panes. Drag the border between panes to
   resize them.
4. **Tab ▸ Duplicate Tab** opens another view of the document as a new tab in the same pane.

To use several windows:

1. **Window ▸ Move Tab to New Window** (`Ctrl+Alt+N`) moves the current tab into a window of its
   own. **Window ▸ New Window** (`Ctrl+Shift+N`) opens an empty one.
2. Right-click a tab and choose **Move to Window ▸** to move it into another window.
3. **Window ▸ Merge All Windows** brings every tab back into the first window. The **Window** menu
   also lists the open windows; click one to bring it forward.
4. Each window has its own sidebar. Closing the first window quits refdesk; your windows and tabs
   come back the next time.

Right-click a tab for the same commands: **Close Other Tabs**, **Keep Tab Open**, **Copy Location**,
**Compare With ▸** and the others.

## Zoom, theme and page colours

1. Use the zoom controls in the status bar: **−** and **+**, or click the percentage for a menu with
   **Fit Width**, **Fit Page** and fixed sizes. `Ctrl`+mouse wheel zooms around the pointer.
2. The **View** menu has **Zoom In** (`Ctrl+=`), **Zoom Out** (`Ctrl+-`), **Actual Size**
   (`Ctrl+0`), **Fit Width** and **Fit Page**.
3. To enlarge one figure or table, choose **View ▸ Zoom to Area** (`Z`) and drag a rectangle around
   it. **View ▸ Previous Zoom** (`Shift+Z`) returns to the zoom and place before.
4. **View ▸ Theme ▸** picks **Follow System**, **Light** or **Dark** for the interface.
5. **View ▸ Page Colors ▸ Dark** shows dark pages: brightness is inverted but colours keep their
   hue, and pictures stay as they are. **View ▸ Toggle Page Colors** (`Ctrl+I`) switches back and
   forth.
6. **View ▸ Scroll Speed ▸** sets how far the mouse wheel scrolls.

<img src="../../images/pages-dark.png" width="800" alt="Dark page colours with page thumbnails in the sidebar">

## Links and previews

1. Rest the pointer on a link in the page. The pointer becomes a hand, the status bar shows the
   target page, and after a moment a popup previews the target.
2. Click the link to go there. The place you arrive at is briefly highlighted.
3. `Ctrl`+click (or middle click) opens the target in a new tab; `Ctrl+Shift`+click opens it in the
   split beside. Links to web pages open in your browser; links to other PDFs open them.
4. To keep a preview, click its pin (**Pin preview**). A pinned preview stays open: drag it, resize
   it from its corner, scroll inside it, or click **Go there**. Close it with its **×**, or close
   all of them with **View ▸ Close All Pinned Previews**.
5. To follow links with the keyboard, choose **Go ▸ Link Hints** (`F`). Every visible link gets a
   label; type it to follow the link. **Link Hints: Open in New Tab** (`Shift+F`) opens it in a new
   tab.

<img src="../../images/link-preview.png" width="800" alt="A pinned link preview and a preview under the pointer">

## Back and forward

1. After following a link, an outline entry, a search result or **Go ▸ Go to Page…** (`Ctrl+G`),
   choose **Go ▸ Back** (`Alt+←`) to return to the exact place you left.
2. **Go ▸ Forward** (`Alt+→`) goes the other way. The **←** and **→** buttons at the left of the
   status bar and the mouse's back and forward buttons do the same.
3. Each view has its own history, including jumps into other documents, and it is kept when you
   restart refdesk.

## Outline and section path

1. Open the sidebar's **Files** view. The **Contents** section shows the outline of the current
   document. The section you are reading is highlighted and unfolded as you scroll.
2. Click an entry to go there. Type in **Filter contents** to find a heading.
3. Right-click an entry for **Open in New Tab**, **Open in Split Beside**, **Copy Title**,
   **Copy Text of This Section**, **Expand All** and **Collapse All**.
4. The section path above the page shows where you are. Click a part of it to go to that section.
   **View ▸ Toggle Section Path** hides or shows it.

## Page thumbnails

1. Click **Pages** at the top of the sidebar (or **View ▸ Show Page Thumbnails**).
2. The pages of the current document appear as a grid. The current page is highlighted; click a
   page to go there.
3. **Smaller thumbnails** and **Larger thumbnails** change their size.
4. After a search, turn on **Only pages with results** to keep just the pages with matches, each
   with its number of results.

## Copying and capturing

1. Drag over text to select it; double-click selects a word, triple-click a line. **Edit ▸ Copy**
   (`Ctrl+C`) copies it; lines of a paragraph are joined.
2. **Edit ▸ Copy Location** (`Ctrl+Shift+L`) copies the place as `path#page=N`. **Copy Citation**
   copies the document name, page and section path.
3. **Edit ▸ Copy Section Text** and **Copy Chapter Text** copy the text of the whole section or
   chapter you are in. The status bar says how many characters were copied.
4. **Edit ▸ Capture Area** (`Ctrl+Shift+C`), then drag over part of a page: that area is copied to
   the clipboard as a sharp image. Click **Save** in the message at the bottom of the view to also
   save it as a file in the capture folder (`~/Pictures/refdesk/`, on Windows `Pictures\refdesk\`).
   **Capture Current Page** captures the whole page.
5. **Edit ▸ Capture Series** keeps capturing: every rectangle you drag is saved straight into the
   capture folder (not copied), until you press `Esc`, right-click, or choose the command again.
   A band at the top of the view shows how many were saved, and each file name is shown briefly.
   Scroll with the wheel or the keyboard between drags to go on to the next pages.
6. Saved captures are named `document_p12_L8_001.png`: the document's name, the page, the line
   and a number. The line is the topmost text line the rectangle covers, counted as you see the
   lines from the top of the page: text at the same height is one line (a table row, the lines of
   two columns side by side). For a figure without text it is the nearest line above, and 0 when
   there is none. The number counts the captures of that document
   in the folder from 001 and goes on after a restart; an existing file is never overwritten.
7. **Edit ▸ Capture Settings** chooses the format, PNG (the default) or JPEG (`.jpg`). The clipboard
   always gets the image itself. In the same menu, **Choose Capture Folder…** picks where captures
   go; **Open Capture Folder** shows it in the file manager.

## Markdown documents

refdesk also opens Markdown files (`.md`, `.markdown`) for reading — from **File ▸ Open…**, the
explorer, the command line, the file manager and everywhere else a PDF opens. It does not edit
them.

1. The text is laid out into pages of a fixed width and shown as one continuous sheet, without
   gaps between the pages. Zoom changes the size of the text; the lines do not re-flow to the
   window.
2. Headings make the outline (**Contents**), and clicking an entry goes to the heading itself.
   Links to `#a-heading` go to that heading; links to another `.md` or `.pdf` open it in a tab (at
   `#a-heading` or `#page=N` when the link says so); links to other local files open with their
   default program after you confirm (files that can run are never opened), and web links in your
   browser.
3. Tables, task lists, footnotes and strikethrough are shown. Local PNG, JPEG, GIF and SVG images
   are shown, also from HTML `<img>` tags with their `width`; images from the internet are not
   downloaded, their description is shown instead. Formulas and diagrams appear as their source
   text, and front matter at the top of the file is hidden.
4. Everything else works as for a PDF: search, selection and copying, bookmarks, marks and
   highlights, translation, comparison, captures, thumbnails and dark pages. When the file changes
   on disk, the document is read again.
5. **View ▸ Markdown Line Length ▸** chooses **Narrow**, **Normal** (the default) or **Wide**
   pages. Open Markdown documents are laid out again at once, so highlights and marks made at
   another line length may no longer sit on the same words.
