#!/usr/bin/env python3
"""Writes QuickAI's configurations of Strata's models (C238 S3b) from Strata's own pins.

A Strata model is a pack of files: the model (a `.strata` file of Strata's, or the parts of a GGUF), the table of
per-layer embeddings, the picture reader and, for Strata's builds, the draft layer. Strata pins each file by its name,
size and SHA-256 in its Python (`strata_control/qwen4_family.py` and the files it reads; `strata_control/inkling_family.py`;
`strata_control/hy4_family.py` and `hy4_gguf.py`; for Qwen3.6-35B-A3B and Ornith-1.5-35B-A3B, the families with an engine
path of their own, `setup.py`'s OWN_PATH_FAMILIES;
for Qwen3.8-Flash-Next in the builds of every maker Strata lists, `setup.py`'s FAMILIES and MODELS); this tool reads those tables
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

# the families written so far (S3b starts with Qwen4-35B-A3B; Qwen3.6-35B-A3B and Ornith-1.5-35B-A3B, Strata's families
# with an engine path of their own, followed with S6; then the ones Strata's users run most: Inkling-2-Mini,
# Qwen3.8-Flash-Next, for which Strata's setup has a family for each maker's builds, and Hy4-Flash)
FAMILIES = ["qwen4-35b-a3b", "qwen36", "ornith", "inkling-2-mini", "qwen", "coder", "swift", "unsloth", "gyro", "nvfp4", "hy4-flash"]

# Strata's families with an engine path of their own (setup.py's OWN_PATH_FAMILIES): one GGUF and its picture reader, each
# size in a folder of its own. What a person calls each, and whose GGUF it is.
OWN_PATH = {"qwen36": ("Qwen3.6 35B A3B", "Unsloth"), "ornith": ("Ornith 1.5 35B A3B", "Ornith AI")}

# Strata's families of Qwen3.8-Flash-Next: what a person calls the model of each and whose builds they are. The licence is
# the original model's (`FLASH_REPO`): a maker's own tag on its repository does not change what the model is given under.
FLASH = {
    "qwen": ("Qwen3.8 Flash Next", "ISTA-DASLab"),
    "coder": ("Qwen3.8 Flash Next Coder", "ISTA-DASLab"),
    "unsloth": ("Qwen3.8 Flash Next", "Unsloth"),
    "gyro": ("Qwen3.8 Flash Next", "agentionai"),
    "nvfp4": ("Qwen3.8 Flash Next", "Maximilian228"),
    "swift": ("Swift 1.5", "UkisAI"),
}
FLASH_REPO = "Qwen/Qwen3.8-Flash-Next"

# sizes of those left out: NVIDIA's checkpoint that Strata turns into a pack on the computer itself (102 GB, then 110 GB more
# of the drive and most of an hour), and the second file of a size the list already has
FLASH_LEFT_OUT = {"NVFP4-QAD", "UD-IQ4_XS-v31"}

# what Strata's setup fetches and QuickAI's service passes on while the files are prepared: the draft layer's tensors, from the
# original checkpoint (`strata_control.discovery.MTP_FETCH_GB`)
FLASH_DRAFT = "Strata fetches about 5 GB more for the draft layer while it prepares them"

# the longest context a family takes, where Strata does not cap a longer one by itself
LONGEST = {"qwen36": 262144, "ornith": 262144, "flash": 524288, "hy4-flash": 131072}

# how a licence id of a model card is written for a person
LICENSES = {
    "apache-2.0": "Apache-2.0",
    "mit": "MIT",
    "qwen-community-1.0": "Qwen Community License 1.0",
    "swift-open-license-1.0": "Swift Open License 1.0",
    "nvidia-open-model-license": "NVIDIA Open Model License",
    "tencent-hy-license": "Tencent Hy License 1.0",
}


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
    if word == "other":  # a licence of its own: the card names it beside
        word = str(card.get("license_name") or "").lower()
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


def render(family, folder_family, build, files, name, note, fit, tag, commit, longest=None):
    """The configuration of a pack: `family` is the word Strata's setup takes (`--family`), `folder_family` the one its
    id is made of, `longest` the longest context it takes where Strata leaves that to whoever runs its setup. A file whose
    `into` is empty goes in the models folder itself."""
    if len(note) > 1000:  # `profile::read_meta` keeps that many
        fail(f"the note of {name} has {len(note)} characters, and a configuration keeps 1000")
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
            *([] if f.into == "" else [f'into = "{f.into or family}"']),
            f"size = {f.size}",
            f'sha256 = "{f.sha256}"',
        ]
    lines += ["", "[values.strata]", f'family = "{family}"', f'pack = "{build}"', *([f"longest = {longest}"] if longest else []), ""]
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
            out.append(render(key, fam["name"], size_word, files, name, note, (card, memory, ctx), *TAG_COMMIT, longest=LONGEST[key]))
    return out


# What each build of Inkling-2-Mini is for, in QuickAI's words (Strata's, BUILD_ABOUT, are kept in its source).
INKLING_WORDS = {
    "SQ-20": "Strata's build of the best quality, for a graphics card of 24 GB",
    "SQ-15": "Strata's middle build, for a graphics card of 16 GB, or 12 GB with part of it in the computer's memory",
    "SQ-10": "Strata's smallest build, for a graphics card of 12 GB, or a smaller one with part of it in the computer's memory",
    "GSQ-RCO-IQ3_S": "ISTA-DASLab's GSQ-RCO IQ3_S GGUF, 3.5 bits a weight, for a graphics card of 16 GB",
    "UD-Q4_K_XL": "Unsloth's UD-Q4_K_XL GGUF, with basic support in Strata, for a graphics card of 24 GB",
}


def inkling_packs():
    """Every build of Inkling-2-Mini Strata offers: the model, the picture reader and the drafter, all in the family's
    folder. The tokenizer of Strata's builds is fetched from Strata's repository while the files are prepared."""
    try:
        from strata_control import inkling_family as ink, inkling_fit  # noqa: PLC0415
    except ImportError as e:
        fail(f"Strata's source has no strata_control.inkling_family or inkling_fit ({e})")
    engine = open(ENGINE, encoding="utf-8").read()
    if f"/{ink.STRATA_REPO}/resolve/{ink.STRATA_PACK_COMMIT}" not in engine:
        fail(f"{ENGINE}: STRATA_INKLING_SOURCE is not the commit Strata pins ({ink.STRATA_PACK_COMMIT})")
    if ink.DFLASH2_OWN_COPY != "mix" or not ink.DFLASH2_Q_URL:
        fail("Strata no longer fetches its own copy of Inkling-2-Mini's drafter first")
    licence = licence_of("thinkingmachines/Inkling-2-Mini", "main")
    where = {ink.GSQ_IQ3S_FILE: (ink.GSQ_REPO, ink.GSQ_COMMIT), ink.UNSLOTH_OFFERED_FILE: (ink.UNSLOTH_REPO, ink.UNSLOTH_COMMIT)}
    out = []
    for build in inkling_fit.ORDER:
        if build not in INKLING_WORDS:
            fail(f"no words for Inkling-2-Mini's build {build}")
        main_file = ink.build_file(build)
        files = [File("main", main_file, ink.size_of(main_file), ink.sha256_of(main_file), *where.get(main_file, (ink.STRATA_REPO, ink.STRATA_PACK_COMMIT)),
                      main_file, f"Inkling-2-Mini {build}"),
                 File("vision", ink.VISION_FILE, ink.size_of(ink.VISION_FILE), ink.sha256_of(ink.VISION_FILE), ink.STRATA_REPO, ink.STRATA_PACK_COMMIT,
                      ink.VISION_FILE, "picture reader"),
                 File("mtp", ink.DFLASH2_FILE, *ink.DFLASH2_Q_PIN, ink.DFLASH2_REPO, ink.DFLASH2_OWN_COMMIT, ink.DFLASH2_Q_FILE, "draft layer, DFlash 2")]
        files = checked(files)
        # the smallest card, in tenths of a GB, that holds the build whole by Strata's own placement at its default context
        ctx = inkling_fit.DEFAULT_CONTEXT
        card = next((t / 10 for t in range(40, 1000)
                     if inkling_fit.mode(inkling_fit.place(build, t / 10, 1024.0, False, ctx, False, backend="cuda")) == "full_vram"), None)
        if card is None:
            fail(f"no card holds Inkling-2-Mini {build} whole by Strata's rule")
        # beside such a card: what Strata keeps for the system, and the conversation's cache, which goes to the memory first
        placed = inkling_fit.place(build, card, 1024.0, False, ctx, False, backend="cuda")
        memory = round((inkling_fit.OS_RESERVE_GB + placed["host_kv_gb"]) / inkling_fit.GIB_TO_GB + 0.05, 1)
        maker = maker_of(build)
        name = f"Inkling 2 Mini {build}" + ("" if maker == "Strata" else f" ({maker})")
        note = (f"Inkling-2-Mini of Thinking Machines, {INKLING_WORDS[build]}. {gb(sum(f.size for f in files))} of files from Hugging Face, each checked "
                f"against the SHA-256 Strata pins; Strata prepares them after the download, with an engine of its own for this model. Licence: {licence}.")
        out.append(render(ink.FAMILY, ink.FAMILY, build, files, name, note, (card, memory, ctx), *TAG_COMMIT))
    return out


# What each build of Hy4-Flash is for, in QuickAI's words.
HY4_WORDS = {
    "SQ-64": "Strata's smallest build, for a computer with 64 GB of memory and a graphics card of 8 GB or more",
    "SQ-96": "Strata's middle build, for a computer with 96 GB of memory",
    "SQ-128": "Strata's build closest to the full model, for a computer with 128 GB of memory",
    "Q4_K_M_MTP_Q8_0": "AngelSlim's Q4_K_M GGUF with its draft layer, for an NVIDIA card of 16 GB or more and 128 GB of memory",
    "Q4_K_M_MTP_Q8_0_Prune25": "AngelSlim's Q4_K_M GGUF without a quarter of the experts, with its draft layer, for an NVIDIA card of 16 GB or more and 96 GB of memory",
}


def hy4_packs():
    """Every build of Hy4-Flash Strata offers, in the family's folder: one of Strata's with the table of word groups and the
    picture reader its builds share, or one of AngelSlim's GGUF builds (two parts) with its picture reader."""
    try:
        from strata_control import hy4_family as hy4, hy4_fit, hy4_gguf  # noqa: PLC0415
    except ImportError as e:
        fail(f"Strata's source has no strata_control.hy4_family, hy4_fit or hy4_gguf ({e})")
    import math  # noqa: PLC0415
    sources = hy4.sources(env={})
    if len(sources) != 1 or sources[0]["kind"] != "http":
        fail(f"Strata downloads its builds of Hy4-Flash from other places now: {sources}")
    repo, branch = repo_at(sources[0]["base"])
    engine = open(ENGINE, encoding="utf-8").read()
    if f"/{repo}/resolve/{branch}" not in engine:
        fail(f"{ENGINE}: STRATA_HY4_SOURCE is not the place Strata downloads from ({repo}, {branch})")
    licence = licence_of("tencent/Hy4-flash", "main")
    out = []
    for build in [*reversed(hy4_fit.ORDER), *hy4_gguf.ORDER]:
        if build not in HY4_WORDS:
            fail(f"no words for Hy4-Flash's build {build}")
        ctx = hy4_fit.DEFAULT_CONTEXT
        if hy4_gguf.is_build(build):
            names, more = hy4_gguf.files_of(build), " Strata writes about 40 GB more on the drive when it prepares them."
            files = [File("vision" if n == hy4_gguf.VISION_FILE else "main" if i == 0 else "part", n, hy4_gguf.size_of(n), hy4_gguf.sha256_of(n),
                          hy4_gguf.REPO, hy4_gguf.REVISION, n, "picture reader" if n == hy4_gguf.VISION_FILE else f"Hy4-Flash {build}, part {i + 1} of {len(names) - 1}")
                     for i, n in enumerate(names)]
            # the maker's measure: the experts whole in the memory, beside a card of 16 GB
            card, memory = 16.0, math.ceil(hy4_gguf.ram_need_gb(build) * 1e10 / 2**30) / 10
            maker = " (AngelSlim)"
        else:
            labels = {hy4.build_file(build): ("main", f"Hy4-Flash {build}"), hy4.ENGRAM_FILE: ("engram", "table of word groups"), hy4.VISION_FILE: ("vision", "picture reader")}
            files = [File(labels[n][0], n, hy4.size_of(n), hy4.sha256_of(n), repo, branch, n, labels[n][1]) for n in hy4.files_of(build)]
            # the smallest card, in tenths of a GB, that holds every expert by Strata's own placement; beside it the memory keeps the
            # system, the cache of the table of word groups and the picture reader
            card = next((t / 10 for t in range(80, 2000) if hy4_fit.place(build, t / 10, 1024.0, False, ctx, True)["vram_gb"] >= round(hy4_fit.BUILDS[build]["bodies_gb"], 2)), None)
            if card is None:
                fail(f"no card holds Hy4-Flash {build} whole by Strata's rule")
            memory = math.ceil((hy4_fit.OS_RESERVE_GB + hy4_fit.HOT_ENGRAM_GB + hy4_fit.VISION_GB) / hy4_fit.GIB_TO_GB * 10) / 10
            maker, more = "", ""
        files = checked(files)
        note = (f"Hy4-Flash of Tencent, {HY4_WORDS[build]}. A very large model: the parts used most are on the graphics card, the rest in the computer's memory, "
                f"and its table of word groups is read from the drive, which should be an SSD. {gb(sum(f.size for f in files))} of files from Hugging Face, each checked "
                f"against the SHA-256 Strata pins.{more} Licence: {licence}.")
        out.append(render(hy4.FAMILY, hy4.FAMILY, build, files, f"Hy4 Flash {build}{maker}", note, (card, memory, ctx), *TAG_COMMIT, longest=LONGEST[hy4.FAMILY]))
    return out


# What each size of Qwen3.8-Flash-Next is, in QuickAI's words.
FLASH_WORDS = {
    "Q2_0": "2 bits a weight: the fastest, and Strata's first recommendation",
    "IQ2_XS": "2 bits a weight, a little better and nearly as fast",
    "IQ3_XXS": "3 bits a weight: better answers, slower",
    "IQ3_S": "3.5 bits a weight: the best of these sizes, and the slowest",
    "IQ1_M": "half of the model's experts, chosen for writing code and using tools: for a computer with 32 GB of memory, and weaker at anything else",
    "UD-IQ1_M": "under 2 bits a weight: the smallest of Unsloth's",
    "UD-Q2_0": "2 bits a weight",
    "UD-IQ2_XS": "2 bits a weight",
    "UD-Q2_K_XL": "2 bits a weight, some parts 3",
    "UD-IQ3_XXS": "3 bits a weight",
    "UD-Q3_K_XL": "3 bits a weight, some parts 4",
    "UD-IQ4_XS": "about 4 bits a weight",
    "UD-Q4_K_XL": "4 bits a weight",
    "UD-Q5_K_XL": "5 bits a weight",
    "UD-Q6_K_XL": "6 bits a weight",
    "Q8_0": "8 bits a weight, the closest to the full model: for a computer with 128 GB of memory or more",
    "Gyro-S": "the smallest in memory of all, with simpler answers and a slower pace than Q2_0",
    "Gyro-M": "about the answers of IQ3_XXS in less memory, slower than Q2_0",
    "NVFP4": "NVIDIA's 4-bit format, converted by the makers of Strata's NVFP4 packs: for NVIDIA cards only",
    "NVFP4-NVIDIA": "NVIDIA's own 4-bit checkpoint, converted for Strata: for NVIDIA cards only",
}


def flash_files(setup, key, fam, size, entry):
    """The files of one size: its parts in the folder Strata keeps it in (`<tag><size>`), or a ready-made pack as its
    repository lays it out (`<owner>--<name>`); then the picture reader, in the models folder itself, where all the sizes
    share it."""
    files = []
    if fam.get("ready"):
        repo, table = entry["repo"], setup.NVFP4_REPOS[entry["repo"]]
        for path, (role, nbytes, sha) in table["files"].items():
            if nbytes < 100 << 20:
                continue  # the index and the tokenizer, some 10 MB: fetched by Strata's setup through QuickAI's service
            folder, _, name = path.rpartition("/")
            files.append(File("main" if name == "experts.bin" else role, name, nbytes, sha, repo, table["revision"], path,
                              f"{fam['title'].split(' (')[0]} {size}, {name.rsplit('.', 1)[0]}", into="/".join(filter(None, [repo.replace("/", "--"), folder]))))
        files.sort(key=lambda f: f.role != "main")
    else:
        shards = setup.model_shards(fam, size)
        for i in range(1, shards + 1):
            name = setup.model_file(fam, size, i)
            url = setup.model_hf(fam, size) + name
            m = setup.HF_FILE.match(url)
            pin = setup.file_pin(url)
            if not m or not pin:
                fail(f"Strata pins no size or SHA-256 for {name}")
            label = f"{FLASH[key][0].replace('Qwen3.8 Flash Next', 'Qwen3.8-Flash-Next')} {size}" + (f", part {i} of {shards}" if shards > 1 else "")
            files.append(File("main" if i == 1 else "part", name, *pin, m["repo"], m["rev"], m["path"], label, into=fam["tag"] + size))
    url = fam["mmproj_hf"] + fam["mmproj"]
    m, pin = setup.HF_FILE.match(url), setup.file_pin(url)
    if not m or not pin:
        fail(f"Strata pins no size or SHA-256 for {fam['mmproj']}")
    files.append(File("vision", fam["mmproj"], *pin, m["repo"], m["rev"], m["path"], "picture reader", into=""))
    return files


def mirrored(setup):
    """The document names every repository Strata takes from ModelScope when a person chooses it (`ms_file`)."""
    engine = open(ENGINE, encoding="utf-8").read()
    listed = engine.partition("[[models.mirror]]")[2].partition("field =")[0]
    missing = [repo for repo in setup.HF_REVISIONS if f'"{repo}"' not in listed]
    if missing:
        fail(f"{ENGINE}: the mirror `modelscope` does not name {', '.join(missing)}")


def flash_packs(setup):
    """Qwen3.8-Flash-Next in the sizes of every maker Strata lists."""
    import math  # noqa: PLC0415
    up = lambda gib: math.ceil(gib * 10 - 1e-9) / 10  # noqa: E731
    original = licence_of(FLASH_REPO, "main")
    out = []
    for key, (pretty, maker) in FLASH.items():
        fam = setup.FAMILIES.get(key)
        if not fam:
            fail(f"Strata has no family {key} at this tag")
        sizes = [m for m in setup.MODELS if key in setup.MODELS[m].get("families", ("qwen", "swift")) and m not in FLASH_LEFT_OUT]
        if not sizes:
            fail(f"Strata lists no size of {key}")
        for size in sizes:
            entry = setup.MODELS[size]
            if size not in FLASH_WORDS:
                fail(f"no words for {key} {size}")
            files = checked(flash_files(setup, key, fam, size, entry))
            # Strata's measure (`low_ram_gpu_gb`, `low_ram_resident`): a card holds the experts beside about 5 GB of the rest, the draft
            # layer and what a context above 32K adds; the memory holds the others beside what it keeps for the system, which is more
            # for the sizes it runs with a budget of the memory
            ctx = 131072
            card = entry["arena_gb"] * 1e9 / 2**30 + 5 + setup.MTP_VRAM_GB + (ctx - 32768) * 13 * setup.KV_CELL_BYTES.get("int8", 1056) / 2**30
            memory = setup.UNSLOTH_BUDGET_LEFT_GB if entry.get("budget") or fam.get("ready") else setup.LOW_RAM_HEADROOM_GB
            licence = original
            if key == "swift":
                licence = licence_of(repo_at(fam["hf"])[0], repo_at(fam["hf"])[1])
            elif fam.get("ready"):
                own = licence_of(entry["repo"], setup.NVFP4_REPOS[entry["repo"]]["revision"])
                licence = original if own == original else f"{own}, {original}"
            about = "UkisAI's version of Qwen3.8-Flash-Next that thinks for less time before it answers" if key == "swift" else "Qwen3.8-Flash-Next"
            note = (f"{about}, {maker}'s {size}: {FLASH_WORDS[size]}. A very large model: the parts used most are on the graphics card, the rest in the "
                    f"computer's memory, and its table of word groups is read from the drive, which should be an SSD. {gb(sum(f.size for f in files))} of files from "
                    f"Hugging Face, each checked against the SHA-256 Strata pins. {FLASH_DRAFT}. Licence: {licence}.")
            out.append(render(key, "swift-1.5" if key == "swift" else "qwen3.8-flash-next" + ("" if key == "qwen" else f"-{key}"),
                              size, files, f"{pretty} {size} ({maker})", note, (up(card), float(memory), ctx), *TAG_COMMIT, longest=LONGEST["flash"]))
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
    mirrored(setup)
    for name, text in [*own_path_packs(setup, own_fit), *inkling_packs(), *flash_packs(setup), *hy4_packs()]:
        if name in written:
            fail(f"two packs are written as {name}")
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
