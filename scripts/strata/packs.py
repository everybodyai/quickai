#!/usr/bin/env python3
"""Writes QuickAI's configurations of Strata's models (C238 S3b) from Strata's own pins.

A Strata model is a pack of files: the model (a `.strata` file of Strata's, or the parts of a GGUF), the table of
per-layer embeddings, the picture reader and, for Strata's builds, the draft layer. Strata pins each file by its name,
size and SHA-256 in its Python (`strata_control/qwen4_family.py` and the files it reads, and for Qwen3.6-35B-A3B and
Ornith-1.5-35B-A3B, the families with an engine path of their own, `setup.py`'s OWN_PATH_FAMILIES); this tool reads those tables
from Strata's source at the release QuickAI tested, asks Hugging Face where each file is at a commit (a branch is
turned into the commit it points at now, so that a pack always names the same bytes), checks that the hub's size and
SHA-256 are Strata's, and writes one configuration for each pack into
`crates/quickai-runtime/manifests/profiles/strata/`, which the application embeds. A pin the hub does not confirm
stops it, and nothing is written.

  scripts/strata/packs.py --strata ~/src/Strata/terminal              write the configurations
  scripts/strata/packs.py --strata ~/src/Strata/terminal --check      say what would change, write nothing

`--strata` is the `terminal` folder of Strata's source at the tag QuickAI tested (`strata.toml`, `[acquire] tested`):
`git clone --branch v0.2.30 https://github.com/Niko1221/Strata`. Its Python is read, not run: only its tables are
imported (Strata's own `model_scan.build_sets()` reads them the same way).

What it asks of the network: huggingface.co's API, for the commit of a branch, the size and SHA-256 of each file, and
the licence of the original model. It sends no account and no address of a person, only
`User-Agent: quickai-strata-packs`.

Python 3.11 or newer, standard library only.
"""

import argparse
import json
import os
import re
import subprocess
import sys
import urllib.error
import urllib.parse
import urllib.request

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(os.path.dirname(HERE))
OUT = os.path.join(ROOT, "crates", "quickai-runtime", "manifests", "profiles", "strata")
ENGINE = os.path.join(ROOT, "crates", "quickai-runtime", "manifests", "engines", "strata.toml")
HUB = "https://huggingface.co"
UA = "quickai-strata-packs"

# the families written so far, in the order of the page (S3b starts with Qwen4-35B-A3B; Qwen3.6-35B-A3B and Ornith-1.5-35B-A3B,
# Strata's families with an engine path of their own, followed with S6)
FAMILIES = ["qwen4-35b-a3b", "qwen36", "ornith"]

# Strata's families with an engine path of their own (setup.py's OWN_PATH_FAMILIES): one GGUF and its picture reader, each
# size in a folder of its own. What a person calls each, and whose GGUF it is.
OWN_PATH = {"qwen36": ("Qwen3.6 35B A3B", "Unsloth"), "ornith": ("Ornith 1.5 35B A3B", "Ornith AI")}

# how a licence id of a model card is written for a person
LICENSES = {"apache-2.0": "Apache-2.0", "mit": "MIT"}


def fail(message):
    sys.exit(f"packs.py: {message}")


def tested_tag():
    """The release of Strata QuickAI was tested with: `[acquire] tested` of the engine's document."""
    text = open(ENGINE, encoding="utf-8").read()
    m = re.search(r'^tested\s*=\s*\{\s*tag\s*=\s*"([^"]+)"', text, re.M)
    if not m:
        fail(f"{ENGINE} names no tested release")
    return m.group(1)


def source_release(terminal):
    """The tag and commit of the Strata source being read, from git; the tag must be the tested one."""
    git = ["git", "-C", terminal]
    try:
        tag = subprocess.run(git + ["describe", "--tags", "--exact-match"], capture_output=True, text=True, check=True).stdout.strip()
        commit = subprocess.run(git + ["rev-parse", "HEAD"], capture_output=True, text=True, check=True).stdout.strip()
    except (OSError, subprocess.CalledProcessError):
        fail(f"{terminal} is not a git checkout of Strata at a tag: clone it with --branch {tested_tag()}")
    if tag != tested_tag():
        fail(f"{terminal} is Strata {tag}, and QuickAI was tested with {tested_tag()}: check out that tag, or change the pins first")
    return tag, commit


def strata_tables(terminal):
    """Strata's Qwen4 module, imported for its tables, and where its own files are hosted."""
    sys.path.insert(0, terminal)
    try:
        from strata_control import qwen4_family, qwen4_fit  # noqa: PLC0415 - Strata's own modules, found only once the path is known
    except ImportError as e:
        fail(f"{terminal} has no strata_control.qwen4_family ({e})")
    global FIT
    FIT = qwen4_fit
    sources = json.load(open(os.path.join(terminal, "data", "qwen4-sources.json"), encoding="utf-8"))
    if sources.get("released") is not True:
        fail("Strata's Qwen4 builds are not released at this tag (data/qwen4-sources.json)")
    bases = [s.get("base", "") for s in sources.get("sources", []) if s.get("kind") == "http"]
    m = next((re.match(rf"^{re.escape(HUB)}/([^/]+/[^/]+)/resolve/([^/]+)$", b) for b in bases if b.startswith(HUB)), None)
    if not m:
        fail(f"no source on {HUB} for Strata's Qwen4 builds: {bases}")
    return qwen4_family, m.group(1), m.group(2)


def own_path_tables():
    """setup.py's tables (its family list and pinned revisions), read as Strata's own scan of a person's files reads them
    (`model_scan._load_setup`: nothing of its install runs), and Strata's rule of the card for these families."""
    try:
        from strata_control import model_scan, own_path_fit  # noqa: PLC0415
    except ImportError as e:
        fail(f"Strata's source has no strata_control.model_scan or own_path_fit ({e})")
    os.environ.pop("HF_ENDPOINT", None)  # setup.py writes its download folders with it
    setup = model_scan._load_setup()  # noqa: SLF001 - Strata's own loader of its tables
    if setup is None:
        fail("Strata's setup.py could not be read for its tables")
    return setup, own_path_fit


def api(path, data=None):
    url = f"{HUB}/api/{path}"
    body = urllib.parse.urlencode(data, doseq=True).encode() if data else None
    request = urllib.request.Request(url, data=body, headers={"User-Agent": UA})
    try:
        with urllib.request.urlopen(request, timeout=60) as r:
            return json.load(r)
    except urllib.error.HTTPError as e:
        fail(f"{url}: {e.code} {e.reason}")
    except urllib.error.URLError as e:
        fail(f"{url}: {e.reason}")


_commits = {}


def commit_of(repo, revision):
    """The commit a branch points at now; a commit is itself."""
    if re.fullmatch(r"[0-9a-f]{40}", revision):
        return revision
    key = (repo, revision)
    if key not in _commits:
        _commits[key] = api(f"models/{repo}/revision/{urllib.parse.quote(revision, safe='')}")["sha"]
    return _commits[key]


_files = {}


def hub_files(repo, commit, paths):
    """path -> (size, sha256) of LFS files of a repository at a commit."""
    wanted = [p for p in paths if (repo, commit, p) not in _files]
    if wanted:
        for item in api(f"models/{repo}/paths-info/{commit}", {"paths": wanted, "expand": "true"}):
            lfs = item.get("lfs") or {}
            _files[(repo, commit, item["path"])] = (lfs.get("size"), lfs.get("oid"))
    return {p: _files.get((repo, commit, p)) for p in paths}


def licence_of(repo, revision):
    card = api(f"models/{repo}/revision/{revision}").get("cardData") or {}
    word = str(card.get("license") or "").lower()
    return LICENSES.get(word, word or "the model card's terms")


class File:
    def __init__(self, role, name, size, sha256, repo, revision, path, label, into=None):
        self.role, self.name, self.size, self.sha256 = role, name, size, sha256
        self.repo, self.revision, self.path, self.label = repo, revision, path, label
        self.into = into


def checked(files):
    """Each file as the hub has it at its commit: Strata's size and SHA-256, or the tool stops."""
    by_repo = {}
    for f in files:
        f.revision = commit_of(f.repo, f.revision)
        by_repo.setdefault((f.repo, f.revision), []).append(f)
    for (repo, commit), group in by_repo.items():
        found = hub_files(repo, commit, [f.path for f in group])
        for f in group:
            got = found.get(f.path)
            if not got or got[0] is None:
                fail(f"{repo} has no {f.path} at {commit}")
            if not f.size or not f.sha256:
                fail(f"Strata pins no size or SHA-256 for {f.name}")
            if (got[0], got[1]) != (f.size, f.sha256):
                fail(f"{f.name}: Strata pins {f.size} bytes, {f.sha256}; {repo}@{commit[:12]} has {got[0]} bytes, {got[1]}")
    return files


def gb(n):
    # as QuickAI says sizes (`profile::check`): units of 1024, written GB
    return f"{n / 1024**3:.1f} GB"


def toml_string(text):
    return json.dumps(text, ensure_ascii=False)


# What each build is for, in QuickAI's words (Strata's own sentences, BUILD_ABOUT, are kept in its source).
WORDS = {
    "Compact": "Strata's smallest build, for a graphics card of 12 to 16 GB, or a Mac or PC with limited memory",
    "Balanced": "Strata's middle build, for a graphics card of 24 GB",
    "Ultra": "Strata's build of the best quality, for a graphics card of 32 GB or more",
    "UD-Q4_K_XL": "Unsloth's UD-Q4_K_XL GGUF, supported by the community",
    "UD-IQ4_XS": "Unsloth's UD-IQ4_XS GGUF, supported by the community: faster, and fits a 24 GB card whole",
    "UD-IQ3_XXS": "Unsloth's UD-IQ3_XXS GGUF, supported by the community: the smallest of Unsloth's, for cards of 12 to 16 GB",
    "UD-Q5_K_XL": "Unsloth's UD-Q5_K_XL GGUF, supported by the community",
    "UD-Q6_K_XL": "Unsloth's UD-Q6_K_XL GGUF, supported by the community",
    "UD-Q8_K_XL": "Unsloth's UD-Q8_K_XL GGUF, supported by the community",
    "GSQ-RCO-IQ2_S": "ISTA-DASLab's GSQ-RCO IQ2_S GGUF, 2.75 bits a weight, supported by the community: the smallest, for 16 GB cards, with its own draft layer",
    "GSQ-RCO-IQ3_XXS": "ISTA-DASLab's GSQ-RCO IQ3_XXS GGUF, 3.25 bits a weight, supported by the community: the best of ISTA's small builds, with its own draft layer",
    "GSQ-RCO-IQ3_S": "ISTA-DASLab's GSQ-RCO IQ3_S GGUF, 3.50 bits a weight, supported by the community: the largest of ISTA's builds, for cards of 24 GB or more, with its own draft layer",
}


def maker_of(build):
    if build.startswith("UD-"):
        return "Unsloth"
    if build.startswith("GSQ-RCO-"):
        return "ISTA-DASLab"
    return "Strata"


def qwen4_packs(q4, strata_repo, strata_revision):
    """Every pack of Qwen4-35B-A3B Strata offers on any card: its three builds in Strata's format, then the GGUF builds."""
    family = q4.FAMILY
    packs = []
    for build in q4.BUILDS:
        def own(role, name, label):
            size, sha = q4.FILES[name]
            return File(role, name, size, sha, strata_repo, strata_revision, q4.REMOTE_NAMES.get(name, name), label)
        files = [
            own("main", q4.MODEL_FILES[build], f"Qwen4-35B-A3B {build}"),
            # Strata takes the table it finds; without a word it is the Q4 one, its first pin
            own("ple", q4.PLE_FILES[q4.PLE_KINDS[0]], "per-layer embeddings, Q4"),
            own("vision", q4.VISION_FILE, "picture reader"),
            own("mtp", q4.MTP_FILE, "draft layer"),
        ]
        packs.append((family, build, files, None))
    for build in q4.GGUF_BUILDS:
        # a build Strata offers on one kind of card only (GSQ-RCO-Q2_K_XL: Intel Arc) is left for later
        if q4.gsq_hidden(build):
            continue
        local = q4.gguf_files(build)
        remote = q4.gguf_remote(build)
        files = []
        for role, ours, label in (("shard1", "main", f"Qwen4-35B-A3B {build}, part 1"), ("shard2", "ple", "per-layer embeddings, part 2"),
                                  ("mmproj", "vision", "picture reader")):
            name, size, sha = local[role][:3]
            repo, revision = q4.gguf_source(build, role)
            files.append(File(ours, name, size, sha, repo, revision, remote[role], label))
        # the draft layer of an Unsloth build is built from Qwen's own tensors (decision D8, step S3c); ISTA's builds have theirs in the file
        built = None if q4.gguf_mtp_in_file(build) else f"{q4.MTP_REPO}@{q4.HF_REVISION}"
        packs.append((family, build, files, built))
    return packs


FIT = None  # Strata's strata_control.qwen4_fit, once imported


def fit_of(build):
    """(card GB, memory GB, context) by Strata's own rule (qwen4_fit) at its default context and cache format: the video
    memory that holds the build whole, and the computer's memory beside such a card (the per-layer table and the system's
    reserve, as Strata's advice counts it). GB of 1024^3 bytes, rounded up to a tenth."""
    import math  # noqa: PLC0415
    ctx = FIT.DEFAULT_CONTEXT
    if build in FIT.BUILD_BYTES:
        card = FIT.vram_need_gib(build, ctx, vision=False, mtp=True, kv="int8")
        memory = FIT.ple_gib("Q4") + FIT.OS_RESERVE_GIB
    else:
        card, memory, _mode = FIT.gguf_plan(1e9, 1e9, ctx=ctx, mtp=True, kv="int8", build=build)
    up = lambda gib: math.ceil(gib * 10 - 1e-9) / 10  # noqa: E731
    return up(card), up(memory), ctx


def slug(text):
    return re.sub(r"[^a-z0-9]+", "-", text.lower()).strip("-")


def document(family, build, files, built, licence, tag, commit):
    total = sum(f.size for f in files)
    maker = maker_of(build)
    pretty = family.replace("qwen4-35b-a3b", "Qwen4 35B A3B")
    name = f"{pretty} {build}" + ("" if maker == "Strata" else f" ({maker})")
    note = (f"Qwen4-35B-A3B, {WORDS[build]}. {gb(total)} of files from Hugging Face, each checked against the SHA-256 Strata pins; "
            "Strata prepares them after the download.")
    if built:
        note += " Its draft layer is built from 31 tensors of Qwen's own model, fetched by QuickAI."
    note += f" Licence: {licence}."
    return render(family, family, build, files, name, note, fit_of(build), tag, commit)


def render(family, folder_family, build, files, name, note, fit, tag, commit):
    """The configuration of a pack: `family` is the word Strata's setup takes (`--family`), `folder_family` the one its
    id is made of."""
    total = sum(f.size for f in files)
    lines = [
        f"# Generated by scripts/strata/packs.py from Strata {tag} ({commit[:12]}): do not edit by hand.",
        f"# Strata's pack {build} of {family}: {len(files)} files, {gb(total)}.",
        "schema = 1",
        'kind = "profile"',
        f'id = "strata-{slug(folder_family)}-{slug(build)}"',
        f"name = {toml_string(name)}",
        'engine = "strata"',
        "",
        "[meta]",
        f"note = {toml_string(note)}",
        "fit = {{ card_gb = {}, memory_gb = {}, context = {} }}".format(*fit),
    ]
    for f in files:
        lines += [
            "",
            "[[model]]",
            f'role = "{f.role}"',
            f"name = {toml_string(f.label)}",
            f"file = {toml_string(f.name)}",
            f'from = "huggingface:{f.repo}"',
        ]
        if f.path != f.name:
            lines.append(f"path = {toml_string(f.path)}")
        lines += [
            f'revision = "{f.revision}"',
            f'into = "{f.into or family}"',
            f"size = {f.size}",
            f'sha256 = "{f.sha256}"',
        ]
    lines += ["", "[values.strata]", f'family = "{family}"', f'pack = "{build}"', ""]
    return f"strata-{slug(folder_family)}-{slug(build)}.toml", "\n".join(lines)


def repo_at(url):
    """(repository, revision) of a download folder of Strata's (`hf(repo)`: the endpoint, the repository, its pinned revision)."""
    m = re.search(r"/([^/]+/[^/]+)/resolve/([^/]+)/?$", url or "")
    if not m:
        fail(f"no repository in {url!r}")
    return m.group(1), m.group(2)


def own_path_packs(setup, fit):
    """Every size of Strata's families with an engine path of their own (Qwen3.6-35B-A3B, Ornith-1.5-35B-A3B): the GGUF
    and its picture reader, both in the size's own folder (`<tag><size>`), where Strata's setup looks for them; another
    size's picture reader is linked there by Strata, not fetched again."""
    import math  # noqa: PLC0415
    up = lambda gib: math.ceil(gib * 10 - 1e-9) / 10  # noqa: E731
    out = []
    for key, (pretty, maker) in OWN_PATH.items():
        fam = (getattr(setup, "OWN_PATH_FAMILIES", None) or {}).get(key)
        if not fam:
            fail(f"Strata has no family {key} at this tag")
        table = fam["sha256"]
        repo, revision = repo_at(fam["hf"])
        mrepo, mrevision = repo_at(fam["mmproj_hf"])
        licence = licence_of(repo, revision)
        if licence == "the model card's terms" and fam.get("license"):
            licence = fam["license"].split(":")[0]
        for size_word, about in fam["models"].items():
            main = fam["file"].format(q=size_word)
            if main not in table or fam["mmproj"] not in table:
                fail(f"Strata pins no size or SHA-256 for {main} or {fam['mmproj']}")
            folder = fam["tag"] + size_word
            files = [
                File("main", main, *table[main], repo, revision, main, f"{fam['title']} {size_word}", into=folder),
                File("vision", fam["mmproj"], *table[fam["mmproj"]], mrepo, mrevision, fam["mmproj"], "picture reader", into=folder),
            ]
            inputs = fit.inputs(fam["name"], size_word)
            if inputs is None:
                fail(f"Strata has no measure of the card for {fam['name']} {size_word}")
            ctx = fit.DEFAULT_CONTEXT
            card = up(fit.need_gib(inputs, ctx))
            memory = up(float(about["ram_gb"]))
            files = checked(files)
            total = sum(f.size for f in files)
            name = f"{pretty} {size_word} ({maker})"
            note = (f"{fam['title']}, {maker}'s {size_word} GGUF: {about['about']}. For an NVIDIA or AMD graphics card (Strata's engine "
                    "for Intel Arc does not run it): the parts used most on the card and the rest in the computer's memory, with a "
                    f"context of up to 256K. {gb(total)} of files from Hugging Face, each checked against the SHA-256 Strata pins; "
                    f"Strata prepares them after the download. Licence: {licence}.")
            out.append(render(key, fam["name"], size_word, files, name, note, (card, memory, ctx), *TAG_COMMIT))
    return out


TAG_COMMIT = ("", "")  # the release being read, once known


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("--strata", required=True, help="the `terminal` folder of Strata's source at the tested tag")
    ap.add_argument("--out", default=OUT)
    ap.add_argument("--check", action="store_true", help="say what would change, and write nothing")
    args = ap.parse_args()
    terminal = os.path.abspath(os.path.expanduser(args.strata))
    tag, commit = source_release(terminal)
    q4, strata_repo, strata_revision = strata_tables(terminal)
    if q4.FAMILY not in FAMILIES:
        fail(f"Strata's Qwen4 family is now called {q4.FAMILY}")
    licence = licence_of(q4.MTP_REPO, q4.HF_REVISION)
    written = {}
    for family, build, files, built in qwen4_packs(q4, strata_repo, strata_revision):
        name, text = document(family, build, checked(files), built, licence, tag, commit)
        written[name] = text
    global TAG_COMMIT
    TAG_COMMIT = (tag, commit)
    setup, own_fit = own_path_tables()
    for name, text in own_path_packs(setup, own_fit):
        written[name] = text
    os.makedirs(args.out, exist_ok=True)
    old = {n for n in os.listdir(args.out) if n.endswith(".toml")}
    changed = [n for n, t in written.items() if not os.path.isfile(os.path.join(args.out, n)) or open(os.path.join(args.out, n), encoding="utf-8").read() != t]
    gone = sorted(old - set(written))
    if args.check:
        for n in sorted(changed):
            print(f"would write {n}")
        for n in gone:
            print(f"would remove {n}")
        if not changed and not gone:
            print(f"the {len(written)} packs are as Strata {tag} gives them")
        sys.exit(1 if changed or gone else 0)
    for n in changed:
        with open(os.path.join(args.out, n), "w", encoding="utf-8") as f:
            f.write(written[n])
    for n in gone:
        os.remove(os.path.join(args.out, n))
    print(f"{len(written)} packs in {os.path.relpath(args.out, ROOT)}: {len(changed)} written, {len(gone)} removed")


if __name__ == "__main__":
    main()
