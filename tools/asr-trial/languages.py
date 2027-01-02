"""Every language of TinyASR, on FLEURS' first clips: `languages.py DATA fetch`, `languages.py DATA run [CODE…]`, `languages.py DATA score`.
DATA/packs holds the packs, DATA/models the voice detector (README.md). Parakeet is put beside it in the 25 languages it knows."""
import csv, io, json, os, subprocess, sys, tarfile, urllib.request
from concurrent.futures import ThreadPoolExecutor

DATA, what, only = sys.argv[1], sys.argv[2], sys.argv[3:]
sys.argv = ["compare.py", DATA, "none"]
import numpy as np

import compare

CLIPS = 25
AT = "https://huggingface.co/TelegramMessenger/TinyASR/resolve/688bb321efd4609a4ff1378647faba0a6ce4e48e/models/"
# our code: (FLEURS' folder, the pack, TinyASR's code); those FLEURS does not have (Albanian, Bashkir, Sinhala, Tatar, Turkmen, Nynorsk) are not here
TINY = {
    "en": ("en_us", "en-ru-uk", "en"), "ru": ("ru_ru", "en-ru-uk", "ru"), "uk": ("uk_ua", "en-ru-uk", "uk"),
    "es": ("es_419", "en-es-it-pt", "es"), "it": ("it_it", "en-es-it-pt", "it"), "pt": ("pt_br", "en-es-it-pt", "pt"),
    "fr": ("fr_fr", "fr-de", "fr"), "de": ("de_de", "fr-de", "de"), "pl": ("pl_pl", "pl-cs-sk", "pl"), "cs": ("cs_cz", "pl-cs-sk", "cs"),
    "sk": ("sk_sk", "pl-cs-sk", "sk"), "nl": ("nl_nl", "nl-sv-no-da-is-af", "nl"), "sv": ("sv_se", "nl-sv-no-da-is-af", "sv"),
    "no": ("nb_no", "nl-sv-no-da-is-af", "no-Bokmål"), "da": ("da_dk", "nl-sv-no-da-is-af", "da"), "is": ("is_is", "nl-sv-no-da-is-af", "is"),
    "af": ("af_za", "nl-sv-no-da-is-af", "af"), "ro": ("ro_ro", "ro-sq", "ro"), "hu": ("hu_hu", "hu-fi-et", "hu"), "fi": ("fi_fi", "hu-fi-et", "fi"),
    "et": ("et_ee", "hu-fi-et", "et"), "el": ("el_gr", "el", "el"), "bg": ("bg_bg", "bg-sr-hr-bs-sl-mk", "bg"), "sr": ("sr_rs", "bg-sr-hr-bs-sl-mk", "sr"),
    "hr": ("hr_hr", "bg-sr-hr-bs-sl-mk", "hr"), "bs": ("bs_ba", "bg-sr-hr-bs-sl-mk", "bs"), "sl": ("sl_si", "bg-sr-hr-bs-sl-mk", "sl"),
    "mk": ("mk_mk", "bg-sr-hr-bs-sl-mk", "mk"), "be": ("be_by", "be", "be"), "lt": ("lt_lt", "lt-lv", "lt"), "lv": ("lv_lv", "lt-lv", "lv"),
    "hi": ("hi_in", "hi-mr-ur", "hi"), "mr": ("mr_in", "hi-mr-ur", "mr"), "ur": ("ur_pk", "hi-mr-ur", "ur"), "bn": ("bn_in", "bn", "bn"),
    "gu": ("gu_in", "gu-bn-pa-si-or-as", "gu"), "pa": ("pa_in", "gu-bn-pa-si-or-as", "pa"), "or": ("or_in", "gu-bn-pa-si-or-as", "or"),
    "as": ("as_in", "gu-bn-pa-si-or-as", "as"), "ta": ("ta_in", "ta-te-kn-ml", "ta"), "te": ("te_in", "ta-te-kn-ml", "te"),
    "kn": ("kn_in", "ta-te-kn-ml", "kn"), "ml": ("ml_in", "ta-te-kn-ml", "ml"), "zh": ("cmn_hans_cn", "zh", "zh-Hans"), "ja": ("ja_jp", "ja", "ja"),
    "yue": ("yue_hant_hk", "yue", "yue"), "ko": ("ko_kr", "ko", "ko"), "ar": ("ar_eg", "ar", "ar"), "fa": ("fa_ir", "fa", "fa"), "am": ("am_et", "am", "am"),
    "ckb": ("ckb_iq", "ku", "ku-Sorani"), "he": ("he_il", "he", "he"), "id": ("id_id", "id-ms", "id"), "ms": ("ms_my", "id-ms", "ms"), "vi": ("vi_vn", "vi", "vi"),
    "th": ("th_th", "th-lo", "th"), "lo": ("lo_la", "th-lo", "lo"), "my": ("my_mm", "my", "my"), "km": ("km_kh", "en-km", "km"), "tr": ("tr_tr", "tr-az", "tr"),
    "az": ("az_az", "tr-az", "az"), "uz": ("uz_uz", "uz", "uz-Latn"), "kk": ("kk_kz", "kk-ky", "kk"), "ky": ("ky_kg", "kk-ky", "ky"), "tg": ("tg_tj", "tg", "tg"),
    "mn": ("mn_mn", "mn", "mn"), "ka": ("ka_ge", "ka-hy", "ka"), "hy": ("hy_am", "ka-hy", "hy"),
}
PARAKEET = "bg hr cs da nl en et fi fr de el hu it lv lt pl pt ro sk sl es sv ru uk".split()
NO_SPACES = "zh ja yue th lo my km".split()


def fetch(code):
    folder = os.path.join(DATA, "sets", "all-" + code)
    if os.path.exists(os.path.join(folder, "clips.jsonl")):
        return
    at = f"https://huggingface.co/datasets/google/fleurs/resolve/main/data/{TINY[code][0]}/"
    said = {r[1]: (r[0], r[2]) for r in csv.reader(io.TextIOWrapper(urllib.request.urlopen(at + "test.tsv"), "utf-8"), delimiter="\t", quoting=csv.QUOTE_NONE)}
    clips, heard = [], set()
    with urllib.request.urlopen(at + "audio/test.tar.gz") as r, tarfile.open(fileobj=r, mode="r|gz") as t:
        for m in t:  # a sentence once; the rest of the archive is not downloaded
            sentence, text = said.get(os.path.basename(m.name), (None, None))
            if sentence and sentence not in heard:
                heard.add(sentence)
                clips.append((compare.sound_of(t.extractfile(m).read()), text))
                if len(clips) == CLIPS:
                    break
    compare.keep("all-" + code, clips)


def run(code):
    _, pack, theirs = TINY[code]
    tiny = [str(compare.HERE / "target/release/tinyasr-hear"), f"{DATA}/packs/{pack}.tzf", f"{DATA}/models/silero_vad.onnx", "4"]
    for model, command in [("tinyasr", tiny)] + ([("parakeet", compare.command("parakeet"))] if code in PARAKEET else []):
        with subprocess.Popen(command, stdin=subprocess.PIPE, stdout=subprocess.PIPE) as p, open(f"{DATA}/out/all-{code}.{model}.jsonl", "w") as f:
            p.stdout.readline()
            for c in compare.clips_of("all-" + code):
                sound = np.load(f"{DATA}/sets/all-{code}/{c['n']}.npy")
                p.stdin.write(f"transcribe 1 {len(sound)} {theirs if model == 'tinyasr' else code}\n".encode() + sound.tobytes())
                p.stdin.flush()
                answer = json.loads(p.stdout.readline().decode(errors="replace"))
                f.write(json.dumps({"said": c["text"], "heard": answer.get("text", ""), "error": answer.get("error")}, ensure_ascii=False) + "\n")
            p.stdin.close()
    print(code, end=" ", flush=True)


def score():
    import jiwer

    def plain(text, code):
        if code == "uz":  # TinyASR writes the alphabet that is official from 2027-04, FLEURS the one before
            text = "".join(c for c in text.lower() if c not in "'ʻʼ‘’`")
            for new, old in zip("şçöğ", ("sh", "ch", "o", "g")):
                text = text.replace(new, old)
        text = compare.plain_ml(text)
        return " ".join(c for c in text if not c.isspace()) if code in NO_SPACES else text

    print("code   TinyASR   Parakeet   (words wrong in 100; letters for " + ", ".join(NO_SPACES) + ")")
    for code in TINY:
        rates = []
        for model in ("tinyasr", "parakeet"):
            path = f"{DATA}/out/all-{code}.{model}.jsonl"
            if os.path.exists(path):
                rows = [json.loads(line) for line in open(path)]
                odd = sum(r["heard"].endswith("'") for r in rows)
                rates.append(f"{100 * jiwer.wer([plain(r['said'], code) for r in rows], [plain(r['heard'], code) for r in rows]):6.1f}"
                             + (f" ({odd} end in ')" if odd else "") + (f" {sum(bool(r['error']) for r in rows)} errors" if any(r["error"] for r in rows) else ""))
        print(f"{code:5}", *rates, sep="  ")


codes = only or list(TINY)
if what == "fetch":
    os.makedirs(f"{DATA}/packs", exist_ok=True)
    import gzip
    for pack in sorted({TINY[c][1] for c in codes}):
        if not os.path.exists(f"{DATA}/packs/{pack}.tzf"):
            blob = urllib.request.urlopen(AT + pack + ".tzf.gz").read()
            open(f"{DATA}/packs/{pack}.tzf", "wb").write(gzip.decompress(blob))
    with ThreadPoolExecutor(3) as pool:
        for job in [pool.submit(fetch, c) for c in codes]:
            try:
                job.result()
            except Exception as e:
                print("FAILED", e, flush=True)
elif what == "run":
    for c in codes:
        if os.path.exists(f"{DATA}/sets/all-{c}/clips.jsonl"):
            run(c)
else:
    score()
