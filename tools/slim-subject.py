"""Makes the subject model (birefnet.onnx) take far less memory, with the same answers.

Its deformable convolutions were exported as four huge gathers each: at the biggest one
five pictures of 784 MB are alive at once. Here each one becomes a GridSample of a few
rows at a time. The constant parts of the model are worked out beforehand too.

  python3 slim-subject.py birefnet.onnx birefnet-slim.onnx
"""
import sys, tempfile, os
import numpy as np, onnx, onnxruntime as ort
from onnx import helper as h, numpy_helper as nh, TensorProto as T

src, out = sys.argv[1:3]
ROWS_MB = 24  # about how much of a sampled picture is held at a time

tmp = os.path.join(tempfile.mkdtemp(), "folded.onnx")
so = ort.SessionOptions()
so.graph_optimization_level = ort.GraphOptimizationLevel.ORT_ENABLE_BASIC
so.optimized_model_filepath = tmp
ort.InferenceSession(src, so, providers=["CPUExecutionProvider"])
m = onnx.load(tmp)
g = m.graph
assert not [n for n in g.node if n.domain not in ("", "ai.onnx")]
ini = {i.name: i for i in g.initializer}
val = lambda n: nh.to_array(ini[n])
prod = {o: n for n in g.node for o in n.output}

def const(name, a):
    g.initializer.append(nh.from_array(np.asarray(a), name))
    return name

users = {}
for n in g.node:
    for i in n.input:
        users.setdefault(i, []).append(n)

swaps = {}  # index of the node to replace -> new nodes
for idx, n in enumerate(list(g.node)):
    # The convolution at the end: kernel and stride k on a picture spread k times.
    if n.op_type != "Conv" or not n.name.endswith("/atrous_conv/Conv"):
        continue
    k = h.get_attribute_value([a for a in n.attribute if a.name == "kernel_shape"][0])[0]
    if k == 1:
        continue
    p = n.name[: -len("Conv")]
    offset = prod[p + "offset_conv/Conv_output_0"].output[0]
    x = prod[offset].input[0]
    mask = p + "Mul_output_0"  # (1, k*k, H, W)
    assert mask in prod, p
    add = prod[p + "Add_output_0"]
    base = [i for i in add.input if i in ini][0]
    grid0 = val(base)  # (1, 1, K, 2, H, W): row, column of each point in the padded picture
    _, _, K, _, H, W = grid0.shape
    assert K == k * k
    w = val(n.input[1])
    C = w.shape[1]
    pads = val(prod[p + "Pad_output_0"].input[1])
    pad = int(pads[2])
    assert list(pads) == [0, 0, pad, pad, 0, 0, pad, pad], pads
    PH, PW = H + 2 * pad, W + 2 * pad
    step = max(1, min(H, ROWS_MB * 1024 * 1024 // (C * K * W * 4)))
    N = lambda s: p + "slim/" + s
    new = [h.make_node("Pad", [x, prod[p + "Pad_output_0"].input[1]], [N("pad")], name=N("Pad"), mode="constant"),
           h.make_node("Reshape", [offset, const(N("s0"), np.array([K, 2, H, W], np.int64))], [N("off")], name=N("Off"))]
    # GridSample wants x then y, from -1 to 1 across the padded picture.
    base_n = grid0.reshape(K, 2, H, W).astype(np.float32)
    parts = []
    for r, y0 in enumerate(range(0, H, step)):
        y1 = min(H, y0 + step)
        n_h = y1 - y0
        R = lambda s: N(f"{r}/{s}")
        ax = lambda s, v: const(R(s), np.array([v], np.int64))
        b = base_n[:, :, y0:y1]
        scale = np.array([2 / (PH - 1), 2 / (PW - 1)], np.float32).reshape(1, 2, 1, 1)
        new += [
            h.make_node("Slice", [N("off"), ax("a", y0), ax("b", y1), ax("c", 2)], [R("o")], name=R("O")),
            h.make_node("Mul", [R("o"), const(R("scale"), scale)], [R("os")], name=R("Os")),
            h.make_node("Add", [R("os"), const(R("base"), b * scale - 1)], [R("yx")], name=R("Yx")),
            h.make_node("Gather", [R("yx"), const(R("flip"), np.array([1, 0], np.int64))], [R("xy")], name=R("Xy"), axis=1),
            h.make_node("Transpose", [R("xy")], [R("xyt")], name=R("Xyt"), perm=[0, 2, 3, 1]),
            h.make_node("Reshape", [R("xyt"), const(R("s1"), np.array([1, K * n_h, W, 2], np.int64))], [R("grid")], name=R("Grid")),
            h.make_node("GridSample", [N("pad"), R("grid")], [R("v")], name=R("Sample"), mode="bilinear", padding_mode="border", align_corners=1),
            h.make_node("Slice", [mask, R("a"), R("b"), R("c")], [R("m")], name=R("M")),
            h.make_node("Reshape", [R("m"), const(R("s2"), np.array([1, 1, K * n_h, W], np.int64))], [R("mr")], name=R("Mr")),
            h.make_node("Mul", [R("v"), R("mr")], [R("vm")], name=R("Vm")),
            h.make_node("Reshape", [R("vm"), const(R("s3"), np.array([1, C, k, k, n_h, W], np.int64))], [R("vr")], name=R("Vr")),
            h.make_node("Transpose", [R("vr")], [R("vt")], name=R("Vt"), perm=[0, 1, 4, 2, 5, 3]),
            h.make_node("Reshape", [R("vt"), const(R("s4"), np.array([1, C, n_h * k, W * k], np.int64))], [R("spread")], name=R("Spread")),
            h.make_node("Conv", [R("spread"), *n.input[1:]], [R("out")], name=R("Conv"), kernel_shape=[k, k], strides=[k, k]),
        ]
        parts.append(R("out"))
    new.append(h.make_node("Concat", parts, [n.output[0]], name=N("Rows"), axis=2))
    swaps[idx] = new
    print(p, "k", k, "channels", C, (H, W), "rows at a time", step)

nodes = []
for idx, n in enumerate(g.node):
    nodes += swaps.get(idx, [n])
# What nothing reads any more goes.
need = {o.name for o in g.output}
kept = []
for n in reversed(nodes):
    if any(o in need for o in n.output):
        kept.append(n)
        need.update(n.input)
kept.reverse()
del g.node[:]
g.node.extend(kept)
# Weights as half floats, as in the original (a Cast that's worked out when it loads).
inits, casts = [], []
for i in g.initializer:
    if i.name not in need:
        continue
    a = nh.to_array(i)
    if a.dtype == np.float32 and a.size > 4096 and np.array_equal(a.astype(np.float16).astype(np.float32), a):
        inits.append(nh.from_array(a.astype(np.float16), i.name + "_h"))
        casts.append(h.make_node("Cast", [i.name + "_h"], [i.name], name=i.name + "_cast", to=T.FLOAT))
    else:
        inits.append(i)
del g.initializer[:]
g.initializer.extend(inits)
ks = list(g.node)
del g.node[:]
g.node.extend(casts + ks)
del g.value_info[:]
del m.opset_import[:]
m.opset_import.append(h.make_opsetid("", 17))
onnx.checker.check_model(m)
onnx.save(m, out)
print(len(g.node), "steps,", os.path.getsize(out) >> 20, "MB")
