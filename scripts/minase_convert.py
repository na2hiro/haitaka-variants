#!/usr/bin/env python3
"""Convert a direct-SCReLU Minase network (Chu shogi, width 128) between the
`DSA1` container (Minase 3.7 and later) and MNUE v5 (`minase_fine_tune.py`).
The weights are the same in both, so a round trip is byte-exact.

  minase_convert.py to-mnue net.nnue v2.6-nnue.bin out.bin
  minase_convert.py to-dsa  net.bin  v3.7-nnue.nnue out.nnue

The second file supplies what the target container holds beyond the weights.
"""
import hashlib, struct, sys

FEATURES, WIDTH, HEADER, STATES = 2 * 47 * 144 + 144, 128, 192, 47
MAGIC = b"COMPRESSED_LEB128"


def read_dsa(b):
    assert b[:4] == b"DSA1" and struct.unpack_from("<i", b, 4)[0] == WIDTH
    at, blocks = 16, []
    for count in (WIDTH, FEATURES * WIDTH, FEATURES * 2, WIDTH * 2):
        assert b[at:at + len(MAGIC)] == MAGIC
        at += len(MAGIC)
        end = at + 4 + struct.unpack_from("<I", b, at)[0]
        at, values = at + 4, []
        while at < end:
            value = shift = 0
            while True:
                byte = b[at]
                at += 1
                value |= (byte & 127) << shift
                shift += 7
                if not byte & 128:
                    break
            values.append(value - (1 << shift) if byte & 64 else value)
        assert len(values) == count and at == end
        blocks.append(values)
    assert at + 4 == len(b)
    return (*blocks, struct.unpack_from("<i", b, at)[0])


def leb_block(values):
    out = bytearray()
    for v in values:
        while True:
            byte, v = v & 127, v >> 7
            if (v == 0 and not byte & 64) or (v == -1 and byte & 64):
                out.append(byte)
                break
            out.append(byte | 128)
    return MAGIC + struct.pack("<I", len(out)) + bytes(out)


def pack(kind, values):
    return struct.pack(f"<{len(values)}{kind}", *values)


def to_mnue(dsa, ref):
    bias, weights, linear, output, output_bias = read_dsa(dsa)
    values = ref[HEADER + FEATURES * 4:][:4 * STATES]
    body = (pack("h", linear) + values + pack("h", weights) + pack("i", bias)
            + pack("h", output) + pack("i", [output_bias]))
    head = bytearray(ref[:HEADER])
    head[108:112] = struct.pack("<f", struct.unpack_from("<i", dsa, 8)[0] * 127 * 4096 / 65536)
    head[144:176] = hashlib.sha256(body).digest()
    assert len(head) + len(body) == len(ref)
    return bytes(head) + body


def to_dsa(mnue, ref):
    at = HEADER

    def take(kind, count):
        nonlocal at
        values = struct.unpack_from(f"<{count}{kind}", mnue, at)
        at += struct.calcsize(f"<{count}{kind}")
        return values

    linear, _, weights = take("h", FEATURES * 2), take("i", STATES), take("h", FEATURES * WIDTH)
    bias, output, output_bias = take("i", WIDTH), take("h", WIDTH * 2), take("i", 1)
    assert at == len(mnue)
    scale = round(struct.unpack_from("<f", mnue, 108)[0] * 65536 / (127 * 4096))
    assert ref[:4] == b"DSA1" and scale == struct.unpack_from("<i", ref, 8)[0]
    return (ref[:16] + leb_block(bias) + leb_block(weights) + leb_block(linear) + leb_block(output)
            + pack("i", output_bias))


if __name__ == "__main__":
    action, source, reference, target = sys.argv[1:]
    convert = {"to-mnue": to_mnue, "to-dsa": to_dsa}[action]
    with open(source, "rb") as f, open(reference, "rb") as g:
        result = convert(f.read(), g.read())
    with open(target, "wb") as f:
        f.write(result)
