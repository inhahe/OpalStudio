"""Makes object-encoder.onnx and object-decoder.onnx (with object-decoder.onnx_data): stand-ins
for SAM 2.1's two graphs, with their inputs and outputs, for tests that need no download.

The encoder's three outputs are the picture's brightness (as normalized for the model) at
256, 128 and 64 pixels a side, repeated across their channels. The decoder ignores what it is
pointed at (though it takes it, as SAM does) and gives three masks of the first of them, each
`10 × (brightness − t)` for its own `t` (0, 0.5 and 1), with scores 0.2, 0.9 and 0.5: the
second is the one to choose. Its steepness (10, for each of a row's 256 points) is kept in a
file beside it, as SAM's weights are (its small integers inline, as SAM's are, for ONNX
Runtime's shape inference).

Run with the onnx package: `python make_object_fixture.py` (in this folder). The models are
written as IR version 10 (opset 17), which the ONNX Runtime the editor links reads (the onnx
package writes a newer one unless told).
"""
import os

import numpy as np
import onnx
from onnx import TensorProto, helper, numpy_helper


def encoder():
    nodes, outputs = [], []
    for i, (pool, channels) in enumerate([(4, 32), (8, 64), (16, 256)]):
        side = 1024 // pool
        nodes += [
            helper.make_node("AveragePool", ["pixel_values"], [f"pooled{i}"], kernel_shape=[pool, pool], strides=[pool, pool]),
            helper.make_node("ReduceMean", [f"pooled{i}"], [f"bright{i}"], axes=[1], keepdims=1),
            helper.make_node("Tile", [f"bright{i}", f"repeats{i}"], [f"image_embeddings.{i}"]),
        ]
        outputs.append(helper.make_tensor_value_info(f"image_embeddings.{i}", TensorProto.FLOAT, [1, channels, side, side]))
    inits = [numpy_helper.from_array(np.array([1, c, 1, 1], dtype=np.int64), f"repeats{i}") for i, c in enumerate([32, 64, 256])]
    # (ReduceMean takes its axes as an attribute up to opset 17.)
    graph = helper.make_graph(
        nodes,
        "object-encoder",
        [helper.make_tensor_value_info("pixel_values", TensorProto.FLOAT, [1, 3, 1024, 1024])],
        outputs,
        inits,
    )
    return helper.make_model(graph, opset_imports=[helper.make_opsetid("", 17)], ir_version=10)


def decoder():
    f = TensorProto.FLOAT
    inputs = [
        helper.make_tensor_value_info("input_points", f, [1, 1, "points", 2]),
        helper.make_tensor_value_info("input_labels", TensorProto.INT64, [1, 1, "points"]),
        helper.make_tensor_value_info("input_boxes", f, [1, "boxes", 4]),
        helper.make_tensor_value_info("image_embeddings.0", f, [1, 32, 256, 256]),
        helper.make_tensor_value_info("image_embeddings.1", f, [1, 64, 128, 128]),
        helper.make_tensor_value_info("image_embeddings.2", f, [1, 256, 64, 64]),
    ]
    outputs = [
        helper.make_tensor_value_info("iou_scores", f, [1, 1, 3]),
        helper.make_tensor_value_info("pred_masks", f, [1, 1, 3, 256, 256]),
        helper.make_tensor_value_info("object_score_logits", f, [1, 1, 1]),
    ]
    inits = [
        numpy_helper.from_array(np.array([2], dtype=np.int64), "axis2"),
        numpy_helper.from_array(np.array([0.0, 0.5, 1.0], dtype=np.float32).reshape(1, 1, 3, 1, 1), "thresholds"),
        numpy_helper.from_array(np.full(256, 10.0, dtype=np.float32), "steep"),
        numpy_helper.from_array(np.array([0.2, 0.9, 0.5], dtype=np.float32).reshape(1, 1, 3), "scores"),
        numpy_helper.from_array(np.array([0.0], dtype=np.float32), "nothing"),
    ]
    nodes = [
        # The first channel of the finest level, as [1, 1, 1, 256, 256].
        helper.make_node("Slice", ["image_embeddings.0", "first_start", "first_end", "first_axis"], ["bright"]),
        helper.make_node("Unsqueeze", ["bright", "axis2"], ["bright5"]),
        helper.make_node("Sub", ["bright5", "thresholds"], ["above"]),
        helper.make_node("Mul", ["above", "steep"], ["pred_masks"]),
        # What it is pointed at, and the other two levels, taken (as nothing): by their shapes,
        # which ONNX Runtime works out on the processor, so that DirectML is never given an
        # empty tensor (none pointed at, or no box) to reduce, which it cannot initialize.
        helper.make_node("Shape", ["input_points"], ["points_shape"]),
        helper.make_node("Shape", ["input_labels"], ["labels_shape"]),
        helper.make_node("Shape", ["input_boxes"], ["boxes_shape"]),
        helper.make_node("Shape", ["image_embeddings.1"], ["level1_shape"]),
        helper.make_node("Shape", ["image_embeddings.2"], ["level2_shape"]),
        helper.make_node(
            "Concat",
            ["points_shape", "labels_shape", "boxes_shape", "level1_shape", "level2_shape"],
            ["shapes"],
            axis=0,
        ),
        helper.make_node("ReduceSum", ["shapes"], ["shapes_sum"], keepdims=0),
        helper.make_node("Cast", ["shapes_sum"], ["pointed"], to=f),
        helper.make_node("Mul", ["pointed", "nothing"], ["zero"]),
        helper.make_node("Add", ["scores", "zero"], ["iou_scores"]),
        helper.make_node("Reshape", ["zero", "score_shape"], ["object_score_logits"]),
    ]
    inits += [
        numpy_helper.from_array(np.array([0], dtype=np.int64), "first_start"),
        numpy_helper.from_array(np.array([1], dtype=np.int64), "first_end"),
        numpy_helper.from_array(np.array([1], dtype=np.int64), "first_axis"),
        numpy_helper.from_array(np.array([1, 1, 1], dtype=np.int64), "score_shape"),
    ]
    graph = helper.make_graph(nodes, "object-decoder", inputs, outputs, inits)
    return helper.make_model(graph, opset_imports=[helper.make_opsetid("", 17)], ir_version=10)


if __name__ == "__main__":
    e = encoder()
    onnx.checker.check_model(e)
    onnx.save_model(e, "object-encoder.onnx")
    d = decoder()
    onnx.checker.check_model(d)
    # (The onnx package will not write over the weights' file.)
    if os.path.exists("object-decoder.onnx_data"):
        os.remove("object-decoder.onnx_data")
    onnx.save_model(
        d,
        "object-decoder.onnx",
        save_as_external_data=True,
        all_tensors_to_one_file=True,
        location="object-decoder.onnx_data",
        size_threshold=1024,
    )
