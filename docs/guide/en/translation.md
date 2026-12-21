[한국어](../ko/translation.md)

# Translation

refdesk can translate a word or a passage while you read. It does not translate by itself: it asks
a translation engine — Ollama, another server, or a model file run inside refdesk. Set one up first
([Setting up a translation engine](#setting-up-a-translation-engine)). The target language is
Korean unless you change it.

## Translation mode

1. Choose **View ▸ Translation Mode** (`F2`), or click **Translate** in the status bar. While the
   engine loads, a popup says **Preparing the model…**.
2. Rest the pointer on a word. A popup shows its meaning, using the sentence around it as
   context. The popup closes when you move away, scroll, click or type.
3. Drag over a sentence or paragraph. When you release the mouse, a popup near the selection shows
   the translation as it arrives. It stays until you clear the selection or press `Esc`. Click
   **Copy** to copy the translation.
4. Press `F2` again to turn translation mode off. refdesk remembers whether it was on.

Over a link, the link preview takes precedence over the word popup.

<img src="../../images/translate-selection.png" width="800" alt="A translation popup below a selected sentence">

## Translating a selection once

Without translation mode, select text and choose **Edit ▸ Translate Selection** (`Shift+F2`), or
right-click the selection and choose **Translate**.

Identifiers, numbers and units are kept as they are. A very long selection is cut: the popup says
**Only the beginning was translated**. Translations are remembered, so the same text appears at
once the next time.

## Background translation

In a [project](projects.md), refdesk can translate the documents ahead of time, sentence by
sentence, so selections show their translation without waiting.

1. Open a project and choose **View ▸ Background Translation**. (Outside a project the command is
   unavailable.)
2. The status bar shows the progress, for example **Translating ahead 42%**. Hover over it for the
   document, pages and time left; click it to pause or resume.
3. The document you are reading is done first, starting from the page you are on, then the other
   open documents, then the rest of the project. Your own translation requests always come first. Background translation stops while
   the computer runs on battery.
4. **View ▸ Clear Translations Made Ahead** removes what was translated ahead, after asking.

The translations are stored in the project folder, in `.refdesk/translations/`. Changing the model
translates again with the new model.

## Choosing the model

**View ▸ Translation Model ▸** lists the models the server has. Pick one to use it from now on;
**Use the Model of the Settings File** goes back to the one in `config.toml`, and **Refresh the
List** asks the server again.

## When it does not work

The popup and the status bar explain what is wrong, for example:

- **Cannot reach the translation server. Check that Ollama is running** — start Ollama, or check
  the `endpoint` setting.
- **The model … is not installed. Get it in a terminal: ollama pull …** — download the model.
- **The translation server is unavailable and the local fallback failed** — see
  [The local fallback model](#the-local-fallback-model).
- **No model file** — download the model file the built-in engine or the local fallback uses
  ([Downloading the model](#downloading-the-model)). The popup's **Download a Model…** button opens
  the download dialog.

## Setting up a translation engine

Settings are in the `[translate]` table of `~/.config/refdesk/config.toml` (see
[Settings and data](settings.md)). Restart refdesk after editing the file. The text to translate is
sent to the configured server; use only a server you trust.

### Ollama (default)

Install [Ollama](https://ollama.com/download), then download the default model:

```sh
ollama pull translategemma:4b
```

With Ollama running on the same computer, nothing needs to be configured: the default address is
`http://127.0.0.1:11434` and the default model `translategemma:4b`.

### An OpenAI-compatible server

refdesk can use any server with the OpenAI chat API (`/v1/chat/completions`): llama.cpp's
`llama-server`, LM Studio or vLLM on your computer, or an online service over HTTPS.

```toml
[translate]
backend = "openai"
endpoint = "https://api.example.com"   # default: http://127.0.0.1:8080
model = "model name"
api_key_env = "OPENAI_API_KEY"         # optional: the name of an environment variable
```

`api_key_env` names an environment variable that holds the key; refdesk sends it as a bearer
token and never stores the key itself. Set the variable in the environment refdesk starts from.

### The built-in engine

refdesk can run a GGUF model file itself, without a server. The release downloads include this
engine. On Linux it runs on the processor; on Windows it uses the graphics card through Vulkan when
the graphics driver provides it, and the processor otherwise. When you build refdesk yourself, see
[Building from source](building.md#the-built-in-translation-engine).

```toml
[translate]
backend = "embedded"
model = "translategemma-4b-it.Q4_K_M"   # a file in ~/.local/share/refdesk/models/ (.gguf may be left out)
gpu_layers = "all"                     # GPU builds only; 0 = processor only
```

Put model files in `~/.local/share/refdesk/models/` (on Windows `%LOCALAPPDATA%\refdesk\models\`),
or set `models_dir`. The default model is downloaded inside refdesk
([Downloading the model](#downloading-the-model)). The model is unloaded when translation mode is
turned off or not used for a while.

The engine in the release downloads needs a processor with AVX2 (most PCs from 2013 on). On an
older processor, and on some Atom and Celeron models, refdesk may close when it starts translating
with the built-in engine; use Ollama or another server instead.

### The local fallback model

With `backend = "ollama"` or `"openai"`, refdesk switches to a local model file when the server
cannot be reached; the status bar then shows **Using the local fallback model**. The model file is
not included in the download; get it with [Downloading the model](#downloading-the-model).

Set `offline_fallback = false` to turn the fallback off.

### Downloading the model

The default model of the built-in engine and the local fallback (TranslateGemma 4B, about 2.5 GB)
is downloaded inside refdesk. Choose **View ▸ Translation Model ▸ Download a Model…**, or
**Download a Model…** in the command palette, to open the download dialog. These open the same
dialog (in the refdesk that is already running, if there is one):

- Windows: **refdesk ▸ Install the translation model** in the Start menu, and **Download the
  translation model** on the installer's last page
- Linux: `refdesk-install-model` after installing the `.deb`, `./install-model.sh` in the unpacked
  release folder
- Anywhere: `refdesk --install-model`

The dialog shows the model's name, size, source and license (the
[Gemma Terms](https://ai.google.dev/gemma/terms); click to open them in the browser). The model is
a third-party model that is not part of refdesk; clicking **Accept and Download** means that you
accept its terms. The consent is not remembered: refdesk asks every time.

refdesk stays usable while it downloads. The status bar shows the progress (percent, downloaded
and total size) and **Stop**; closing the dialog does not stop the download. When you stop it,
close refdesk or lose the connection, what was downloaded stays and the next download continues
it. A finished file goes into the models folder only after its size and SHA-256 were checked (a
wrong one is removed and reported), and is used right away, without a restart. Another file of
the same name in the models folder is never overwritten, and too little disk space is reported
before the download starts.

This download is the only time refdesk connects to the internet. Your PC downloads the model from
Hugging Face over HTTPS. If you need a proxy, set `HTTPS_PROXY` (or `ALL_PROXY`) to its address
and list the hosts to reach directly in `NO_PROXY`. Windows' own proxy setting (Internet Options)
is not read.

### All `[translate]` settings

| Setting | Default | Meaning |
|---|---|---|
| `backend` | `"ollama"` | `"ollama"`, `"openai"` or `"embedded"` |
| `endpoint` | per backend | Server address, `http://` or `https://` |
| `model` | `"translategemma:4b"` | Model name on the server, or the model file for `"embedded"` |
| `api_key_env` | none | Environment variable holding a bearer token (OpenAI-compatible servers) |
| `target` | `"ko"` | Target language code (`ko`, `en`, `ja`, …) |
| `offline_fallback` | `true` | Use the local model when the server cannot be reached |
| `fallback_model` | `"translategemma-4b-it.Q4_K_M.gguf"` | The local fallback model file |
| `keep_alive_minutes` | `30` | How long the model stays loaded after the last request (Ollama and built-in engine) |
| `word_with_sentence` | `true` | The word popup also translates the sentence around the word |
| `passage_prompt` | built in | Your own instruction for passages; must contain `{text}`, may use `{target}` |
| `word_prompt` | built in | Your own instruction for words; must contain `{word}`, may use `{sentence}` and `{target}` |
| `models_dir` | `~/.local/share/refdesk/models` (Windows `%LOCALAPPDATA%\refdesk\models`) | Folder of the GGUF files (built-in engine) |
| `gpu_layers` | `"all"` | Layers on the GPU, or `0` (built-in engine) |
| `threads` | `0` | Processor threads; `0` picks half of the cores, at most 16 (built-in engine) |
| `context_tokens` | `4096` | Context size in tokens (built-in engine) |
| `pretranslate_on_battery` | `false` | Keep background translation running on battery |

To check the setup from a terminal, see `--translate` in [Command line](command-line.md).
