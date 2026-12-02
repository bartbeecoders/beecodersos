#!/usr/bin/env python3
"""A second implementation of the language model, in numpy: the reference the
OS's engine (beenet/src/llm) is checked against.

    tools/llm/reference.py make-tiny      write beenet/src/llm/tiny.gguf and tiny.golden
    tools/llm/reference.py logits MODEL.gguf TOKEN...
                                          the scores after these tokens, one per line
                                          (compare: cargo run --release --example llm --
                                          MODEL.gguf --raw --logits TEXT)

`tiny.gguf` is the model that comes with the OS for testing itself (`llm test`,
the self-tests): the same file format, layers and arithmetic as a real model,
but 64 numbers wide, with random weights in its two layers. Its embedding and
output tables are made so that it always answers ANSWER, whatever is asked:
each token of the answer is the one that scores highest after the token
before it. `tiny.golden` holds a prompt's tokens and the scores this program
computes after it; the engine must come out the same to within rounding.

Needs numpy. Nothing here runs in `make check`: the two files are checked in.
"""

import re
import struct
import sys
from pathlib import Path

import numpy as np

ROOT = Path(__file__).resolve().parent.parent.parent
F32, Q8_0 = 0, 8

# --- reading and writing GGUF -----------------------------------------------------------


def read_gguf(path):
    """(settings, tensors): tensors are float32 arrays, Q8_0 ones as the engine sees them."""
    data = Path(path).read_bytes()
    at = 0

    def take(fmt):
        nonlocal at
        values = struct.unpack_from("<" + fmt, data, at)
        at += struct.calcsize("<" + fmt)
        return values[0] if len(values) == 1 else values

    def text():
        nonlocal at
        n = take("Q")
        at += n
        return data[at - n:at].decode("utf-8")

    plain = {0: "B", 1: "b", 2: "H", 3: "h", 4: "I", 5: "i", 6: "f", 7: "?", 10: "Q", 11: "q", 12: "d"}

    def value(kind):
        if kind in plain:
            return take(plain[kind])
        if kind == 8:
            return text()
        kind, n = take("IQ")
        return [value(kind) for _ in range(n)]

    magic, version, n_tensors, n_settings = take("4sIQQ")
    assert magic == b"GGUF" and version in (2, 3)
    settings = {}
    for _ in range(n_settings):
        name = text()
        settings[name] = value(take("I"))
    infos = []
    for _ in range(n_tensors):
        name = text()
        dims = [take("Q") for _ in range(take("I"))]
        infos.append((name, dims) + take("IQ"))
    start = -(-at // 32) * 32
    tensors = {}
    for name, dims, kind, offset in infos:
        count = int(np.prod(dims))
        if kind == F32:
            w = np.frombuffer(data, "<f4", count, start + offset)
        elif kind == Q8_0:
            blocks = np.frombuffer(data, np.dtype([("d", "<f2"), ("q", "i1", 32)]), count // 32, start + offset)
            w = (blocks["d"].astype(np.float32)[:, None] * blocks["q"].astype(np.float32)).reshape(-1)
        else:
            raise SystemExit(f"{name}: number format {kind} is not supported")
        tensors[name] = w.reshape(dims[::-1])
    return settings, tensors


def q8_0(w):
    """llama.cpp's Q8_0: blocks of 32 weights as bytes with one 16-bit scale."""
    blocks = np.asarray(w, np.float32).reshape(-1, 32)
    d = np.abs(blocks).max(axis=1) / 127
    inverse = np.where(d > 0, 1 / np.where(d > 0, d, 1), 0)
    scaled = blocks * inverse[:, None]
    q = np.trunc(scaled + np.copysign(0.5, scaled)).astype(np.int8)
    out = np.zeros(len(blocks), np.dtype([("d", "<f2"), ("q", "i1", 32)]))
    out["d"], out["q"] = d.astype(np.float16), q
    return out.tobytes()


def write_gguf(path, settings, tensors):
    """settings: {name: int | float | str | [str] | [int]}; tensors: [(name, array, kind)]."""
    def text(s):
        s = s.encode("utf-8")
        return struct.pack("<Q", len(s)) + s

    out = b"GGUF" + struct.pack("<IQQ", 3, len(tensors), len(settings))
    for name, v in settings.items():
        out += text(name)
        if isinstance(v, bool):
            out += struct.pack("<I?", 7, v)
        elif isinstance(v, int):
            out += struct.pack("<II", 4, v)
        elif isinstance(v, float):
            out += struct.pack("<If", 6, v)
        elif isinstance(v, str):
            out += struct.pack("<I", 8) + text(v)
        elif v and isinstance(v[0], str):
            out += struct.pack("<IIQ", 9, 8, len(v)) + b"".join(text(s) for s in v)
        else:
            out += struct.pack("<IIQ", 9, 5, len(v)) + struct.pack(f"<{len(v)}i", *v)
    blobs, offset = [], 0
    for name, w, kind in tensors:
        blob = q8_0(w) if kind == Q8_0 else np.asarray(w, "<f4").tobytes()
        out += text(name) + struct.pack("<I", w.ndim) + struct.pack(f"<{w.ndim}Q", *w.shape[::-1]) + struct.pack("<IQ", kind, offset)
        blob += bytes(-len(blob) % 32)
        blobs.append(blob)
        offset += len(blob)
    out += bytes(-len(out) % 32) + b"".join(blobs)
    Path(path).write_bytes(out)


# --- the model ---------------------------------------------------------------------------


def logits(settings, t, tokens, attention=True):
    """The scores for the token after `tokens` (float32 throughout, like the engine)."""
    f = np.float32
    dim, layers = settings["llama.embedding_length"], settings["llama.block_count"]
    heads = settings["llama.attention.head_count"]
    kv_heads = settings.get("llama.attention.head_count_kv", heads)
    hd = dim // heads
    eps = f(settings.get("llama.attention.layer_norm_rms_epsilon", 1e-5))
    base = settings.get("llama.rope.freq_base", 10000.0)
    theta = base ** (-np.arange(0, hd, 2, dtype=np.float64) / hd)

    def norm(x, w):
        return x / np.sqrt(np.mean(x * x, dtype=f) + eps) * w

    def rotate(x, pos):  # x: [heads, hd]; pairs (x[2i], x[2i+1]) turn by pos * theta[i]
        cos, sin = np.cos(pos * theta).astype(f), np.sin(pos * theta).astype(f)
        a, b = x[:, 0::2], x[:, 1::2]
        out = np.empty_like(x)
        out[:, 0::2], out[:, 1::2] = a * cos - b * sin, a * sin + b * cos
        return out

    keys = [[] for _ in range(layers)]
    values = [[] for _ in range(layers)]
    for pos, token in enumerate(tokens):
        x = t["token_embd.weight"][token].astype(f)
        for l in range(layers):
            w = lambda part: t[f"blk.{l}.{part}.weight"]
            h = norm(x, w("attn_norm"))
            q = rotate((w("attn_q") @ h).reshape(heads, hd), pos)
            keys[l].append(rotate((w("attn_k") @ h).reshape(kv_heads, hd), pos))
            values[l].append((w("attn_v") @ h).reshape(kv_heads, hd))
            k, v = np.stack(keys[l]), np.stack(values[l])  # [T, kv_heads, hd]
            mixed = np.empty((heads, hd), f)
            for head in range(heads):
                g = head // (heads // kv_heads)
                s = (k[:, g] @ q[head]) / f(np.sqrt(hd))
                p = np.exp(s - s.max())
                mixed[head] = (p / p.sum()) @ v[:, g]
            if attention:
                x = x + w("attn_output") @ mixed.reshape(-1)
            h = norm(x, w("ffn_norm"))
            gate = w("ffn_gate") @ h
            x = x + w("ffn_down") @ (gate / (1 + np.exp(-gate)) * (w("ffn_up") @ h))
    out = t.get("output.weight", t["token_embd.weight"])
    return out @ norm(x, t["output_norm.weight"])


# --- the tiny model ----------------------------------------------------------------------

ANSWER = ["Hello", "!", "ĠI", "Ġam", "Ġthe", "Ġtiny", "Ġtest", "Ġmodel", "Ġthat", "Ġcomes", "Ġwith", "ĠBeeCodersOs", "."]
# What tiny.golden's scores are for: this conversation, up to where the answer starts.
SYSTEM, USER = "You are the test model of BeeCodersOs.", "hello bee, are you there? It's 2026!"
MERGES = ["h e", "l l", "he ll", "hell o", "Ġ b", "Ġb e", "Ġbe e", "' s", "s y", "sy s", "u s", "us e", "use r"]
DIM, HEADS, KV_HEADS, HIDDEN, LAYERS = 64, 4, 2, 64, 2


def tiny_tokens():
    chars = [chr(c) for c in range(0x21, 0x7F)] + ["Ġ", "Ċ"]
    merged = [m.replace(" ", "") for m in MERGES]
    tokens = ["<|endoftext|>", "<|im_start|>", "<|im_end|>"] + chars
    for t in merged + ANSWER:
        if t not in tokens:
            tokens.append(t)
    return tokens


def encode(tokens, text):
    """Byte-pair encoding of ASCII text with the tiny vocabulary (SmolLM's word rule)."""
    ranks = {tuple(m.split(" ")): i for i, m in enumerate(MERGES)}
    words = re.findall(r"\d|'s|'t|'re|'ve|'m|'ll|'d| ?[A-Za-z]+| ?[^\sA-Za-z\d]+|\s+(?!\S)|\s+", text)
    assert "".join(words) == text
    out = []
    for word in words:
        if word != " " and word.startswith(" ") and word[1:].isdigit():
            raise SystemExit("a space before a digit is cut differently: keep it out of the test text")
        parts = list(word.replace(" ", "Ġ").replace("\n", "Ċ"))
        while True:
            pairs = [(ranks[p], p) for p in zip(parts, parts[1:]) if p in ranks]
            if not pairs:
                break
            a, b = min(pairs)[1]
            i, joined = 0, []
            while i < len(parts):
                if i + 1 < len(parts) and (parts[i], parts[i + 1]) == (a, b):
                    joined.append(a + b)
                    i += 2
                else:
                    joined.append(parts[i])
                    i += 1
            parts = joined
        out += [tokens.index(p) for p in parts]
    return out


def make_tiny():
    rng = np.random.default_rng(20261202)
    tokens = tiny_tokens()
    vocab = len(tokens)
    hd, kv = DIM // HEADS, DIM // HEADS * KV_HEADS
    settings = {
        "general.architecture": "llama",
        "general.name": "BeeCodersOs tiny test model",
        "llama.block_count": LAYERS,
        "llama.context_length": 512,
        "llama.embedding_length": DIM,
        "llama.feed_forward_length": HIDDEN,
        "llama.attention.head_count": HEADS,
        "llama.attention.head_count_kv": KV_HEADS,
        "llama.rope.freq_base": 10000.0,
        "llama.attention.layer_norm_rms_epsilon": 1e-5,
        "llama.rope.dimension_count": hd,
        "tokenizer.ggml.model": "gpt2",
        "tokenizer.ggml.pre": "smollm",
        "tokenizer.ggml.tokens": tokens,
        "tokenizer.ggml.token_type": [3, 3, 3] + [1] * (vocab - 3),
        "tokenizer.ggml.merges": MERGES,
        "tokenizer.ggml.bos_token_id": 1,
        "tokenizer.ggml.eos_token_id": 2,
    }
    # Every token is a corner of a cube; the output table answers a token
    # with the one that follows it in ANSWER (the first after a newline, the
    # end mark after the last).
    embed = rng.choice([-1.0, 1.0], (vocab, DIM)).astype(np.float32)
    chain = [tokens.index("Ċ")] + [tokens.index(t) for t in ANSWER] + [tokens.index("<|im_end|>")]
    output = np.zeros((vocab, DIM), np.float32)
    for before, after in zip(chain, chain[1:]):
        output[after] = embed[before]
    weights = lambda rows, cols, size: (rng.standard_normal((rows, cols)) * size).astype(np.float32)
    tensors = [("token_embd.weight", embed, Q8_0)]
    for l in range(LAYERS):
        tensors += [
            (f"blk.{l}.attn_norm.weight", (1 + rng.standard_normal(DIM) * 0.1).astype(np.float32), F32),
            (f"blk.{l}.attn_q.weight", weights(DIM, DIM, 0.3), Q8_0),
            (f"blk.{l}.attn_k.weight", weights(kv, DIM, 0.3), Q8_0),
            (f"blk.{l}.attn_v.weight", weights(kv, DIM, 0.05), Q8_0),
            (f"blk.{l}.attn_output.weight", weights(DIM, DIM, 0.05), Q8_0),
            (f"blk.{l}.ffn_norm.weight", (1 + rng.standard_normal(DIM) * 0.1).astype(np.float32), F32),
            (f"blk.{l}.ffn_gate.weight", weights(HIDDEN, DIM, 0.1), Q8_0),
            (f"blk.{l}.ffn_up.weight", weights(HIDDEN, DIM, 0.1), Q8_0),
            (f"blk.{l}.ffn_down.weight", weights(DIM, HIDDEN, 0.05), Q8_0),
        ]
    tensors += [("output_norm.weight", (1 + rng.standard_normal(DIM) * 0.1).astype(np.float32), F32), ("output.weight", output, Q8_0)]
    folder = ROOT / "beenet/src/llm"
    write_gguf(folder / "tiny.gguf", settings, tensors)

    # Read it back as the engine will, and compute the scores after the prompt.
    settings, t = read_gguf(folder / "tiny.gguf")
    start, end = tokens.index("<|im_start|>"), tokens.index("<|im_end|>")
    nl = encode(tokens, "\n")
    prompt = [start] + encode(tokens, f"system\n{SYSTEM}") + [end] + nl + [start] + encode(tokens, f"user\n{USER}") + [end] + nl + [start] + encode(tokens, "assistant\n")
    scores = logits(settings, t, prompt)
    without = logits(settings, t, prompt, attention=False)
    ranked = np.sort(scores)
    print(f"tiny.gguf: {(folder / 'tiny.gguf').stat().st_size} bytes, {vocab} tokens, prompt of {len(prompt)} tokens")
    print(f"best score {ranked[-1]:.2f} (token {tokens[int(scores.argmax())]!r}), next best {ranked[-2]:.2f}")
    print(f"attention changes the scores by up to {np.abs(scores - without).max():.3f}")
    assert tokens[int(scores.argmax())] == ANSWER[0] and ranked[-1] - ranked[-2] > 20
    # The whole answer, each time the best token by a wide margin.
    said = list(prompt)
    for expected in ANSWER + ["<|im_end|>"]:
        s = np.sort(logits(settings, t, said))
        best = int(logits(settings, t, said).argmax())
        assert tokens[best] == expected and s[-1] - s[-2] > 20, (expected, tokens[best], s[-1] - s[-2])
        said.append(best)
    golden = struct.pack("<I", len(prompt)) + struct.pack(f"<{len(prompt)}I", *prompt) + scores.astype("<f4").tobytes()
    (folder / "tiny.golden").write_bytes(golden)
    print("answer:", "".join(ANSWER).replace("Ġ", " "))


if __name__ == "__main__":
    if sys.argv[1:] == ["make-tiny"]:
        make_tiny()
    elif len(sys.argv) > 3 and sys.argv[1] == "logits":
        settings, tensors = read_gguf(sys.argv[2])
        for score in logits(settings, tensors, [int(a) for a in sys.argv[3:]]):
            print(score)
    else:
        raise SystemExit(__doc__)
