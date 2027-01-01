"""TinyASR beside QuickAI's speech models, in English and Malayalam, on the same clips (README.md).

  compare.py DATA prepare                 picks the clips from the archives in DATA, makes the noisy ones
  compare.py DATA run MODEL SET [N]       has MODEL write down SET (its first N clips); DATA/out/SET.MODEL.jsonl
  compare.py DATA fetch                   picks the clips of ml-vaani and en-india from their parquet files
  compare.py DATA speed MODEL...          how long each takes for a 5 and a 15 second clip, one model at a time
  compare.py DATA score                   the tables
"""
import csv, io, json, os, random, re, subprocess, sys, tarfile, time, unicodedata, zipfile
from pathlib import Path

import numpy as np
import soundfile

DATA = Path(sys.argv[1])
HERE = Path(__file__).resolve().parent
SPEECH = Path(os.environ.get("SPEECH", Path.home() / ".quickai/speech"))
VOICE = os.environ.get("QUICKAI_VOICE", "quickai-voice")
WHISPER = os.environ.get("QUICKAI_WHISPER", "quickai-whisper-avx2")
THREADS = os.environ.get("THREADS", "4")
CLIPS = 100
RATE = 16000


def command(model):
    tiny = [str(HERE / "target/release/tinyasr-hear")]
    vad = str(DATA / "models/silero_vad.onnx")
    hear = [VOICE, "--hear", "--threads", THREADS]
    whisper = lambda name: [WHISPER, "--threads", THREADS, "--model", str(SPEECH / name)]
    parakeet, small, large = (SPEECH / d for d in ("parakeet-tdt-0.6b-ultra", "omnilingual-asr-300m-v2", "omnilingual-asr-1b-v2"))
    return {
        "tinyasr": tiny + [str(DATA / "models/en-ru-uk.tzf"), vad, THREADS],
        "tinyasr-es": tiny + [str(DATA / "models/en-es-it-pt.tzf"), vad, THREADS],
        "tinyasr-live": tiny + [str(DATA / "models/en-ru-uk.tzf"), vad, THREADS, "live"],
        "tinyasr-ml": tiny + [str(DATA / "models/ta-te-kn-ml.tzf"), vad, THREADS],
        "tinyasr-ml-live": tiny + [str(DATA / "models/ta-te-kn-ml.tzf"), vad, THREADS, "live"],
        "whisper-base": whisper("ggml-base-q8_0.bin"),
        "whisper-small": whisper("ggml-small-q8_0.bin"),
        "whisper-turbo": whisper("ggml-large-v3-turbo-q5_0.bin"),
        "parakeet": hear + ["--tokens", str(parakeet / "tokens.txt"), "--encoder", str(parakeet / "encoder.int8.onnx"),
                            "--decoder", str(parakeet / "decoder.int8.onnx"), "--joiner", str(parakeet / "joiner.int8.onnx")],
        "omnilingual": hear + ["--tokens", str(small / "tokens.txt"), "--model", str(small / "model.int8.onnx")],
        "omnilingual-large": hear + ["--tokens", str(large / "tokens.txt"), "--model", str(large / "model.int8.onnx")],
    }[model]


def sound_of(blob):
    sound, rate = soundfile.read(io.BytesIO(blob), dtype="float32")
    if sound.ndim > 1:
        sound = sound.mean(axis=1)
    if rate != RATE:
        from scipy.signal import resample_poly
        from math import gcd
        g = gcd(rate, RATE)
        sound = resample_poly(sound, RATE // g, rate // g).astype("float32")
    return sound


def keep(name, clips):
    folder = DATA / "sets" / name
    folder.mkdir(parents=True, exist_ok=True)
    with open(folder / "clips.jsonl", "w") as f:
        for i, (sound, text) in enumerate(clips):
            np.save(folder / f"{i}.npy", sound.astype("float32"))
            f.write(json.dumps({"n": i, "text": text, "seconds": len(sound) / RATE}, ensure_ascii=False) + "\n")
    print(name, len(clips), "clips", round(sum(len(s) for s, _ in clips) / RATE / 60, 1), "minutes", flush=True)


def prepare():
    chance = random.Random(7)
    for name, lang in (("en-fleurs", "en_us"), ("ml-fleurs", "ml_in")):
        rows = {}  # a sentence once, whoever reads it
        listed = list(csv.reader(open(DATA / f"{lang}.tsv"), delimiter="\t", quoting=csv.QUOTE_NONE))
        chance.shuffle(listed)
        for r in listed:
            rows.setdefault(r[0], (r[1], r[2]))
        chosen = dict(list(rows.values())[:CLIPS])
        sounds = {}
        with tarfile.open(DATA / f"{lang}.tar.gz") as t:
            for m in t:
                if os.path.basename(m.name) in chosen:
                    sounds[os.path.basename(m.name)] = sound_of(t.extractfile(m).read())
        keep(name, [(sounds[n], text) for n, text in chosen.items()])
    with tarfile.open(DATA / "libri-other.tar.gz") as t:
        said, flacs = {}, {}
        for m in t:
            if m.name.endswith(".trans.txt"):
                for line in t.extractfile(m).read().decode().splitlines():
                    key, text = line.split(" ", 1)
                    said[key] = text
            elif m.name.endswith(".flac"):
                flacs[Path(m.name).stem] = t.extractfile(m).read()
    keys = sorted(k for k in said if k in flacs)
    chance.shuffle(keys)
    keep("en-books", [(sound_of(flacs[k]), said[k]) for k in keys[:CLIPS]])
    with zipfile.ZipFile(DATA / "ml_female.zip") as z:
        rows = [r for r in csv.reader(open(DATA / "ml_female.tsv"), delimiter="\t", quoting=csv.QUOTE_NONE) if len(r) >= 2]
        names = {Path(n).stem: n for n in z.namelist() if n.endswith(".wav")}
        rows = [(r[0].strip(), r[-1].strip()) for r in rows if r[0].strip() in names]
        chance.shuffle(rows)
        keep("ml-crowd", [(sound_of(z.read(names[k])), text) for k, text in rows[:CLIPS]])
    # four people talking behind it, 10 dB quieter
    for clean, behind, name in (("en-fleurs", "en-books", "en-noisy"), ("ml-fleurs", "ml-crowd", "ml-noisy")):
        others = [np.load(DATA / "sets" / behind / f"{i}.npy") for i in range(CLIPS)]
        mixed = []
        for i, clip in enumerate(clips_of(clean)):
            sound = np.load(DATA / "sets" / clean / f"{i}.npy")
            babble = sum(np.resize(o / (np.sqrt(np.mean(o**2)) + 1e-9), len(sound)) for o in chance.sample(others, 4))
            babble *= np.sqrt(np.mean(sound**2)) / np.sqrt(np.mean(babble**2)) * 10 ** (-10 / 20)
            total = sound + babble
            mixed.append((total / max(1.0, np.abs(total).max()), clip["text"]))
        keep(name, mixed)


def fetch():
    """People of Kerala describing pictures in their own words (Vaani), and Common Voice's English read by people of India."""
    import pyarrow.parquet

    chance = random.Random(11)
    for ours, text, who in (("ml-vaani", "transcript", "speaker_id"), ("en-india", "sentence", "client_id")):
        rows = []
        for path in sorted(DATA.glob(f"{ours}*.parquet")):
            rows += pyarrow.parquet.read_table(path, columns=["audio", text, who]).to_pylist()
        chance.shuffle(rows)
        heard, chosen = {}, []  # two clips of a person at most
        for r in rows:
            heard[r[who]] = heard.get(r[who], 0) + 1
            if heard[r[who]] <= 2 and len(chosen) < CLIPS:
                chosen.append((sound_of(r["audio"]["bytes"]), r[text]))
        print(ours, len(heard), "people in the files")
        keep(ours, chosen)


def clips_of(name):
    return [json.loads(line) for line in open(DATA / "sets" / name / "clips.jsonl")]


def memory_of(pid):
    return int(re.search(r"VmHWM:\s+(\d+)", open(f"/proc/{pid}/status").read())[1]) // 1024


def run(model, name, most=CLIPS):
    lang = name[:2]
    (DATA / "out").mkdir(exist_ok=True)
    began = time.time()
    with subprocess.Popen(command(model), stdin=subprocess.PIPE, stdout=subprocess.PIPE) as p:
        ready = json.loads(p.stdout.readline().decode(errors="replace"))
        assert ready["ready"], ready
        loaded = time.time() - began
        with open(DATA / "out" / f"{name}.{model}.jsonl", "w") as f:
            for clip in clips_of(name)[:most]:
                sound = np.load(DATA / "sets" / name / f"{clip['n']}.npy")
                start = time.time()
                p.stdin.write(f"transcribe {clip['n']} {len(sound)} {lang}\n".encode() + sound.tobytes())
                p.stdin.flush()
                answer = json.loads(p.stdout.readline().decode(errors="replace"))
                f.write(json.dumps({"n": clip["n"], "heard": answer.get("text", ""), "error": answer.get("error"),
                                    "took": time.time() - start, "seconds": clip["seconds"]}, ensure_ascii=False) + "\n")
                f.flush()
            f.write(json.dumps({"loaded": loaded, "mb": memory_of(p.pid)}) + "\n")
        p.stdin.close()
    print(model, name, "done in", round(time.time() - began), "s", flush=True)


def speed(models):
    for model in models:
        name = "ml-fleurs" if "ml" in model or model.startswith("omni") else "en-fleurs"
        sound = np.concatenate([np.load(DATA / "sets" / name / f"{i}.npy") for i in range(3)])
        before = time.time()
        with subprocess.Popen(command(model), stdin=subprocess.PIPE, stdout=subprocess.PIPE) as p:
            p.stdout.readline()
            loaded, took = time.time() - before, []
            for seconds in (5, 15):
                part, times = sound[: seconds * RATE], []
                for _ in range(6):
                    start = time.time()
                    p.stdin.write(f"transcribe 1 {len(part)} {name[:2]}\n".encode() + part.tobytes())
                    p.stdin.flush()
                    p.stdout.readline()
                    times.append(time.time() - start)
                took.append(sorted(times[1:])[2])
            print(f"{model:18} load {loaded:5.2f} s   5 s clip {took[0]:5.2f} s   15 s clip {took[1]:5.2f} s   {memory_of(p.pid)} MB", flush=True)
            p.stdin.close()


# Spellings of the same Malayalam letter, and marks that are not heard
CHILLU = {"ണ്\u200d": "ൺ", "ന്\u200d": "ൻ", "ര്\u200d": "ർ", "ല്\u200d": "ൽ", "ള്\u200d": "ൾ", "ക്\u200d": "ൿ"}


def plain_ml(text):
    text = unicodedata.normalize("NFC", text)
    for old, new in CHILLU.items():
        text = text.replace(old, new)
    text = text.replace("\u200c", "").replace("\u200d", "").replace("ൌ", "ൗ").replace("ൻ്റ", "ന്റ").lower()
    return " ".join("".join(" " if unicodedata.category(c)[0] in "PSZC" else c for c in text).split())


def score():
    import jiwer
    from whisper_normalizer.english import EnglishTextNormalizer
    plain_en = EnglishTextNormalizer()
    chance = np.random.default_rng(7)
    for name in ("en-fleurs", "en-books", "en-noisy", "en-india", "ml-fleurs", "ml-crowd", "ml-noisy", "ml-vaani"):
        plain = plain_en if name.startswith("en") else plain_ml
        said = {c["n"]: plain(c["text"]) for c in clips_of(name)}
        print(f"\n{name}\n{'model':18} clips  words wrong (95 % range)   letters wrong  x real time   load s    MB")
        found = []
        for path in sorted((DATA / "out").glob(f"{name}.*.jsonl")):
            lines = [json.loads(line) for line in open(path)]
            rows, end = [r for r in lines if "n" in r], [r for r in lines if "loaded" in r]
            words, letters = [], []
            for r in rows:
                a, b = said[r["n"]], plain(r["heard"])
                w = jiwer.process_words(a, b)
                words.append((w.substitutions + w.deletions + w.insertions, len(a.split())))
                # without the spaces: where Malayalam joins words is a matter of taste
                a, b = a.replace(" ", ""), b.replace(" ", "")
                c = jiwer.process_characters(a, b)
                letters.append((c.substitutions + c.deletions + c.insertions, len(a)))
            words, letters = np.array(words), np.array(letters)
            rate = lambda x: 100 * x[:, 0].sum() / x[:, 1].sum()
            again = [rate(words[chance.integers(0, len(words), len(words))]) for _ in range(1000)]
            low, high = np.percentile(again, [2.5, 97.5])
            speed = sum(r["seconds"] for r in rows) / sum(r["took"] for r in rows)
            errors = sum(1 for r in rows if r.get("error"))
            found.append((rate(words), f"{path.name.split('.')[1]:18} {len(rows):5}  {rate(words):5.1f}  ({low:4.1f} to {high:4.1f})"
                          f"{'':8}{rate(letters):5.1f} {speed:15.1f} " + (f"{end[0]['loaded']:8.2f} {end[0]['mb']:6}" if end else " unfinished")
                          + (f"  {errors} errors" if errors else "")))
        for _, line in sorted(found):
            print(line)


if __name__ == "__main__":
    what = sys.argv[2]
    if what == "prepare":
        prepare()
    elif what == "fetch":
        fetch()
    elif what == "run":
        run(sys.argv[3], sys.argv[4], *(int(n) for n in sys.argv[5:6]))
    elif what == "speed":
        speed(sys.argv[3:])
    elif what == "score":
        score()
