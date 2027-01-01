"""TinyASR or Parakeet, in the languages both know and where it was not clear which is better: `better.py DATA run CODE…`, `better.py DATA score`.
100 clips of FLEURS (a sentence once) and 100 of Common Voice 17 (fixie-ai/common_voice_17_0, its test files), fetched and written down without being
kept. The score is the share of the words wrong, and how sure the difference is (the clips drawn again 2000 times)."""
import csv, gzip, io, json, os, random, subprocess, sys, tarfile, urllib.request

DATA, what, codes = sys.argv[1], sys.argv[2], sys.argv[3:]
sys.argv = ["languages.py", DATA, "none"]
import numpy as np

import compare
AT = "https://huggingface.co/TelegramMessenger/TinyASR/resolve/688bb321efd4609a4ff1378647faba0a6ce4e48e/models/"
FLEURS = dict(pl="pl_pl", cs="cs_cz", sk="sk_sk", sv="sv_se", da="da_dk", ro="ro_ro", hu="hu_hu", fi="fi_fi", et="et_ee", el="el_gr", bg="bg_bg", hr="hr_hr",
              sl="sl_si", lt="lt_lt", lv="lv_lv")
PACK = dict(pl="pl-cs-sk", cs="pl-cs-sk", sk="pl-cs-sk", sv="nl-sv-no-da-is-af", da="nl-sv-no-da-is-af", ro="ro-sq", hu="hu-fi-et", fi="hu-fi-et", et="hu-fi-et",
            el="el", bg="bg-sr-hr-bs-sl-mk", hr="bg-sr-hr-bs-sl-mk", sl="bg-sr-hr-bs-sl-mk", lt="lt-lv", lv="lt-lv")
CLIPS = 100


def get(url):
    return urllib.request.urlopen(url, timeout=120)


def fleurs(code):
    at = f"https://huggingface.co/datasets/google/fleurs/resolve/main/data/{FLEURS[code]}/"
    said = {r[1]: (r[0], r[2]) for r in csv.reader(io.TextIOWrapper(get(at + "test.tsv"), "utf-8"), delimiter="\t", quoting=csv.QUOTE_NONE)}
    heard = set()
    with get(at + "audio/test.tar.gz") as r, tarfile.open(fileobj=r, mode="r|gz") as t:
        for m in t:
            sentence, text = said.get(os.path.basename(m.name), (None, None))
            if sentence and sentence not in heard:
                heard.add(sentence)
                yield compare.sound_of(t.extractfile(m).read()), text
                if len(heard) == CLIPS:
                    return


def common_voice(code):
    import pyarrow.parquet as pq
    repo, lang = "fixie-ai/common_voice_17_0", "sv-SE" if code == "sv" else code
    # (Croatian is not there, and has FLEURS alone)
    files = [f["rfilename"] for f in json.load(get(f"https://huggingface.co/api/datasets/{repo}"))["siblings"] if f["rfilename"].startswith(f"{lang}/test/")]
    if not files:
        return
    chance = random.Random(7)
    for name in (files[0], files[len(files) // 2]):  # (two parts of the files, so as not to have a few speakers alone)
        rows = pq.read_table(io.BytesIO(get(f"https://huggingface.co/datasets/{repo}/resolve/main/{name}").read()), columns=["audio", "sentence"]).to_pylist()
        for r in chance.sample(rows, min(CLIPS // 2, len(rows))):
            yield compare.sound_of(r["audio"]["bytes"]), r["sentence"]


def fetched(clips, code):
    """All of them before the first is written down: a connection read that slowly is cut."""
    for again in range(4):
        try:
            return list(clips(code))
        except Exception as e:
            print(code, clips.__name__, e, file=sys.stderr, flush=True)
    sys.exit(f"{code}: no clips")


def run(code):
    pack = f"{DATA}/{code}.tzf"  # (each run its own, and gone after it)
    with open(pack, "wb") as f:
        f.write(gzip.decompress(get(f"{AT}{PACK[code]}.tzf.gz").read()))
    tiny = [str(compare.HERE / "target/release/tinyasr-hear"), pack, f"{DATA}/models/silero_vad.onnx", compare.THREADS]
    both = {m: subprocess.Popen(c, stdin=subprocess.PIPE, stdout=subprocess.PIPE) for m, c in (("tinyasr", tiny), ("parakeet", compare.command("parakeet")))}
    for p in both.values():
        p.stdout.readline()
    for name, clips in (("fleurs", fleurs), ("cv", common_voice)):
        with open(f"{DATA}/out/better-{code}-{name}.jsonl", "w") as f:
            for sound, text in fetched(clips, code):
                row = {"said": text}
                for model, p in both.items():
                    p.stdin.write(f"transcribe 1 {len(sound)} {code}\n".encode() + sound.astype("float32").tobytes())
                    p.stdin.flush()
                    row[model] = json.loads(p.stdout.readline().decode(errors="replace")).get("text", "")
                f.write(json.dumps(row, ensure_ascii=False) + "\n")
                f.flush()
    for p in both.values():
        p.stdin.close()
        p.wait()
    os.remove(pack)
    print(code, end=" ", flush=True)


def score():
    import jiwer
    draw = np.random.default_rng(7)
    print("code  clips | FLEURS: TinyASR Parakeet | Common Voice: TinyASR Parakeet | both: TinyASR Parakeet | TinyASR better, of 100 draws")
    for code in FLEURS:
        parts = []
        for name in ("fleurs", "cv"):
            path = f"{DATA}/out/better-{code}-{name}.jsonl"
            counts = []
            for line in open(path) if os.path.exists(path) else ():
                r = json.loads(line)
                said = compare.plain_ml(r["said"])
                if said:
                    wrong = []
                    for m in ("tinyasr", "parakeet"):
                        o = jiwer.process_words(said, compare.plain_ml(r[m]))
                        wrong.append(o.substitutions + o.deletions + o.insertions)
                    counts.append((len(said.split()), *wrong))
            if counts:  # (Common Voice has no Croatian)
                parts.append(np.array(counts, float))
        rate = lambda a: (100 * a[:, 1].sum() / a[:, 0].sum(), 100 * a[:, 2].sum() / a[:, 0].sum())
        # the two sources count the same, however long their sentences are
        mean = lambda ps: np.mean([rate(a) for a in ps], axis=0)
        wins = sum((lambda m: m[0] < m[1])(mean([a[draw.integers(0, len(a), len(a))] for a in parts])) for _ in range(2000)) / 20
        each = " | ".join("%5.1f %5.1f" % tuple(rate(a)) for a in parts)
        print(f"{code}  {'+'.join(str(len(a)) for a in parts):8}| {each:28}| %5.1f %5.1f | {wins:5.1f}" % tuple(mean(parts)))


if what == "run":
    for c in codes:
        run(c)
else:
    score()
