# Limitations

What QuickAI does not do, or does less well than you may expect. The application shows the same list under
**About › Limitations**.

## In general

- **Accuracy.** AI models can produce inaccurate, biased or incomplete output. Do not rely on them for medical, legal,
  financial or other safety-critical decisions.
- **One model at a time.** QuickAI runs one model at a time on this computer.
- **No update checks.** QuickAI does not look for new versions of itself. They are announced on its website.
- **Systems.** QuickAI is developed and tested mainly on Linux. It has been used less on Windows, and packages for macOS
  are not yet available.
- **Access from this computer.** The address for other applications has no password: any program on this computer can
  use it while a model runs.
- **Phones.** The connection to a phone is not encrypted. Use it only on a network you trust.

## Chat and tools

- **Summaries leave things out.** Auto-compact replaces earlier messages with a summary, and small models summarize
  less well than large ones. The chat still shows the original messages.
- **Tools are for QuickAI's own chat.** Other applications do not receive your MCP servers' tools automatically.
- **Images and video.** ComfyUI has no chat and does not use tools.
- **Open WebUI keeps its first address.** If Ollama's port changes later, change the address in Open WebUI's own
  settings as well.

## Voice (experimental)

- **The wake word can be missed.** How well it is heard depends on your accent, the microphone and the room. Your own
  recordings help.
- **It is not a security feature.** The wake word does not verify who is speaking.
- **Languages.** Speech recognition covers more languages than reading aloud: not every language has a voice yet.

## Strata (experimental)

- **Little tested on real graphics cards.** With QuickAI, Strata has so far answered with two models (Inkling 2 Mini, and
  Muse Glimmer 1.5 30B in its smallest build) on one AMD card. Its other models and other cards have not been tried.
- **Graphics cards.** Strata needs a card it supports: NVIDIA on Linux or Windows, AMD Radeon RX 6000 or newer, Intel
  Arc on Linux, or Apple silicon. It cannot run on the processor alone.
- **Pictures with Inkling 2 Mini on an AMD card.** Strata's engine for AMD uses only one thread of the processor to
  read a picture. On one computer, a single screenshot took 700 seconds, with the processor about 5% busy. QuickAI
  therefore has the graphics card read pictures when it finds an AMD card (Pictures: Auto), which was clearly faster on
  that computer and takes about 1 GB of the card's memory. If the card has no room for this, the processor reads the
  picture, slowly. Pictures can also be set to Card, Processor or Off under How it runs.
- **Large pictures are made smaller.** When Inkling 2 Mini reads them, pictures above 0.8 megapixels are usually reduced
  to that size first, so small print can be misread.
- **Qwen4 on an AMD card reads no pictures.** Strata leaves pictures off for it there.
- **Builds you add yourself are not tested by Strata.** A build found in Add a model is added only if Strata's own check
  says it can run it, but that check looks at the model's layout, not at the quality of its answers. The memory shown
  for it is an estimate. Qwen4 35B A3B, Hy4.1 Flash and Muse Glimmer 1.5 can only be run in the builds of Strata's own list,
  and builds can be added on this computer only, not on another one QuickAI sets up.
- **A change prepares the model again.** This applies to the context length, pictures and the other Strata choices under
  How it runs.
