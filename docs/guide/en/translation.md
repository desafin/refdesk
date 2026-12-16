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
or set `models_dir`. The model is unloaded when translation mode is turned off or not used for a
while.

The engine in the release downloads needs a processor with AVX2 (most PCs from 2013 on). On an
older processor, and on some Atom and Celeron models, refdesk may close when it starts translating
with the built-in engine; use Ollama or another server instead.

### The local fallback model

With `backend = "ollama"` or `"openai"`, refdesk switches to a local model file when the server
cannot be reached; the status bar then shows **Using the local fallback model**. The model file is
not included in the download. To install it, first read and accept Google's
[Gemma Terms](https://ai.google.dev/gemma/terms), then run `./install-model.sh` in the unpacked
release folder, or `refdesk-install-model` after installing the `.deb`. It downloads about 2.5 GB
to `~/.local/share/refdesk/models/` and checks the file.

On Windows choose **refdesk ▸ Install the translation model** in the Start menu, or, with the zip
download, run this in the refdesk folder:

```text
powershell -ExecutionPolicy Bypass -File install-model.ps1
```

It asks you to type `AGREE`, downloads the model to `%LOCALAPPDATA%\refdesk\models\` and checks
it; an interrupted download continues the next time. The window stays open so you can read the
result.

Set `offline_fallback = false` to turn the fallback off.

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
