[한국어](../ko/command-line.md)

# Command line

Everything here can also be done from the menus; the command line is for scripts, terminals and
file-manager integration. `refdesk --help` prints the same summary.

```text
refdesk [options] [folder] [file[#page=N]]...
refdesk --find text [folder] [file...]
refdesk --diff old.pdf new.pdf
refdesk --translate text
```

| Option | What it does |
|---|---|
| `folder` | Opens the folder in the explorer (as a project if it is one) |
| `file` | Opens the file in a tab; `file.pdf#page=12` opens it at page 12 |
| `--find text` | After opening, searches all open documents for the text |
| `--diff A B` | Compares two PDF files (A older, B newer) |
| `--translate text` | Translates the text with the configured engine, prints the result and exits without opening a window; useful to check the translation setup |
| `--no-restore` | Does not reopen the last session (it is still saved when you quit) |
| `--no-single-instance` | Starts a separate instance instead of handing the request to a running one (for development) |
| `-h`, `--help` | Shows the usage |
| `-V`, `--version` | Shows the version |
| `--` | Treats every argument after it as a file |

If refdesk is already running, `refdesk file.pdf` (and `--find`, `--diff`) hands the request to the
running instance: the files open as tabs in its window and no new window appears.

The place copied with **Edit ▸ Copy Location** has the form `path#page=N`, so it can be passed back
on the command line.

On Windows the installer puts `refdesk.exe` in `%LOCALAPPDATA%\Programs\refdesk` without adding it
to `PATH`; run it by its full path, or use `start refdesk file.pdf`. refdesk is a windowed program,
so the terminal does not wait for it: in PowerShell, `refdesk --help | Out-String` waits and shows the
text before the next prompt.
