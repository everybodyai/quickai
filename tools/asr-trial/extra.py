"""What a model writes for sound in which nobody speaks: `extra.py DATA MODEL LANG` (silence, hiss, hum, clicks; 5 and 15 s each)."""
import json, subprocess, sys
import numpy as np
sys.argv, (model, lang) = sys.argv[:2] + ["none"], sys.argv[2:4]
import compare

chance = np.random.default_rng(3)
with subprocess.Popen(compare.command(model), stdin=subprocess.PIPE, stdout=subprocess.PIPE) as p:
    p.stdout.readline()
    for seconds in (5, 15):
        n = seconds * compare.RATE
        t = np.arange(n) / compare.RATE
        clicks = np.zeros(n); clicks[chance.integers(0, n, seconds * 6)] = 0.6
        for kind, sound in (("silence", np.zeros(n)), ("hiss", chance.normal(0, 0.02, n)), ("hum", 0.1 * np.sin(2 * np.pi * 50 * t)),
                            ("clicks", np.convolve(clicks, np.exp(-np.arange(200) / 30), "same"))):
            p.stdin.write(f"transcribe 1 {n} {lang}\n".encode() + sound.astype("float32").tobytes()); p.stdin.flush()
            print(model, seconds, "s of", kind, "->", repr(json.loads(p.stdout.readline().decode(errors="replace")).get("text", "")))
    p.stdin.close()
