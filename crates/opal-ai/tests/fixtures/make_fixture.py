"""Makes `subject-fixture.onnx`: a stand-in for BiRefNet, with its input and output (names,
types and shapes), for tests that cannot download the real one. Its output, a logit for
each pixel, is ten times the mean of the pixel's three normalized channels: about 24 for
white (selected), about -20 for black (not).

Usage: python make_fixture.py subject-fixture.onnx (with the onnx and numpy packages:
pip install onnx numpy). The file it makes is kept in the repository beside this, so the
tests need neither.
"""
import sys

import numpy as np
import onnx
from onnx import TensorProto, helper, numpy_helper

side = 1024
image = helper.make_tensor_value_info("input_image", TensorProto.FLOAT, [1, 3, side, side])
logits = helper.make_tensor_value_info("output_image", TensorProto.FLOAT, [1, 1, side, side])
ten = numpy_helper.from_array(np.array(10.0, dtype=np.float32), name="ten")
mean = helper.make_node("ReduceMean", ["input_image"], ["mean"], axes=[1], keepdims=1)
scaled = helper.make_node("Mul", ["mean", "ten"], ["output_image"])
graph = helper.make_graph([mean, scaled], "subject-fixture", [image], [logits], initializer=[ten])
model = helper.make_model(graph, opset_imports=[helper.make_opsetid("", 17)], producer_name="opal-studio-tests")
model.ir_version = 8
onnx.checker.check_model(model)
onnx.save(model, sys.argv[1])
