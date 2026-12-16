[한국어](../ko/projects.md)

# Projects

A project is a folder that refdesk manages. PDFs you import are **copied** into it, so the project
stays complete when the originals move or disappear. Only projects can translate their documents
in the background (see [Translation](translation.md#background-translation)).

## Making a project

1. Choose **File ▸ New Project…**, or click **New project** on the start screen.
2. Type a **Name**. The **Location** is filled in as `~/Documents/refdesk/<name>` (on Windows
   `Documents\refdesk\<name>`); click **Browse…** to choose another folder.
3. Click **Create**. The empty project opens: its name heads the explorer, and the explorer offers
   **Import Documents…**.

<img src="../../images/new-project.png" width="600" alt="The New Project dialog with the Name and Location fields">

If the folder already contains documents, the dialog says that they become the project's documents.

## Opening a project

1. Choose **File ▸ Open Project…** and pick the project folder, or click it under **Recent projects**
   on the start screen.
2. Opening a project folder with **File ▸ Open Folder…** also opens it as a project.
3. If you pick a folder that is not a project, refdesk asks whether to **Make Project** or
   **Open as Folder**.

The project that was open when you quit opens again the next time.

## Importing documents

There are several ways; all of them copy in the background and show the progress in the status
bar. When they finish, the files appear in the explorer.

- **File ▸ Import Documents…** (`Ctrl+Shift+I`), or the **Import Documents** button in the
  explorer: select one or more PDF or Markdown files in the file chooser.
- **File ▸ Import from Folder…**: pick a folder. A list of every document below it appears, all ticked.
  Type in **Filter by path**, use **Select All** / **Select None**, decide whether to **Keep
  sub-folders**, and click **Import**. Files the project already has are marked **already there**.
- Copy files in the file manager, then press `Ctrl+V` in refdesk (or **File ▸ Import from
  Clipboard**).
- Right-click a folder in the explorer and choose **Import Here…** or **Import a Folder Here…** to
  import into that folder.

Markdown documents can be imported too. A Markdown document brings the local images it shows that
are in its folder (or below it), at the same place next to its copy; images outside its folder are
not copied, and the summary says how many. A file whose content is already in the project is
skipped, and the summary says so. If a different
file has the same name, refdesk asks: **Replace**, **Keep Both** or **Skip**; tick **Apply to the
remaining clashes** to answer once for all. Click **Details** in the summary for the full list.

<img src="../../images/projects.png" width="800" alt="The start screen with recent projects and the explorer of a project">

## Organising

In the explorer of a project:

1. Right-click a folder or an empty spot and choose **New Folder** to make a folder.
2. Right-click a file or folder and choose **Rename** or **Remove from Project**.
3. **File ▸ Rename Project…** changes the project's name.

## The project trash

**Remove from Project** moves the file into the project's trash; the original file you imported
from is not touched.

1. Choose **File ▸ Show Project Trash**.
2. Click **Restore** beside an entry to put it back, or **Empty Trash** to delete everything in the
   trash for good.
