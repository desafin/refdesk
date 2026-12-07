[한국어](../ko/settings.md)

# Settings and data

## What the menus remember

Choices made in the menus — **View ▸ Theme**, **Page Colors**, **Scroll Speed**, **Markdown Line
Length**, **Translation Mode**, **Translation Model** — are saved at once and win over the settings file. To go back to the
settings file's value, use **Reset to Default** in **Scroll Speed** or **Use the Model of the
Settings File** in **Translation Model**.

## The settings file

Defaults that have no menu are set in `~/.config/refdesk/config.toml` (or
`$XDG_CONFIG_HOME/refdesk/config.toml`). refdesk reads it when it starts and never writes it; the
file does not exist until you create it. A value that is wrong is ignored and its default used;
a file that is not valid TOML is renamed to `config.toml.bad` and the defaults are used.

```toml
language = "en"            # "auto" (from the desktop), "en" or "ko"
theme = "system"           # "system", "light" or "dark"
restore_session = true     # reopen the last windows and tabs on start
default_zoom = "fit-width" # "fit-width", "fit-page" or a percentage such as 125
scroll_speed = 2.5         # 0.25 to 10
texture_cache_mb = 2048    # memory for rendered pages, in MiB
markdown_line_length = "normal" # "narrow", "normal" or "wide" pages for Markdown documents

[capture]
scale = 2.0                # captures are rendered at this many times the screen scale
always_save = false        # also save every capture as a PNG file
# dir = "/path/to/folder"  # where captures are saved (default ~/Pictures/refdesk)

[translate]
# see the translation guide
```

The `[translate]` table is described in [Translation](translation.md#all-translate-settings).
Restart refdesk after editing the file.

## Where refdesk keeps its data

| What | Where |
|---|---|
| Settings | `~/.config/refdesk/config.toml` |
| Windows, tabs and positions (`session.json`), reading positions of every document (`documents.json`), menu choices (`prefs.json`), search history, bookmarks, marks and highlights (`annotations.json`), translation cache (`translations.json`) | `~/.local/state/refdesk/` |
| Model files of the built-in translation engine | `~/.local/share/refdesk/models/` |
| Saved captures | `~/Pictures/refdesk/` |
| New projects | `~/Documents/refdesk/<name>/` (the Documents folder of your desktop) |
| A project's own data: its name (`refdesk-project.toml`), background translations and trash (`.refdesk/`) | inside the project folder |

The folders follow `XDG_CONFIG_HOME`, `XDG_STATE_HOME` and `XDG_DATA_HOME` when they are set.
Files are written to a temporary file first and then replaced, so a crash does not leave a broken
file. A data file that cannot be read is kept as `.bad` and refdesk starts with empty data.

To start over, quit refdesk and delete `~/.local/state/refdesk/`. Uninstalling refdesk does not
remove any of these folders.
