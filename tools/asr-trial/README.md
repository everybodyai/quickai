# TinyASR beside QuickAI's speech models

A trial of 2027-01-01; TinyASR became a part of QuickAI after it (C249, `vendor/tinyasr`), and this is what it was measured with. [TinyASR](https://github.com/dkaraush/tinyasr) (Telegram; Apache-2.0) is a speech
recognition library in Rust with models of 30 to 38 MB for 75 languages. The question: is it worth having, for English and for
Malayalam?

**Malayalam: yes.** It makes the fewest mistakes of all in every set, with a twenty-fifth of the download and about a fifteenth of the memory of
Omnilingual large. **English: not in place of Parakeet**, which makes fewer mistakes in every set; but it does better than Whisper base in all of
them (by little in the books), in half the size.

## Results

Share of the words wrong, in percent (letters wrong in brackets, spaces not counted). 100 clips a set, processor only.

| English | Read sentences (FLEURS) | Books (LibriSpeech other) | People talking behind | Speakers of India (Common Voice) |
|---|---|---|---|---|
| Parakeet Ultra | **7.7** (4.5) | **4.1** (1.9) | **10.2** (6.0) | **4.7** (1.6) |
| Whisper small | 8.5 (4.7) | 10.2 (5.1) | 15.5 (8.9) | 12.6 (5.6) |
| TinyASR `en-ru-uk` | 9.6 (5.2) | 13.4 (5.6) | 16.3 (9.5) | 11.3 (4.3) |
| TinyASR `en-es-it-pt` | 11.0 (5.9) | 12.2 (5.5) | 18.9 (10.8) | 12.1 (5.0) |
| Whisper base | 17.8 (11.4) | 15.4 (9.2) | 39.4 (25.3) | 18.3 (8.5) |

Whisper large turbo, on the first 50 of the FLEURS clips only: 7.0 (3.8).

| Malayalam | Read sentences (FLEURS) | Read by volunteers (OpenSLR 63) | People talking behind | In their own words (Vaani) |
|---|---|---|---|---|
| TinyASR `ta-te-kn-ml` | **15.9** (3.2) | **18.8** (3.6) | **17.5** (3.8) | **39.5** (13.4) |
| Omnilingual large | 24.9 (3.8) | 26.4 (4.0) | 29.8 (6.0) | 58.1 (17.7) |
| Omnilingual | 35.5 (5.6) | 39.0 (5.8) | 41.4 (7.7) | 70.3 (23.4) |

Whisper base and small, on 25 clips: 120 and 129, which is nothing usable. In Malayalam a word counts as wrong when it is joined to the next, which is
often a matter of taste: the letters say more.

| i9-10850K, 4 threads | Model on the disk | Memory | Load | 5 s clip | 15 s clip |
|---|---|---|---|---|---|
| TinyASR, English | 38 MB | 79 MB | 0.2 s | 0.13 s | 0.28 s |
| TinyASR, Malayalam | 43 MB | 130 MB | 0.2 s | 0.17 s | 0.52 s |
| Parakeet Ultra | 641 MB | 1357 MB | 1.7 s | 0.21 s | 0.69 s |
| Omnilingual | 350 MB | 1002 MB | 0.8 s | 0.44 s | 1.62 s |
| Omnilingual large | 985 MB | 2003 MB | 2.0 s | 1.04 s | 3.49 s |
| Whisper base | 78 MB | 158 MB | 0.1 s | 0.53 s | 0.76 s |
| Whisper small | 253 MB | 392 MB | 0.1 s | 1.79 s | 2.44 s |

The computer was in use by others meanwhile, so the times are about right, not exact.

## Every language

The first 25 sentences of FLEURS in each, share of the words wrong in percent (`*`: of the letters, where words are not
spaced). With so few, two or three points are chance. It is near TinyASR's own figures throughout, so each language has the
right pack and code (`languages.py`). Not among them: Albanian, Bashkir, Kurmanji, Nynorsk, Sinhala, Tatar and Turkmen.

Beside Parakeet Ultra, in the languages it knows (**TinyASR better**):

| | en | ru | uk | es | it | pt | fr | de | pl | cs | sk | nl |
|---|---|---|---|---|---|---|---|---|---|---|---|---|
| TinyASR | 7.4 | 8.5 | 7.0 | 3.4 | 3.4 | 5.6 | 7.9 | 7.7 | **6.6** | **9.2** | **5.4** | 12.6 |
| Parakeet | 5.2 | 7.5 | 5.7 | 2.1 | 1.3 | 3.6 | 5.0 | 3.5 | 7.3 | 10.8 | 6.7 | 7.4 |

| | sv | da | ro | hu | fi | et | el | bg | hr | sl | lt | lv |
|---|---|---|---|---|---|---|---|---|---|---|---|---|
| TinyASR | 17.4 | **13.5** | 12.2 | 14.6 | 11.7 | **9.0** | **9.6** | **6.1** | **7.3** | **13.8** | **12.1** | **7.0** |
| Parakeet | 16.7 | 14.9 | 10.0 | 12.5 | 11.3 | 13.4 | 25.2 | 8.4 | 11.1 | 19.7 | 21.4 | 20.0 |

In the others:

| | no | is | af | sr | bs | mk | be | hi | mr | ur | bn | gu |
|---|---|---|---|---|---|---|---|---|---|---|---|---|
| TinyASR | 9.4 | 9.3 | 14.6 | 7.1 | 6.9 | 6.7 | 11.5 | 10.0 | 18.5 | 15.5 | 12.9 | 18.2 |

| | pa | or | as | ta | te | kn | ml | zh | ja | yue | ko | ar |
|---|---|---|---|---|---|---|---|---|---|---|---|---|
| TinyASR | 18.6 | 24.1 | 19.9 | 27.0 | 17.8 | 20.3 | 18.6 | 10.0* | 7.3* | 7.8* | 12.6 | 12.5 |

| | fa | am | ckb | he | id | ms | vi | th | lo | my | km | tr |
|---|---|---|---|---|---|---|---|---|---|---|---|---|
| TinyASR | 8.7 | 19.0 | 33.3 | 25.2 | 5.1 | 9.5 | 6.6 | 9.2* | 14.1* | 7.0* | 7.1* | 7.4 |

| | az | uz | kk | ky | tg | mn | ka | hy |
|---|---|---|---|---|---|---|---|---|
| TinyASR | 9.4 | 10.3 | 8.4 | 9.9 | 8.6 | 9.1 | 12.6 | 12.8 |

Uzbek is written in the alphabet that is official from April 2027 (ş, ç, ö, ğ for sh, ch, oʻ, gʻ), which is not counted as wrong.

## Noticed

- For silence, hiss, hum and clicks TinyASR, Parakeet and Omnilingual write nothing; Whisper base makes up sentences (`extra.py`).
- TinyASR writes full stops, commas and figures in Malayalam ("6:30-നും"); Omnilingual writes neither stops nor commas and garbles figures. It writes some
  English words in Latin letters ("ATM", "State Bank of India"), which counts as wrong here though a person may prefer it.
- **88 to 99 in 100 of its Malayalam answers end in a stray `'`**, and most in Tamil, Telugu and Kannada; in no other language. QuickAI takes it off.
- It must be told the language. Its own language detector (4 MB) was not tried.
- Its live dictation is as accurate as the pass over a recording, but took 11 to 13 times as long here (handed 100 ms at a time).
- Its own benchmark has the same order: in FLEURS English 7.8 to Parakeet v3's 4.9, Malayalam 18.7 to the small Omnilingual's 36.7.
- The library is weeks old: no release on GitHub, and the 0.1.0 of crates.io is older than what this uses.

- A recording of ten minutes took 11 s and 200 MB of memory.

Not tried: a real microphone, names of one's own, Windows and Mac.

## Again

```sh
git clone --filter=blob:none --no-checkout https://github.com/dkaraush/tinyasr.git     # here; the whole of it is over 1 GB
cd tinyasr && git sparse-checkout set --no-cone /src/ /include/ /Cargo.toml && git checkout 82df8aaa266baacd80f54f80459028dd24e55b31 && cd ..
cargo build --release
pip install numpy soundfile scipy jiwer whisper-normalizer pyarrow
export QUICKAI_VOICE=…/quickai-voice QUICKAI_WHISPER=…/quickai-whisper-avx2             # the models: ~/.quickai/speech
python compare.py DATA prepare; python compare.py DATA fetch                            # picks the clips
python compare.py DATA run tinyasr-ml ml-vaani                                          # a model, a set
python compare.py DATA score; python compare.py DATA speed tinyasr parakeet
```

`DATA` holds:

- `models/`: `en-ru-uk.tzf`, `en-es-it-pt.tzf`, `ta-te-kn-ml.tzf` and `silero_vad.onnx`, unpacked, from `TelegramMessenger/TinyASR` on Hugging Face at `688bb321`
- `en_us.tsv`, `en_us.tar.gz`, `ml_in.tsv`, `ml_in.tar.gz`: the `test` files of `google/fleurs`
- `libri-other.tar.gz`: OpenSLR 12, `test-other`; `ml_female.zip`, `ml_female.tsv`: OpenSLR 63
- `ml-vaani-0.parquet`, `ml-vaani-1.parquet`: the `test` files of `kurianbenoy/vaani-malayalam-regional-eval`
- `en-india-0.parquet`: the first file of `ishands/commonvoice-indian_accent`
