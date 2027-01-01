<p align="center">
  <img src="assets/logo.svg" width="96" height="96" alt="QuickAI">
</p>

<h1 align="center">QuickAI</h1>

<p align="center">
  <strong>Run AI models on your own computer: local AI that you control.</strong>
</p>

<p align="center">
  <a href="https://github.com/everybodyai/quickai/actions/workflows/ci.yml"><img src="https://github.com/everybodyai/quickai/actions/workflows/ci.yml/badge.svg" alt="CI"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-246E37" alt="License: MIT"></a>
  <img src="https://img.shields.io/badge/platforms-Linux%20%7C%20Windows%20%7C%20macOS%20%28untested%29-0E1611" alt="Platforms: Linux, Windows and macOS (not yet tried on a real Mac)">
</p>

<p align="center">
  <a href="https://everybodyai.dev/quickai">Website</a> ·
  <a href="#install">Install</a> ·
  <a href="#quick-start">Quick start</a> ·
  <a href="https://snapcraft.io/quickai">Snap Store</a> ·
  <a href="docs/README.md">Docs</a>
</p>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/readme/quickai-dark.png">
    <img src="assets/readme/quickai-light.png" width="760" alt="The QuickAI window running Bonsai 2 4B, the model included with QuickAI: the model in the sidebar on the left, its name and Stop in the toolbar, a reply to a question about packing for a hike with Copy, Regenerate and Read aloud under it, and the chat box with the tools and the microphone.">
  </picture>
</p>

QuickAI is a lightweight desktop application that downloads, runs and manages AI models on the hardware you already
own, for chat, code, vision, speech, documents, images and video. You can type to it or speak to it. It requires no
account and sends nothing to EverybodyAI, and it is designed to keep your prompts, its answers and your files on your
computer; it goes online only for what you ask of it, such as downloads and the tools you add.

## Why QuickAI

- **Local, under your control.** Models run on your computer, and the servers QuickAI starts listen on `127.0.0.1` only.
  There are no accounts, no update checks and no telemetry; nothing is sent to us. QuickAI connects to the internet
  only when you choose an action that requires it. [PRIVACY.md](PRIVACY.md) lists every host it can contact, and why.
- **Ready to use.** The packages whose names end in `-with-llamacpp-bonsai2-4b` include llama.cpp, Bonsai 2 4B
  (ternary weights, 1.2 GB) and speech recognition, so your first chat requires no download. The application-only
  package is about 50 MB (65 MB for macOS) and downloads these components when you request them.
- **Voice (experimental).** Once you enable voice in **Settings → Voice**, the microphone in the chat transcribes
  what you say in any of 135 languages, **Read aloud** reads answers with one of 206 voices for 98 languages, each
  downloaded on request (Kokoro, Piper, Meta's MMS and others), or with one of your own, and hands-free mode lets you
  hold a conversation without pressing anything. A wake word, if you turn it on, starts a spoken conversation that ends
  by itself. QuickAI is designed to keep your voice on your computer as well.
- **Runs on everyday hardware.** GPU acceleration through Vulkan on AMD, NVIDIA and Intel, and Metal on Apple
  silicon. Before you start a model, QuickAI suggests one that fits your memory and estimates how fast it will run
  on the graphics card, the processor, or both.
- **88 recommended models.** A curated catalog for chat, reasoning, code, vision, document reading (OCR), speech,
  translation, search, pictures and video. Every file is verified against its SHA-256 checksum as it downloads.
- **Four engines.** llama.cpp is built in. [Ollama](https://ollama.com), [ComfyUI](https://www.comfy.org) (images
  and video) and [Strata](https://github.com/Niko1221/Strata) (very large models on one graphics card; experimental)
  are installed only on request, each in its own folder.
- **Tools for your model.** MCP servers let a model read files, fetch web pages and more, in QuickAI's own chat,
  whichever engine runs it.
- **Works with your other applications.** An OpenAI-compatible API on your own machine, for editors, scripts and
  chat clients. **Live traffic**, at the bottom of the window, shows each application's requests and the model's
  responses in real time, and every message to and from your MCP servers.
- **Shareable configurations.** Save a complete setup (engine, model and settings) as a single small file and share
  it with others. Local paths and secrets are never exported.
- **Headless operation.** `quickai-headless` starts a configuration on a server without a display.

## Install

> QuickAI for Windows (zip), Linux (AppImage and tar.gz) and macOS (a single disk image for Apple silicon and Intel
> Macs) is available on the [Releases](https://github.com/everybodyai/quickai/releases) page. **The Mac app is new and
> has not yet been tried on a real Mac**; please [tell us](https://github.com/everybodyai/quickai/issues) what works
> and what does not. It is also available through [Homebrew](https://github.com/everybodyai/homebrew-quickai) and
> [Scoop](https://github.com/everybodyai/scoop-quickai). Packages for the AUR, Chocolatey and the Microsoft Store will
> follow; to be notified when they are available, sign up at [everybodyai.dev](https://everybodyai.dev/quickai). You can
> also [build it from source](#build-from-source).

On Linux (x86_64), the application alone is also on the [Snap Store](https://snapcraft.io/quickai):

<a href="https://snapcraft.io/quickai"><img src="https://snapcraft.io/en/dark/install.svg" alt="Get it from the Snap Store"></a>

```sh
sudo snap install quickai
```

To use [remote computers](#run-models-on-another-computer) from the snap, also run `sudo snap connect quickai:ssh-keys`;
to use the microphone, `sudo snap connect quickai:audio-record`.

> **Windows:** running models needs Microsoft's Visual C++ runtime. Many PCs already have it. If you see
> "VCRUNTIME140.dll was not found", or a model does not start, install
> [Microsoft's Visual C++ runtime (x64)](https://aka.ms/vs/17/release/vc_redist.x64.exe), then open QuickAI again.

Two downloads are available for Windows and for Linux. For macOS there is only the application alone so far; the
bundled download is coming soon.

- **Application only** (about 50 MB; 65 MB for macOS). QuickAI offers a llama.cpp build suited to your graphics card and a model to
  download, and downloads the speech model the first time you use the microphone.
- **With llama.cpp, Bonsai 2 4B and speech recognition** (file names end in `-with-llamacpp-bonsai2-4b`, about 1.6 GB).
  Ready to run, with nothing to download first.

System requirements: Linux with glibc 2.34 or newer (Ubuntu 22.04 and later); Windows 10 or 11, with
Microsoft's Visual C++ runtime to run models; macOS 13.3 (Ventura) or later, with Metal on Apple silicon.

On macOS, open the disk image, drag QuickAI to the Applications folder, then open it. The app is not signed with an
Apple Developer ID or notarized, so macOS says it cannot check it for malicious software. Continue only if you downloaded
it from the Releases page or [QuickAI's website](https://quickai.everybodyai.dev).

- **macOS 15 and later:** choose **Done** (not Move to Trash), open **System Settings → Privacy & Security** and click
  **Open Anyway**.
- **macOS 13 and 14:** Control-click QuickAI in Applications, choose **Open**, then **Open** again.
- If macOS still refuses, or says the app is damaged, run `xattr -dr com.apple.quarantine /Applications/QuickAI.app`
  in Terminal.

## Quick start

1. **Launch QuickAI.** With the bundled package, Bonsai 2 4B already appears in the model list. With the
   application-only package, click **Install llama.cpp** on the first page, then add a model with the **+** next to
   **MODELS**; the suggestions are tailored to your computer.
2. **Click Start** in the toolbar (or press Ctrl+Enter). The toolbar shows *Running* when the model is ready.
3. **Chat** in the box at the bottom of the page. While the model runs, the panel on the right becomes **Connect an
   app**, which shows the address for other applications, and **Open Chat UI** opens a chat in your browser. **Stop**,
   in the same toolbar, stops the model.

To add more models, click the **+** next to **MODELS**, then **Add a model…** (Ctrl+K). With the search box empty, it
suggests models suited to your computer; type keywords to search online, paste a link to download a file, or click the
folder icon to add a `.gguf` file you already have. **Recommended**, at the bottom of the sidebar, lists the full
curated catalog by category and size. To switch models, select one in the list and click **Start**. Right-clicking a
model offers **Details…**, **Show in folder** and **Delete…**; each row shows the model's size, whether it should run
fast on your computer, and whether it is the recommended choice for it. Add a model, model details, Help and About open
in separate windows that you can move and resize like any other window.

The panel on the right shows how the model runs: the context size (**4K** to **256K**, each with a dot that shows
whether it fits, and **Other…** offering more, up to 2M where the model supports it), whether it runs on the graphics
card, the processor or both, its **Capabilities** and the tools it may use. **Capabilities** has a switch for each
thing the chat can do: **Auto-compact**, off until you turn it on, makes room when a conversation nears the end of the
context, so that the chat can go on: what older tool calls gave is no longer sent (the chat still shows it), and if that
is not enough the earlier messages are summarized, also between the steps of a long run of tool calls. The menu beside
its switch sets the share of the context from which it does so (50% to 90%, 75% unless you choose otherwise). Models
that think have **Thinking** and **Show thinking**. A model whose thinking goes in circles (the same few lines over and
over) is stopped, and the answer is asked for without thinking; an answer that repeats itself without end is stopped
where it began to. With llama.cpp, each request carries the values the model's makers recommend for picking its words
(for Qwen3.5, a presence penalty of 1.5 against endless repetition), for thinking and for answering without it; the
chat's **Options…** can use the engine's own or your own instead, and turn the stopping off. While the model runs, **How it runs** is at the bottom of the panel and shows how much of the context the
chat uses, for example **12K of 64K**. The button at the top of the panel hides it, and the button at the right end of
the toolbar shows it again.

Choose the engine under **This computer**, at the top of the sidebar. An engine that is not yet installed has an
**Install** button on its page; pulling a model starts Ollama automatically. Help (F1), with illustrated pages, a
button that highlights each part of the window and a short tour, [Jinson](https://jinson.everybodyai.dev) (another
application by EverybodyAI, an assistant you talk to), About, and the light and dark theme are at the bottom of the sidebar. Settings (Ctrl+,) is in the **QuickAI** menu at the top.

## Chat

The page below the toolbar is a chat with the running model, with nothing to install and no browser required.
Responses stream as they are generated, along with the generation speed (tokens per second). While a response is being
written, the round button at the right of the chat box, or **Esc**, stops it at once; what was written stays, and
**Continue** lets the model go on from where it stopped. The paper clip attaches
images for models that support vision, or inserts text files into the message; **Ctrl+V** does the same with copied
files, a screenshot or a copied picture, and so does dropping files on the chat. Each picture shows as a small preview
until it is sent. The wrench next to the paper clip offers the tools of your MCP servers. A response can be copied or regenerated, and the last message can be edited and sent again.
The **⋯** menu at the right end of the toolbar contains **Keep chats**, **Options…** (instructions for the model, how
creative its responses are and their maximum length), **Hands-free**, **Summarize earlier messages** (what Auto-compact
does, when you choose; the summary can be read and corrected in the chat) and **Export this chat…**, which saves the
chat as Markdown.

Conversations are not saved unless you enable **Keep chats** in that menu; each conversation is then stored as a file
on your computer.

Keyboard shortcuts: Ctrl+Enter starts or stops the model, Ctrl+K adds a model, Ctrl+L focuses the chat box, Esc stops
the response being written, Ctrl+, opens Settings and F1 opens Help. With voice enabled, hold Ctrl+Space to talk, and
press Ctrl+Shift+Space to start or end hands-free mode.

## Talk to it (experimental)

Voice is a new feature and is off until you enable **Use voice** in **Settings → Voice**; until then, QuickAI shows no
microphone and never opens it. Once enabled, the microphone in the chat box transcribes what you say: click it and
speak, or hold **Ctrl+Space**. Your words appear in the box, where you can edit them before sending. **Read aloud**
below a response reads it with a voice you install, highlighting the sentence being read. **Hands-free** (in the **⋯**
menu, or Ctrl+Shift+Space) listens, sends what you said when you pause, reads the response aloud and listens again;
**Back to chat**, or **Esc**, stops the voice and returns to the chat, where the response stays.
**Listen for a wake word** (off by default) waits for a word, **Sebastian** unless you choose another, and then holds a
spoken conversation in the open chat. Say the word and your question together, or say the word alone and pause: QuickAI
then answers aloud ("Yes? How can I help?", which you can change, shorten to "Yes?" or turn off) and, once it has said
it, waits six seconds for your question (talking stops the clock). After each answer, read aloud to its last word, it
listens for more for a while; the conversation ends when you say "thanks" or "that is all", when the model judges that
you are done, or when nothing more is said in that time. Saying the word while an answer is read interrupts it at once. While it waits, the microphone stays
open and its sound stays on your computer; a chip at the top right of the chat shows it and pauses it. **Clean up the
microphone** (Settings → Voice, on by default) evens out how loud your voice is, lowers steady noise, and takes the
response being read aloud out of what the microphone hears, with
[sonora](https://github.com/dignifiedquire/sonora), WebRTC's audio processing in Rust: the wake word is then heard from
a quiet microphone and over a response. **Try it**, beside the word, records you saying it as often as you like, marks
each time it would have woken, plays the recording back, and lets you mark where you said the word: it then suggests the
setting of **Wakes** that catches them. Tries are kept in `~/.quickai/voice/wake-tries` on your computer, to tune the
wake word with later, until you delete them. **Your voice** learns how you say the word: hold its button while you say
it, a few times (or keep the words you marked in a try), and the ways the wake word's model hears you that are close to
the word are listened for too. It says how many of your recordings wake it now and how many did before, checked one at a
time against what the others taught; on ten voices saying "Sebastian", what was learnt from two recordings took the
third from 15 of 30 woken to 25 of 30, with none of 20 recordings of other speech waking it. With four recordings or
more, QuickAI also knows the word by the sound of your voice, compared with your recordings, which helps most when the
wake word's model does not understand your accent: about eight, said from where you usually sit, work well, and a few
more on another day help most. On one person's 48 recordings of "Sebastian", made in three sittings, of which the wake
word's model recognised 5, the recordings of one sitting recognised 57 of 67 from the others (between 11 of 19 and 10 of
10 for each pair). A sound only somewhat like your recordings is checked first: nothing happens until the speech model
has written down what you said and it begins with the word, or with a way it wrote your recordings. If nothing happens,
say the word again: said alone and written the same way twice running, it is taken for the word, and that way of writing
it is accepted at once until QuickAI closes. This recognises the word as you say it; it does not verify who is speaking, and it is not a security feature. **Try it** also says, each
time you said the word, whether it woke by your voice or by the model, was rejected, or was missed, and adds the missed
ones to your recordings with one click. The recordings are kept in `~/.quickai/voice/wake-voice` (on Linux and macOS,
readable by your user account alone, as are the tries; QuickAI makes older ones so when it starts) until you press
**Forget it**. Learning uses QuickAI's voice program; if it is not on your computer in the
version QuickAI needs, the button says what will be downloaded before you press it.

All processing happens on your computer, on the processor. By default, QuickAI uses the speech model that
made the fewest mistakes in your language: **Parakeet Ultra** (672 MB) for English and 13 other European languages,
**TinyASR** (30 to 40 MB) for 62 more, such as Hindi, Malayalam, Arabic, Chinese, Greek and Swedish, and **Whisper
base** (82 MB) for the others; it goes by the language you select, or by your system's. The bundled packages include Parakeet Ultra and Whisper base; otherwise QuickAI asks to download the one you
need on first use. If a model is already on your computer and another is better for your language, QuickAI
offers the better one once, and continues with the one you have if you choose **Not now**. Each version of QuickAI runs one version of its voice programs.
After an update, QuickAI lists what your voice features need, with its size, in a single request, and downloads it only
when you agree. **Settings → Voice** lets you set the language you speak, choose another speech model, and have every
response read aloud, which is off by default.

- **Parakeet Ultra** (NVIDIA's Parakeet, trained further by Moondream) is more accurate than Whisper base and small,
  also with people talking nearby, and quicker. It recognizes the language by itself and writes only the 25 it knows. It
  uses about 1 GB of memory, more for a long recording.
- **TinyASR** (Telegram's [TinyASR](https://github.com/dkaraush/tinyasr)) hears 75 languages, in packs of one to seven
  languages each; QuickAI downloads the pack of your language. It is quick, uses little memory (about 130 MB), and writes
  capitals, where the language has them, and punctuation. It listens for one language, so select yours if it is not your
  system's. For the languages where Parakeet Ultra is the default, it is the small alternative.
- **Whisper** (base, small and large turbo) hears 100 languages.
- **Omnilingual** (Meta's Omnilingual ASR, 1600 languages; 366 MB, or 1.0 GB for the large one) is for languages that
  none of the others knows. It writes without capitals or punctuation.

A speech model is loaded when you begin to talk and unloaded after ten minutes without use. When you select your
language, Settings suggests a more accurate model where there is one. TinyASR runs in QuickAI itself; the others are run
by [quickai-whisper](https://github.com/everybodyai/quickai-whisper), built on
[whisper.cpp](https://github.com/ggml-org/whisper.cpp), and
[quickai-voice](https://github.com/everybodyai/quickai-voice). The lists of languages are grouped by region, with
English first and the most widely spoken languages after it, and can be searched by a language's name in English or in
itself.

QuickAI does not include a voice for reading aloud. In **Settings → Voice**, **Read in** sets the language responses
are read in (English unless you choose another), and **Voice** offers the voices for it, each downloaded on request:

- **Kokoro**: natural voices for English, Chinese, Hindi, Spanish, French, Italian and Portuguese
  ([Kokoro-82M](https://huggingface.co/hexgrad/Kokoro-82M), Apache-2.0), 350 MB (or a smaller download of 132 MB),
  together with QuickAI's voice program [quickai-voice](https://github.com/everybodyai/quickai-voice) (GPL-3.0), built
  on [sherpa-onnx](https://github.com/k2-fsa/sherpa-onnx). Speech is generated on your computer.
- **Voices for 98 languages in all**: [Piper](https://github.com/rhasspy/piper) voices, Meta's
  [MMS](https://huggingface.co/facebook/mms-tts) voices, [Nabra](https://huggingface.co/oddadmix/Nabra-82M-v0.1) for
  Arabic, and voices of Coqui and Mimic 3, 27 to 129 MB each. Each was tested by having speech recognition
  write back what it read, and each keeps its own license, which Settings shows: a license that limits commercial use,
  such as MMS's (non-commercial use only) or the IndicTTS license of IIT Madras (businesses agree terms with it), has
  an (i) mark with its terms.
- **A language without a voice yet**: QuickAI offers only voices whose license allows it. Settings says so, and the
  default voice, Kokoro, reads in the meantime. If you find a voice for your language, you can use it as your own:
- **A voice from a folder**: any voice you have that sherpa-onnx can read, such as Kokoro, Kitten, Piper or Matcha.
- **A speech server**: a server that implements OpenAI's `/v1/audio/speech`, for voices QuickAI cannot run itself.
- **A program of your own**: a command that reads its input aloud.

## Give your model tools

**MCP servers**, at the bottom of the sidebar, adds servers that implement the Model Context Protocol, which let a
model read files, fetch web pages and more. Add a server by its command or address, or paste the JSON from its
documentation. QuickAI runs these servers on your computer and offers their tools in its chat (the wrench in the chat
box), with llama.cpp or Ollama, including for a model running on another computer. A prompt asks for your approval
before each call (**Allow once**, **Always allow**, **Deny**). A picture a tool returns, such as a screenshot, goes to a
model that reads pictures, and a sound to one that hears; a PDF file is read as its text, with its first pages as
pictures; a file a tool links to is read from its server. llama.cpp's own chat page offers the tools as well.
[docs/mcp-servers.md](docs/mcp-servers.md) includes a worked example, servers to try, and troubleshooting steps for a
server that does not start.

## Run models on another computer

A desktop with a powerful graphics card, or a rented GPU server, can run the models while you use them from here:
click **This computer** at the top of the sidebar, choose **Add a computer…**, and enter its SSH address (hosts from
your `~/.ssh/config` are suggested). QuickAI tests the connection step by step and explains how to resolve any step
that fails; then select the computer in the same menu. The model list then shows the models stored on that computer;
**Start** runs the selected model there, and the chat and **Connect an app** work just as they do locally.

The panel on the right then counts that computer: its memory and graphics cards, where each context length fits, and
how fast the model should answer there. **Recommended** and **Add a model** are for that computer, and **Get** has it
download the model itself, in the background; a model of this computer can be copied there, and a model there can be
deleted from its menu. A model started there keeps running when you close QuickAI, until you stop it, and QuickAI
connects to it again the next time it starts. An optional **Terminal** tab (**Settings › Other computers**, off unless
you turn it on) runs commands on that computer.

QuickAI connects using your own `ssh` client (your keys, agent and `~/.ssh/config` are used as they are) and opens no
network port on either side: the engine on the remote computer listens on its own loopback interface, and an SSH
tunnel forwards its port to this computer, on the same port number unless you specify another (**Port here**, under
the computer's **More options**). On the remote computer, run Ollama (or ComfyUI) as you normally would, or
`quickai-headless up` with a configuration.

QuickAI can also set the remote computer up itself (**QuickAI sets it up**, when you add it): it copies its own
`quickai-headless` there (for Linux on x86-64 or ARM64, Windows on x86-64, or macOS) and runs the selected
configuration with it. This is how Strata runs on another computer, such as a DGX Spark: the model's files are
downloaded there, and Strata prepares them there.

## Use it from other apps

While a model runs, QuickAI serves an OpenAI-compatible API on your machine (**Connect an app**, in the panel on the
right, shows the details):

```bash
curl http://127.0.0.1:8080/v1/chat/completions \
  -H "Content-Type: application/json" \
  -d '{"model": "local", "messages": [{"role": "user", "content": "Hello!"}]}'
```

Any client that accepts a custom OpenAI base URL works: set it to `http://127.0.0.1:8080/v1`, with any API key.

### From a phone

[QuickAI for Android](https://github.com/everybodyai/quickai-android) can chat with the models this computer runs. In
**Connect an app**, choose **Phone**, turn on **Let phones connect**, and scan the code with the phone (**Computers ›
Scan a code**). The phone then lists each running model: those on this computer, and those QuickAI runs on your other
computers. This is off until you turn it on. While it is on, QuickAI listens on your network and asks each device for a
key, which the code contains; the connection is plain HTTP, so use it on a network you trust. **New key** shuts out
every phone that connected.

## Engines

| Engine | Purpose | How to get it |
| --- | --- | --- |
| **llama.cpp** | Chat, code, vision and embeddings with any GGUF model | Built in |
| **Ollama** | The Ollama model library | Choose **Ollama** in the engine menu under **This computer**, then **Install Ollama**; downloaded and checksum-verified on request |
| **ComfyUI** | Images and video from workflows (Wan 2.2, LTX-Video and more) | Choose **ComfyUI** in the engine menu under **This computer**, then **Install ComfyUI**; installed from source into its own environment, with ComfyUI-Manager unless you deselect it |
| **Strata** (experimental) | Very large models (Qwen4 35B A3B, Qwen3.8 Flash Next, Muse Glimmer 1.5, Mistral 5 Nano and others) on one graphics card: it keeps the parts used most on the card, the rest in memory, and reads what does not fit from the drive | Choose **Strata** in the engine menu, then **Install Strata**; then **Get** a model on **Models for Strata**, which Strata's own setup prepares. It needs a graphics card it supports (NVIDIA on Linux or Windows, AMD Radeon RX 6000 or newer, Intel Arc on Linux, Apple silicon); elsewhere it is greyed in the menu |
| **Open WebUI** | A full-featured chat interface for Ollama | Settings → Open WebUI, with Ollama selected; offline by default |

Support for Strata is experimental: QuickAI's side of it is tested with a stand-in for Strata and with Strata's own
setup, and on a graphics card it has so far run two models (Inkling 2 Mini and Muse Glimmer 1.5, on an AMD card). If you try it, please
[tell us what you find](https://github.com/everybodyai/quickai/issues).

Every engine QuickAI installs resides under `~/.quickai`, starts on `127.0.0.1` only, and has its own outbound
reporting disabled. Ollama, for example, runs with `OLLAMA_NO_CLOUD=1`, and Strata with `STRATA_NO_ACQUIRE=1` and
`STRATA_UPDATE_CHECK=0`.

## On a server

`quickai-headless` is QuickAI without the window, intended for rented GPU servers. It takes a configuration exported from
the application, installs what it requires, downloads the models, and starts it:

```bash
quickai-headless init  vision-chat.toml   # write the file of what this configuration needs from you
quickai-headless check vision-chat.toml   # show what would be done, from where, and how big; change nothing
quickai-headless up    vision-chat.toml   # do it, start it, stay until Ctrl-C
```

It listens on the loopback interface only; connect to it through an SSH tunnel. See
[docs/headless.md](docs/headless.md).

## Limitations

[docs/limitations.md](docs/limitations.md) lists what QuickAI does not do, or does less well than you may expect; the
application shows the same list under **About › Limitations**. In short:

- AI models can be wrong. Do not rely on them for medical, legal, financial or other safety-critical decisions.
- QuickAI runs one model at a time on this computer, and does not look for new versions of itself.
- Voice and Strata are experimental. The wake word can be missed, and it does not verify who is speaking.
- Strata's engine for AMD cards reads pictures with one thread of the processor for Inkling 2 Mini, which took 700
  seconds for one screenshot. QuickAI therefore has an AMD card read them; **Pictures**, under **How it runs**, changes
  this.

## Privacy

- Prompts and responses pass only between your browser or application and the local server. QuickAI does not send
  them anywhere else, and its developer never receives them.
- Voice is off until you enable it. Once enabled, speech captured by the microphone is transcribed on your computer,
  and the recording is not kept.
- Phones on your network can reach the models only after you turn on **Let phones connect**, and only with its key.
  See [PRIVACY.md](PRIVACY.md#what-the-app-does-with-your-data).
- There are no accounts, no automatic update checks and no telemetry. When a problem occurs (QuickAI crashes, an
  engine stops unexpectedly, or the window stops responding), QuickAI displays an anonymous report, and a single click
  opens QuickAI's website or a GitHub issue with the report pre-filled, for you to review and submit if you wish. See
  [PRIVACY.md](PRIVACY.md#problem-reports).
- The internet is used only when you search for or download a model or an engine, and the application indicates when
  it does so.
- If you install ComfyUI with its Manager (selected by default), the Manager downloads its lists of nodes and models
  from GitHub and the Comfy Registry each time ComfyUI starts. Custom nodes it installs are third-party software.
- If you install Strata, its program downloads the engine for your graphics card from Strata's signed list of
  releases on GitHub. Its models come from Hugging Face, or from ModelScope only if you choose it on **Models for
  Strata** or in **Add a model**.
- Everything QuickAI stores (settings, configurations and downloaded models) remains in your own folders.
- QuickAI is designed so that nothing leaves your computer without your request. We take care to ensure this, but as
  no software is free of defects, it cannot be guaranteed; see [PRIVACY.md](PRIVACY.md#limitations).

The full policy is available in [PRIVACY.md](PRIVACY.md).

## Build from source

```bash
git clone https://github.com/everybodyai/quickai
cd quickai
cargo run --release -p quickai
```

To run a model, you also need a llama.cpp build, and for the microphone, the speech program from
[quickai-whisper's releases](https://github.com/everybodyai/quickai-whisper/releases).
[docs/development.md](docs/development.md) covers the setup, the code layout, and the checks CI runs.

## License

QuickAI is open source under the [MIT License](LICENSE): you may use it for any purpose, personal or commercial, and
modify and redistribute it. It is provided "as is", without warranty of any kind. Organizations that need assistance
deploying QuickAI can obtain paid help and support from EverybodyAI: see
[everybodyai.dev/organizations](https://everybodyai.dev/organizations).

The components QuickAI bundles or downloads retain their own licenses
([THIRD_PARTY_LICENSES.md](THIRD_PARTY_LICENSES.md)), and each model you download is subject to its own license.

## Contributing

Bug reports, ideas and pull requests are welcome; please read [CONTRIBUTING.md](CONTRIBUTING.md) first.
Contributions are accepted under the MIT License, the same license as the code, and all participants are expected to
follow the [Code of Conduct](CODE_OF_CONDUCT.md). Please report security issues privately, as described in
[SECURITY.md](SECURITY.md).

---

<p align="center">
  QuickAI is made by <a href="https://everybodyai.dev"><strong>EverybodyAI</strong></a>: tools that make AI usable by everybody, on their own computers.
</p>
