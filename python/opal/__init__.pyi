# The editor's methods, for editors and type checkers. Made from its command
# registry by the test `api::tests::the_python_stubs_and_api_page_are_current`: run
# it with OPAL_WRITE_STUBS=1 to make this again. Do not edit by hand.

import contextlib
import os
from collections.abc import Sequence
from pathlib import Path
from typing import Any, Literal

from opal.expr import Expr as Expr, box as box, canvas as canvas, cm as cm, deg as deg, fn as fn, ft as ft, inch as inch, layer as layer, m as m, mm as mm, pc as pc, pi as pi, ppi as ppi, pt as pt, px as px, rad as rad, yd as yd

PROTOCOL: int

class OpalError(Exception):
    code: int | None
    def __init__(self, message: str, code: int | None = None) -> None: ...

def connection_file() -> Path: ...
def editor_program() -> str | None: ...
def connect(file: str | os.PathLike[str] | None = None, *, script: str | None = ..., windowless: bool | None = None) -> Editor: ...

class Editor:
    version: str | None
    def __init__(self, pipe: str, token: str, script: str | None = None) -> None: ...
    def call(self, method: str, **params: Any) -> Any: ...
    def methods(self) -> list[dict[str, Any]]: ...
    def step(self, name: str) -> contextlib.AbstractContextManager[Editor]: ...
    def pixels(self, document: int | None = None, layer: int | None = None, x: int = 0, y: int = 0, width: int | None = None, height: int | None = None, format: Literal["srgb8", "srgb16", "linear"] = "srgb8") -> Any: ...
    def put_pixels(self, pixels: Any, document: int | None = None, layer: int | None = None, x: int = 0, y: int = 0, name: str | None = None, above: int | None = None) -> int: ...
    def disconnect(self) -> None: ...
    def __enter__(self) -> Editor: ...
    def __exit__(self, *exc: Any) -> None: ...
    def new(self, *, width: float | str | Expr, height: float | str | Expr, resolution: float | str | Expr = 72, unit: Literal["px", "pt", "pc", "in", "ft", "yd", "mm", "cm", "m"] = "px", background: Literal["white", "transparent"] = "white") -> Any:
        """Create a new image.

        width: Its width. From 1.0 to 300000.0 pixels.
        height: Its height. From 1.0 to 300000.0 pixels.
        resolution: Its resolution, in pixels per inch: how large its pixels print, and what lengths in other units than pixels are converted at. From 0.01 to 1000000.0. Default: 72.
        unit: What the lengths given as plain numbers are in: pixels, points, picas, inches, feet, yards, millimeters, centimeters or meters, converted at the image's resolution. A length can also be given as text with a unit of its own: "8.5in", "21 cm". Default: "px".
        background: What it starts filled with. Default: "white".
        """
    def open(self, *, path: str | os.PathLike[str]) -> Any:
        """Open an image or an Opal Studio file.

        path: The file, by its absolute path: an Opal Studio file, a PNG or a JPEG.
        """
    def save(self, *, document: int | None = None, history: bool | None = None) -> Any:
        """Save the image as an Opal Studio file.

        document: The image, by id. Default: the active image.
        history: Keep the image's undo history in the file (the History panel's Save in file), as it then goes on to do. Default: the image's choice.
        """
    def save_as(self, *, document: int | None = None, path: str | os.PathLike[str], overwrite: bool = False, history: bool | None = None) -> Any:
        """Save the image under a new name.

        document: The image, by id. Default: the active image.
        path: Where: an Opal Studio file (.opal is added unless it is there), by its absolute path; not the file of another image open.
        overwrite: Write over a file already there (otherwise that is refused). Default: false.
        history: Keep the image's undo history in the file (the History panel's Save in file), as it then goes on to do. Default: the image's choice.
        """
    def export(self, *, document: int | None = None, path: str | os.PathLike[str], width: float | str | Expr | None = None, height: float | str | Expr | None = None, unit: Literal["px", "pt", "pc", "in", "ft", "yd", "mm", "cm", "m"] = "px", overwrite: bool = False, sixteen_bit: bool | None = None, quality: int | str | Expr | None = None, metadata: Literal["all", "no place", "copyright", "none"] | None = None) -> Any:
        """Save a flattened copy as PNG or JPEG.

        document: The image, by id. Default: the active image.
        path: Where: a .png, .jpg or .jpeg file (whose extension chooses the format), by its absolute path.
        width: The width written. From 1.0 to 300000.0 pixels. Default: the canvas's, or in proportion to the height given.
        height: The height written. From 1.0 to 300000.0 pixels. Default: the canvas's, or in proportion to the width given.
        unit: What the lengths given as plain numbers are in: pixels, points, picas, inches, feet, yards, millimeters, centimeters or meters, converted at the image's resolution. A length can also be given as text with a unit of its own: "8.5in", "21 cm". Default: "px".
        overwrite: Write over a file already there (otherwise that is refused). Default: false.
        sixteen_bit: For a PNG: 16 bits a channel rather than 8. Default: the preference.
        quality: For a JPEG: its quality. From 1 to 100. Default: the preference.
        metadata: What of the image's metadata (the EXIF, IPTC and XMP its file had) goes into the file: all; all but where it was taken and serial numbers; only who made it, its copyright and how to reach them; or none. Default: the preference.
        """
    def close(self, *, document: int | None = None, discard: bool = False) -> Any:
        """Close the image.

        document: The image, by id. Default: the active image.
        discard: Close it even with unsaved changes, losing them. Default: false.
        """
    def undo(self, *, document: int | None = None) -> Any:
        """Take back the last action.

        document: The image, by id. Default: the active image.
        """
    def redo(self, *, document: int | None = None) -> Any:
        """Repeat the action you undid.

        document: The image, by id. Default: the active image.
        """
    def cut(self, *, document: int | None = None, layers: list[int] | None = None) -> Any:
        """Copy what is selected on the selected layers, then erase it.

        document: The image, by id. Default: the active image.
        layers: The layers, by id: what it acts on, which leaves the layers selected as they are (select_layers chooses those). Default: the selected layers.
        """
    def copy(self, *, document: int | None = None, layers: list[int] | None = None) -> Any:
        """Copy the selected layers, as they look, to the clipboard.

        document: The image, by id. Default: the active image.
        layers: The layers, by id: what it acts on, which leaves the layers selected as they are (select_layers chooses those). Default: the selected layers.
        """
    def copy_merged(self, *, document: int | None = None) -> Any:
        """Copy everything visible within the canvas to the clipboard.

        document: The image, by id. Default: the active image.
        """
    def paste(self, *, document: int | None = None, x: float | str | Expr | None = None, y: float | str | Expr | None = None, width: float | str | Expr | None = None, height: float | str | Expr | None = None, angle: float | str | Expr | None = None, fit: Literal["stretch", "inside", "cover", "shrink"] = "stretch", anchor: Literal["top-left", "top", "top-right", "left", "center", "right", "bottom-left", "bottom", "bottom-right"] = "top-left", from_layer: int | None = None, from_anchor: Literal["top-left", "top", "top-right", "left", "center", "right", "bottom-left", "bottom", "bottom-right"] = "top-left", into_active: bool = False, layer: int | None = None, above: int | None = None, unit: Literal["px", "pt", "pc", "in", "ft", "yd", "mm", "cm", "m"] = "px") -> Any:
        """Paste the image on the clipboard, then place and size it. The box is applied at once: it starts at the image's own size, centered on the canvas (never shrunk to fit it, whatever the preference: fit says how to fit it), then takes the numbers given. Answers with the layer it went onto (layer) and where its box ended (box: x and y of its anchor point, from the point x and y count from; its width and height; its angle, in degrees clockwise); with no image open, with the new image (document) it made.

        document: The image, by id. Default: the active image; with none open, the paste becomes a new image.
        x: Where the box's anchor point (its top-left corner, unless anchor says) goes, across from the point from_layer and from_anchor give (the canvas's top-left corner, unless they say). From -10000000.0 to 10000000.0 pixels. Default: centered on the canvas.
        y: Where the box's anchor point (its top-left corner, unless anchor says) goes, down from the point from_layer and from_anchor give (the canvas's top-left corner, unless they say). From -10000000.0 to 10000000.0 pixels. Default: centered on the canvas.
        width: The box's width. From 0.01 to 1000000.0 pixels. Default: in proportion to the height given, or the image's own width, never shrunk to the canvas unless fit says.
        height: The box's height. From 0.01 to 1000000.0 pixels. Default: in proportion to the width given, or the image's own height, never shrunk to the canvas unless fit says.
        angle: The box's angle, in degrees clockwise, about its anchor point. From -360.0 to 360.0 degrees. Default: as it is.
        fit: How the box takes width and height, given both: stretch, to exactly them (along its own sides, turned as it is); inside, its proportions kept, fitted as it is turned inside the rectangle they make on the canvas (placed by its anchor point at x and y), centered on it; cover, its proportions kept, covering that rectangle, centered on it; shrink, as inside but never enlarged (a box that fits already is only centered on it). Given neither, inside, cover and shrink fit it to the canvas instead (placed so, if x and y are given), as the box's Fit and Fill buttons do; stretch leaves it as it is. Default: "stretch".
        anchor: Which point of the box x and y give, and what a size or angle given scales and turns it about (a rectangle given with width and height is placed by its same point). Default: "top-left".
        from_layer: A layer x and y count from (from a point of the bounds of what it holds, as from_anchor says), rather than from the canvas. Held where it is when the call begins (a layer moved counts from where it was). The layers placed remember x and y counted so, plain numbers too (as they remember expressions naming the image): once that layer has moved, reapply_placement puts them where they say again. Default: the canvas.
        from_anchor: Which point of the canvas (or of from_layer) x and y count from. Default: "top-left".
        into_active: Draw it into the pixels of the active layer (a plain, unlocked one), or of the one layer names, rather than onto a new layer. Default: false.
        layer: With into_active, the layer it is drawn into (a plain, unlocked one), by id, rather than the active one; which leaves the layers selected as they are. Default: the active layer.
        above: Unless into_active, the layer the new one goes just above (above the locked group that layer is in, if it is in one), by id, rather than the active one; which leaves the layers selected as they are, the new one not among them. Default: the active layer (the top, with none active).
        unit: What the lengths given as plain numbers are in: pixels, points, picas, inches, feet, yards, millimeters, centimeters or meters, converted at the image's resolution. A length can also be given as text with a unit of its own: "8.5in", "21 cm". Default: "px".
        """
    def paste_in_place(self, *, document: int | None = None, x: float | str | Expr | None = None, y: float | str | Expr | None = None, width: float | str | Expr | None = None, height: float | str | Expr | None = None, angle: float | str | Expr | None = None, fit: Literal["stretch", "inside", "cover", "shrink"] = "stretch", anchor: Literal["top-left", "top", "top-right", "left", "center", "right", "bottom-left", "bottom", "bottom-right"] = "top-left", from_layer: int | None = None, from_anchor: Literal["top-left", "top", "top-right", "left", "center", "right", "bottom-left", "bottom", "bottom-right"] = "top-left", into_active: bool = False, layer: int | None = None, above: int | None = None, unit: Literal["px", "pt", "pc", "in", "ft", "yd", "mm", "cm", "m"] = "px") -> Any:
        """Paste where the copy came from. The box is applied at once: it starts at the image's own size, where it was copied from (a copy made in Opal Studio; anything else at the canvas's top-left corner), then takes the numbers given. Answers with the layer it went onto (layer) and where its box ended (box: x and y of its anchor point, from the point x and y count from; its width and height; its angle, in degrees clockwise); with no image open, with the new image (document) it made.

        document: The image, by id. Default: the active image; with none open, the paste becomes a new image.
        x: Where the box's anchor point (its top-left corner, unless anchor says) goes, across from the point from_layer and from_anchor give (the canvas's top-left corner, unless they say). From -10000000.0 to 10000000.0 pixels. Default: where the copy came from (one made in Opal Studio), else the canvas's left edge.
        y: Where the box's anchor point (its top-left corner, unless anchor says) goes, down from the point from_layer and from_anchor give (the canvas's top-left corner, unless they say). From -10000000.0 to 10000000.0 pixels. Default: where the copy came from (one made in Opal Studio), else the canvas's top edge.
        width: The box's width. From 0.01 to 1000000.0 pixels. Default: in proportion to the height given, or the image's own width, never shrunk to the canvas unless fit says.
        height: The box's height. From 0.01 to 1000000.0 pixels. Default: in proportion to the width given, or the image's own height, never shrunk to the canvas unless fit says.
        angle: The box's angle, in degrees clockwise, about its anchor point. From -360.0 to 360.0 degrees. Default: as it is.
        fit: How the box takes width and height, given both: stretch, to exactly them (along its own sides, turned as it is); inside, its proportions kept, fitted as it is turned inside the rectangle they make on the canvas (placed by its anchor point at x and y), centered on it; cover, its proportions kept, covering that rectangle, centered on it; shrink, as inside but never enlarged (a box that fits already is only centered on it). Given neither, inside, cover and shrink fit it to the canvas instead (placed so, if x and y are given), as the box's Fit and Fill buttons do; stretch leaves it as it is. Default: "stretch".
        anchor: Which point of the box x and y give, and what a size or angle given scales and turns it about (a rectangle given with width and height is placed by its same point). Default: "top-left".
        from_layer: A layer x and y count from (from a point of the bounds of what it holds, as from_anchor says), rather than from the canvas. Held where it is when the call begins (a layer moved counts from where it was). The layers placed remember x and y counted so, plain numbers too (as they remember expressions naming the image): once that layer has moved, reapply_placement puts them where they say again. Default: the canvas.
        from_anchor: Which point of the canvas (or of from_layer) x and y count from. Default: "top-left".
        into_active: Draw it into the pixels of the active layer (a plain, unlocked one), or of the one layer names, rather than onto a new layer. Default: false.
        layer: With into_active, the layer it is drawn into (a plain, unlocked one), by id, rather than the active one; which leaves the layers selected as they are. Default: the active layer.
        above: Unless into_active, the layer the new one goes just above (above the locked group that layer is in, if it is in one), by id, rather than the active one; which leaves the layers selected as they are, the new one not among them. Default: the active layer (the top, with none active).
        unit: What the lengths given as plain numbers are in: pixels, points, picas, inches, feet, yards, millimeters, centimeters or meters, converted at the image's resolution. A length can also be given as text with a unit of its own: "8.5in", "21 cm". Default: "px".
        """
    def place(self, *, document: int | None = None, path: str | os.PathLike[str], name: str | None = None, print_size: bool | None = None, x: float | str | Expr | None = None, y: float | str | Expr | None = None, width: float | str | Expr | None = None, height: float | str | Expr | None = None, angle: float | str | Expr | None = None, fit: Literal["stretch", "inside", "cover", "shrink"] = "stretch", anchor: Literal["top-left", "top", "top-right", "left", "center", "right", "bottom-left", "bottom", "bottom-right"] = "top-left", from_layer: int | None = None, from_anchor: Literal["top-left", "top", "top-right", "left", "center", "right", "bottom-left", "bottom", "bottom-right"] = "top-left", into_active: bool = False, layer: int | None = None, above: int | None = None, unit: Literal["px", "pt", "pc", "in", "ft", "yd", "mm", "cm", "m"] = "px") -> Any:
        """Place an image file into this image, then position and size it. The box is applied at once: it starts at the file's own size (its print size, if print_size says), centered on the canvas, never shrunk to fit it, whatever the preference (Transform › Shrink large pastes to fit): fit says how to fit it. Then it takes the numbers given. Answers with the layer it went onto (layer) and where its box ended (box: x and y of its anchor point, from the point x and y count from; its width and height; its angle, in degrees clockwise).

        document: The image, by id. Default: the active image.
        path: The image file, a PNG or a JPEG, by its absolute path.
        name: The new layer's name. Default: the file's name.
        print_size: Scale the file by its resolution against the image's, so it prints as large as it did (before a width or height given), rather than place it pixel for pixel. A file that does not say its resolution is placed pixel for pixel either way. Default: the preference (Transform › Place at the file's print size).
        x: Where the box's anchor point (its top-left corner, unless anchor says) goes, across from the point from_layer and from_anchor give (the canvas's top-left corner, unless they say). From -10000000.0 to 10000000.0 pixels. Default: centered on the canvas.
        y: Where the box's anchor point (its top-left corner, unless anchor says) goes, down from the point from_layer and from_anchor give (the canvas's top-left corner, unless they say). From -10000000.0 to 10000000.0 pixels. Default: centered on the canvas.
        width: The box's width. From 0.01 to 1000000.0 pixels. Default: in proportion to the height given, or the file's own width (its print width, if print_size says), never shrunk to the canvas unless fit says.
        height: The box's height. From 0.01 to 1000000.0 pixels. Default: in proportion to the width given, or the file's own height (its print height, if print_size says), never shrunk to the canvas unless fit says.
        angle: The box's angle, in degrees clockwise, about its anchor point. From -360.0 to 360.0 degrees. Default: as it is.
        fit: How the box takes width and height, given both: stretch, to exactly them (along its own sides, turned as it is); inside, its proportions kept, fitted as it is turned inside the rectangle they make on the canvas (placed by its anchor point at x and y), centered on it; cover, its proportions kept, covering that rectangle, centered on it; shrink, as inside but never enlarged (a box that fits already is only centered on it). Given neither, inside, cover and shrink fit it to the canvas instead (placed so, if x and y are given), as the box's Fit and Fill buttons do; stretch leaves it as it is. Default: "stretch".
        anchor: Which point of the box x and y give, and what a size or angle given scales and turns it about (a rectangle given with width and height is placed by its same point). Default: "top-left".
        from_layer: A layer x and y count from (from a point of the bounds of what it holds, as from_anchor says), rather than from the canvas. Held where it is when the call begins (a layer moved counts from where it was). The layers placed remember x and y counted so, plain numbers too (as they remember expressions naming the image): once that layer has moved, reapply_placement puts them where they say again. Default: the canvas.
        from_anchor: Which point of the canvas (or of from_layer) x and y count from. Default: "top-left".
        into_active: Draw it into the pixels of the active layer (a plain, unlocked one), or of the one layer names, rather than onto a new layer. Default: false.
        layer: With into_active, the layer it is drawn into (a plain, unlocked one), by id, rather than the active one; which leaves the layers selected as they are. Default: the active layer.
        above: Unless into_active, the layer the new one goes just above (above the locked group that layer is in, if it is in one), by id, rather than the active one; which leaves the layers selected as they are, the new one not among them. Default: the active layer (the top, with none active).
        unit: What the lengths given as plain numbers are in: pixels, points, picas, inches, feet, yards, millimeters, centimeters or meters, converted at the image's resolution. A length can also be given as text with a unit of its own: "8.5in", "21 cm". Default: "px".
        """
    def open_as_layers(self, *, paths: str | os.PathLike[str] | Sequence[str | os.PathLike[str]], above: int | None = None) -> Any:
        """Open image files as layers of this image, one each.

        paths: The files, PNG or JPEG, by their absolute paths, the first the lowest layer: into the active image, or a new one if none is open.
        above: The layer they go just above (above the locked group that layer is in, if it is in one), by id, rather than the active one, in the active image; which leaves the layers selected as they are, the new ones not among them. Default: the active layer (the top, with none active).
        """
    def transform(self, *, document: int | None = None, layers: list[int] | None = None, x: float | str | Expr | None = None, y: float | str | Expr | None = None, width: float | str | Expr | None = None, height: float | str | Expr | None = None, angle: float | str | Expr | None = None, fit: Literal["stretch", "inside", "cover", "shrink"] = "stretch", anchor: Literal["top-left", "top", "top-right", "left", "center", "right", "bottom-left", "bottom", "bottom-right"] = "top-left", from_layer: int | None = None, from_anchor: Literal["top-left", "top", "top-right", "left", "center", "right", "bottom-left", "bottom", "bottom-right"] = "top-left", unit: Literal["px", "pt", "pc", "in", "ft", "yd", "mm", "cm", "m"] = "px") -> Any:
        """Move, scale and rotate the selected layers with a box. The box is applied at once. Answers with the layers (layers) and where its box ended (box: x and y of its anchor point, from the point x and y count from; its width and height; its angle, in degrees clockwise).

        document: The image, by id. Default: the active image.
        layers: The layers, by id: what it acts on, which leaves the layers selected as they are (select_layers chooses those). Default: the selected layers.
        x: Where the box's anchor point (its top-left corner, unless anchor says) goes, across from the point from_layer and from_anchor give (the canvas's top-left corner, unless they say). From -10000000.0 to 10000000.0 pixels. Default: where the box is.
        y: Where the box's anchor point (its top-left corner, unless anchor says) goes, down from the point from_layer and from_anchor give (the canvas's top-left corner, unless they say). From -10000000.0 to 10000000.0 pixels. Default: where the box is.
        width: The box's width. From 0.01 to 1000000.0 pixels. Default: in proportion to the height given, or as it is.
        height: The box's height. From 0.01 to 1000000.0 pixels. Default: in proportion to the width given, or as it is.
        angle: The box's angle, in degrees clockwise, about its anchor point. From -360.0 to 360.0 degrees. Default: as it is.
        fit: How the box takes width and height, given both: stretch, to exactly them (along its own sides, turned as it is); inside, its proportions kept, fitted as it is turned inside the rectangle they make on the canvas (placed by its anchor point at x and y), centered on it; cover, its proportions kept, covering that rectangle, centered on it; shrink, as inside but never enlarged (a box that fits already is only centered on it). Given neither, inside, cover and shrink fit it to the canvas instead (placed so, if x and y are given), as the box's Fit and Fill buttons do; stretch leaves it as it is. Default: "stretch".
        anchor: Which point of the box x and y give, and what a size or angle given scales and turns it about (a rectangle given with width and height is placed by its same point). Default: "top-left".
        from_layer: A layer x and y count from (from a point of the bounds of what it holds, as from_anchor says), rather than from the canvas. Held where it is when the call begins (a layer moved counts from where it was). The layers placed remember x and y counted so, plain numbers too (as they remember expressions naming the image): once that layer has moved, reapply_placement puts them where they say again. Default: the canvas.
        from_anchor: Which point of the canvas (or of from_layer) x and y count from. Default: "top-left".
        unit: What the lengths given as plain numbers are in: pixels, points, picas, inches, feet, yards, millimeters, centimeters or meters, converted at the image's resolution. A length can also be given as text with a unit of its own: "8.5in", "21 cm". Default: "px".
        """
    def transform_again(self, *, document: int | None = None, layers: list[int] | None = None) -> Any:
        """Do to the selected layers what the last Transform did.

        document: The image, by id. Default: the active image.
        layers: The layers, by id: what it acts on, which leaves the layers selected as they are (select_layers chooses those). Default: the selected layers.
        """
    def transform_again_copy(self, *, document: int | None = None, layers: list[int] | None = None) -> Any:
        """Copy the selected layers and do to the copies what the last Transform did.

        document: The image, by id. Default: the active image.
        layers: The layers, by id: what it acts on, which leaves the layers selected as they are (select_layers chooses those). Default: the selected layers.
        """
    def reapply_placement(self, *, document: int | None = None, layer: int | None = None) -> Any:
        """Place the active layer again as what it was placed by says, now.

        document: The image, by id. Default: the active image.
        layer: The layer, by id: what it acts on, which leaves the layers selected as they are (select_layers chooses those). Default: the active layer.
        """
    def reapply_all_placements(self, *, document: int | None = None) -> Any:
        """Place every layer placed by expressions, or from another layer, again, as they say now.

        document: The image, by id. Default: the active image.
        """
    def new_layer(self, *, document: int | None = None, name: str | None = None, above: int | None = None) -> Any:
        """Add an empty layer above the active one.

        document: The image, by id. Default: the active image.
        name: Its name. Default: a numbered one.
        above: The layer it goes just above (above the locked group that layer is in, if it is in one), by id, rather than the active one; which leaves the layers selected as they are, the new one not among them. Default: the active layer (the top, with none active).
        """
    def new_group(self, *, document: int | None = None, name: str | None = None, above: int | None = None) -> Any:
        """Add a group to hold layers.

        document: The image, by id. Default: the active image.
        name: Its name. Default: a numbered one.
        above: The layer it goes just above (above the locked group that layer is in, if it is in one), by id, rather than the active one; which leaves the layers selected as they are, the new one not among them. Default: the active layer (the top, with none active).
        """
    def duplicate(self, *, document: int | None = None, layers: list[int] | None = None) -> Any:
        """Copy the selected layers.

        document: The image, by id. Default: the active image.
        layers: The layers, by id: what it acts on, which leaves the layers selected as they are (select_layers chooses those). Default: the selected layers.
        """
    def layer_via_copy(self, *, document: int | None = None, layers: list[int] | None = None) -> Any:
        """Put what is selected on the selected layers on a layer of its own (Ctrl+J).

        document: The image, by id. Default: the active image.
        layers: The layers, by id: what it acts on, which leaves the layers selected as they are (select_layers chooses those). Default: the selected layers.
        """
    def layer_via_cut(self, *, document: int | None = None, layers: list[int] | None = None) -> Any:
        """Move what is selected on the selected layers onto a layer of its own.

        document: The image, by id. Default: the active image.
        layers: The layers, by id: what it acts on, which leaves the layers selected as they are (select_layers chooses those). Default: the selected layers.
        """
    def group_layers(self, *, document: int | None = None, layers: list[int] | None = None) -> Any:
        """Put the selected layers into a new group.

        document: The image, by id. Default: the active image.
        layers: The layers, by id: what it acts on, which leaves the layers selected as they are (select_layers chooses those). Default: the selected layers.
        """
    def delete_layer(self, *, document: int | None = None, layers: list[int] | None = None) -> Any:
        """Remove the selected layers.

        document: The image, by id. Default: the active image.
        layers: The layers, by id: what it acts on, which leaves the layers selected as they are (select_layers chooses those). Default: the selected layers.
        """
    def move_up(self, *, document: int | None = None, layer: int | None = None) -> Any:
        """Move the active layer one place up.

        document: The image, by id. Default: the active image.
        layer: The layer, by id: what it acts on, which leaves the layers selected as they are (select_layers chooses those). Default: the active layer.
        """
    def move_down(self, *, document: int | None = None, layer: int | None = None) -> Any:
        """Move the active layer one place down.

        document: The image, by id. Default: the active image.
        layer: The layer, by id: what it acts on, which leaves the layers selected as they are (select_layers chooses those). Default: the active layer.
        """
    def bring_to_front(self, *, document: int | None = None, layers: list[int] | None = None) -> Any:
        """Move the selected layers to the top of their group.

        document: The image, by id. Default: the active image.
        layers: The layers, by id: what it acts on, which leaves the layers selected as they are (select_layers chooses those). Default: the selected layers.
        """
    def send_to_back(self, *, document: int | None = None, layers: list[int] | None = None) -> Any:
        """Move the selected layers to the bottom of their group.

        document: The image, by id. Default: the active image.
        layers: The layers, by id: what it acts on, which leaves the layers selected as they are (select_layers chooses those). Default: the selected layers.
        """
    def reverse_layers(self, *, document: int | None = None, layers: list[int] | None = None) -> Any:
        """Turn the selected layers' order round.

        document: The image, by id. Default: the active image.
        layers: The layers, by id: what it acts on, which leaves the layers selected as they are (select_layers chooses those). Default: the selected layers.
        """
    def select_all_layers(self, *, document: int | None = None) -> Any:
        """Select every layer.

        document: The image, by id. Default: the active image.
        """
    def deselect_layers(self, *, document: int | None = None) -> Any:
        """Select no layer.

        document: The image, by id. Default: the active image.
        """
    def align_left(self, *, document: int | None = None, layers: list[int] | None = None, to: Literal["layers", "canvas", "selection", "key"] = "layers") -> Any:
        """Line the selected layers' left edges up.

        document: The image, by id. Default: the active image.
        layers: The layers, by id, the first the key they line up to with `to` key: what it acts on, which leaves the layers the user has selected as they are. Default: the selected layers, the active one the key.
        to: What they line up with, or spread across: the box round them (aligning one, the canvas; distributing, among themselves, the outermost two staying), the canvas, the box round what is selected, or the active layer (the first given), which stays. Default: "layers".
        """
    def align_horizontal_centers(self, *, document: int | None = None, layers: list[int] | None = None, to: Literal["layers", "canvas", "selection", "key"] = "layers") -> Any:
        """Line the selected layers' centers up on a vertical line.

        document: The image, by id. Default: the active image.
        layers: The layers, by id, the first the key they line up to with `to` key: what it acts on, which leaves the layers the user has selected as they are. Default: the selected layers, the active one the key.
        to: What they line up with, or spread across: the box round them (aligning one, the canvas; distributing, among themselves, the outermost two staying), the canvas, the box round what is selected, or the active layer (the first given), which stays. Default: "layers".
        """
    def align_right(self, *, document: int | None = None, layers: list[int] | None = None, to: Literal["layers", "canvas", "selection", "key"] = "layers") -> Any:
        """Line the selected layers' right edges up.

        document: The image, by id. Default: the active image.
        layers: The layers, by id, the first the key they line up to with `to` key: what it acts on, which leaves the layers the user has selected as they are. Default: the selected layers, the active one the key.
        to: What they line up with, or spread across: the box round them (aligning one, the canvas; distributing, among themselves, the outermost two staying), the canvas, the box round what is selected, or the active layer (the first given), which stays. Default: "layers".
        """
    def align_top(self, *, document: int | None = None, layers: list[int] | None = None, to: Literal["layers", "canvas", "selection", "key"] = "layers") -> Any:
        """Line the selected layers' top edges up.

        document: The image, by id. Default: the active image.
        layers: The layers, by id, the first the key they line up to with `to` key: what it acts on, which leaves the layers the user has selected as they are. Default: the selected layers, the active one the key.
        to: What they line up with, or spread across: the box round them (aligning one, the canvas; distributing, among themselves, the outermost two staying), the canvas, the box round what is selected, or the active layer (the first given), which stays. Default: "layers".
        """
    def align_vertical_centers(self, *, document: int | None = None, layers: list[int] | None = None, to: Literal["layers", "canvas", "selection", "key"] = "layers") -> Any:
        """Line the selected layers' centers up on a horizontal line.

        document: The image, by id. Default: the active image.
        layers: The layers, by id, the first the key they line up to with `to` key: what it acts on, which leaves the layers the user has selected as they are. Default: the selected layers, the active one the key.
        to: What they line up with, or spread across: the box round them (aligning one, the canvas; distributing, among themselves, the outermost two staying), the canvas, the box round what is selected, or the active layer (the first given), which stays. Default: "layers".
        """
    def align_bottom(self, *, document: int | None = None, layers: list[int] | None = None, to: Literal["layers", "canvas", "selection", "key"] = "layers") -> Any:
        """Line the selected layers' bottom edges up.

        document: The image, by id. Default: the active image.
        layers: The layers, by id, the first the key they line up to with `to` key: what it acts on, which leaves the layers the user has selected as they are. Default: the selected layers, the active one the key.
        to: What they line up with, or spread across: the box round them (aligning one, the canvas; distributing, among themselves, the outermost two staying), the canvas, the box round what is selected, or the active layer (the first given), which stays. Default: "layers".
        """
    def distribute_horizontal_centers(self, *, document: int | None = None, layers: list[int] | None = None, to: Literal["layers", "canvas", "selection", "key"] = "layers") -> Any:
        """Space the selected layers' centers evenly from side to side.

        document: The image, by id. Default: the active image.
        layers: The layers, by id, the first the key they line up to with `to` key: what it acts on, which leaves the layers the user has selected as they are. Default: the selected layers, the active one the key.
        to: What they line up with, or spread across: the box round them (aligning one, the canvas; distributing, among themselves, the outermost two staying), the canvas, the box round what is selected, or the active layer (the first given), which stays. Default: "layers".
        """
    def distribute_vertical_centers(self, *, document: int | None = None, layers: list[int] | None = None, to: Literal["layers", "canvas", "selection", "key"] = "layers") -> Any:
        """Space the selected layers' centers evenly from top to bottom.

        document: The image, by id. Default: the active image.
        layers: The layers, by id, the first the key they line up to with `to` key: what it acts on, which leaves the layers the user has selected as they are. Default: the selected layers, the active one the key.
        to: What they line up with, or spread across: the box round them (aligning one, the canvas; distributing, among themselves, the outermost two staying), the canvas, the box round what is selected, or the active layer (the first given), which stays. Default: "layers".
        """
    def distribute_horizontal_space(self, *, document: int | None = None, layers: list[int] | None = None, to: Literal["layers", "canvas", "selection", "key"] = "layers") -> Any:
        """Make the gaps between the selected layers, side to side, all alike.

        document: The image, by id. Default: the active image.
        layers: The layers, by id, the first the key they line up to with `to` key: what it acts on, which leaves the layers the user has selected as they are. Default: the selected layers, the active one the key.
        to: What they line up with, or spread across: the box round them (aligning one, the canvas; distributing, among themselves, the outermost two staying), the canvas, the box round what is selected, or the active layer (the first given), which stays. Default: "layers".
        """
    def distribute_vertical_space(self, *, document: int | None = None, layers: list[int] | None = None, to: Literal["layers", "canvas", "selection", "key"] = "layers") -> Any:
        """Make the gaps between the selected layers, top to bottom, all alike.

        document: The image, by id. Default: the active image.
        layers: The layers, by id, the first the key they line up to with `to` key: what it acts on, which leaves the layers the user has selected as they are. Default: the selected layers, the active one the key.
        to: What they line up with, or spread across: the box round them (aligning one, the canvas; distributing, among themselves, the outermost two staying), the canvas, the box round what is selected, or the active layer (the first given), which stays. Default: "layers".
        """
    def merge_down(self, *, document: int | None = None, layer: int | None = None) -> Any:
        """Combine the active layer with the layer below it.

        document: The image, by id. Default: the active image.
        layer: The layer, by id: what it acts on, which leaves the layers selected as they are (select_layers chooses those). Default: the active layer.
        """
    def merge_selected(self, *, document: int | None = None, layers: list[int] | None = None) -> Any:
        """Combine the selected layers into one.

        document: The image, by id. Default: the active image.
        layers: The layers, by id: what it acts on, which leaves the layers selected as they are (select_layers chooses those). Default: the selected layers.
        """
    def merge_visible(self, *, document: int | None = None) -> Any:
        """Combine every visible layer into one.

        document: The image, by id. Default: the active image.
        """
    def merge_group(self, *, document: int | None = None, layer: int | None = None) -> Any:
        """Turn the active group into one pixel layer.

        document: The image, by id. Default: the active image.
        layer: The layer, by id: what it acts on, which leaves the layers selected as they are (select_layers chooses those). Default: the active layer.
        """
    def stamp_visible(self, *, document: int | None = None, above: int | None = None) -> Any:
        """Add a layer holding everything visible, combined.

        document: The image, by id. Default: the active image.
        above: The layer the stamp goes above, by id, rather than the active one: just above it, or above the outermost group holding it (the stamp goes in no group); which leaves the layers selected as they are, the stamp not among them. Default: the active layer (the top, with none active).
        """
    def flatten(self, *, document: int | None = None) -> Any:
        """Combine all visible layers into one.

        document: The image, by id. Default: the active image.
        """
    def rasterize(self, *, document: int | None = None, layers: list[int] | None = None) -> Any:
        """Turn the selected layers' images into plain pixels.

        document: The image, by id. Default: the active image.
        layers: The layers, by id: what it acts on, which leaves the layers selected as they are (select_layers chooses those). Default: the selected layers.
        """
    def defringe(self, *, document: int | None = None, layers: list[int] | None = None, width: int | str | Expr = 1) -> Any:
        """Give the selected layers' edge pixels the colour of the pixels further in.

        document: The image, by id. Default: the active image.
        layers: The layers, by id: what it acts on, which leaves the layers selected as they are (select_layers chooses those). Default: the selected layers.
        width: How close to transparency (in pixels, diagonals one) an edge pixel is to be given the colour of those further in. From 1 to 200. Default: 1.
        """
    def remove_black_matte(self, *, document: int | None = None, layers: list[int] | None = None) -> Any:
        """Take black back out of the selected layers' partly transparent edge pixels.

        document: The image, by id. Default: the active image.
        layers: The layers, by id: what it acts on, which leaves the layers selected as they are (select_layers chooses those). Default: the selected layers.
        """
    def remove_white_matte(self, *, document: int | None = None, layers: list[int] | None = None) -> Any:
        """Take white back out of the selected layers' partly transparent edge pixels.

        document: The image, by id. Default: the active image.
        layers: The layers, by id: what it acts on, which leaves the layers selected as they are (select_layers chooses those). Default: the selected layers.
        """
    def select_all(self, *, document: int | None = None) -> Any:
        """Select the whole canvas.

        document: The image, by id. Default: the active image.
        """
    def deselect(self, *, document: int | None = None) -> Any:
        """Select nothing.

        document: The image, by id. Default: the active image.
        """
    def reselect(self, *, document: int | None = None) -> Any:
        """Select again what was selected when you last deselected.

        document: The image, by id. Default: the active image.
        """
    def invert_selection(self, *, document: int | None = None) -> Any:
        """Select what is not selected, and nothing of what is.

        document: The image, by id. Default: the active image.
        """
    def select_layer_pixels(self, *, document: int | None = None, layer: int | None = None, combine: Literal["replace", "add", "subtract", "intersect"] = "replace") -> Any:
        """Select the active layer's pixels, each as much as it is opaque.

        document: The image, by id. Default: the active image.
        layer: The layer, by id: what it acts on, which leaves the layers selected as they are (select_layers chooses those). Default: the active layer.
        combine: How it combines with what is selected: in its place, added to it, taken away from it, or keeping only what is in both. Default: "replace".
        """
    def select_subject(self, *, document: int | None = None, combine: Literal["replace", "add", "subtract", "intersect"] | None = None) -> Any:
        """Select the main subject of the picture, found by a model run on this computer. With something selected it looks within it, as in the window, unless combine says otherwise: the model then sees only the rectangle round what is selected, at its full input size, which gives finer edges on a large picture. Answers once the model has run, with what is selected then, as the selection query tells it.

        document: The image, by id. Default: the active image.
        combine: How it combines with what is selected: in its place, added to it, taken away from it, or keeping only what is in both. With intersect, the model looks only within the rectangle round what is selected, which it then sees at its full input size (finer edges on a large picture), and keeps what is in both. Default: intersect if something is selected, as Select Subject in the window looks within it; else replace.
        """
    def clear(self, *, document: int | None = None, layers: list[int] | None = None) -> Any:
        """Erase what is selected on the selected layers.

        document: The image, by id. Default: the active image.
        layers: The layers, by id: what it acts on, which leaves the layers selected as they are (select_layers chooses those). Default: the selected layers.
        """
    def crop_to_selection(self, *, document: int | None = None) -> Any:
        """Make the canvas the rectangle round the selection.

        document: The image, by id. Default: the active image.
        """
    def grow_selection(self, *, document: int | None = None, by: float | str | Expr, corners: Literal["round", "square", "diamond"] = "round", unit: Literal["px", "pt", "pc", "in", "ft", "yd", "mm", "cm", "m"] = "px") -> Any:
        """Grow the selection by a distance, or shrink it.

        document: The image, by id. Default: the active image.
        by: How far the outline moves out; less than 0, in. From -1000.0 to 1000.0 pixels.
        corners: How its corners grow: round, square, or to a point as a diamond's. Default: "round".
        unit: What the lengths given as plain numbers are in: pixels, points, picas, inches, feet, yards, millimeters, centimeters or meters, converted at the image's resolution. A length can also be given as text with a unit of its own: "8.5in", "21 cm". Default: "px".
        """
    def feather_selection(self, *, document: int | None = None, width: float | str | Expr, side: Literal["inward", "outward", "centered"] = "centered", falloff: Literal["gaussian", "linear"] | dict[str, Any] = "gaussian", unit: Literal["px", "pt", "pc", "in", "ft", "yd", "mm", "cm", "m"] = "px") -> Any:
        """Soften the selection's edge over a width.

        document: The image, by id. Default: the active image.
        width: How wide the falloff from fully selected to not at all is. From 0.0 to 1000.0 pixels.
        side: Where the falloff lies: inside the outline, outside it, or half each way. Default: "centered".
        falloff: "gaussian" (as a Gaussian blur's edge), "linear" (straight), or a curve of its own, {"custom": {"points": [[x, y], ...]}}: x across the falloff from its outer edge (0) to its inner (1), y how selected a pixel there is (0 to 1), joined smoothly unless "interpolation" says "linear" or "spline". Default: "gaussian".
        unit: What the lengths given as plain numbers are in: pixels, points, picas, inches, feet, yards, millimeters, centimeters or meters, converted at the image's resolution. A length can also be given as text with a unit of its own: "8.5in", "21 cm". Default: "px".
        """
    def smooth_selection(self, *, document: int | None = None, radius: float | str | Expr, unit: Literal["px", "pt", "pc", "in", "ft", "yd", "mm", "cm", "m"] = "px") -> Any:
        """Smooth the selection's outline over a radius.

        document: The image, by id. Default: the active image.
        radius: Pinholes, notches, specks and spurs narrower than twice it go, and corners round to it. From 0.0 to 1000.0 pixels.
        unit: What the lengths given as plain numbers are in: pixels, points, picas, inches, feet, yards, millimeters, centimeters or meters, converted at the image's resolution. A length can also be given as text with a unit of its own: "8.5in", "21 cm". Default: "px".
        """
    def border_selection(self, *, document: int | None = None, width: float | str | Expr, side: Literal["inward", "outward", "centered"] = "centered", unit: Literal["px", "pt", "pc", "in", "ft", "yd", "mm", "cm", "m"] = "px") -> Any:
        """Select a band along the selection's outline.

        document: The image, by id. Default: the active image.
        width: How wide the band along the outline is. From 0.0 to 1000.0 pixels.
        side: Where the band lies: inside the outline, outside it, or half each way. Default: "centered".
        unit: What the lengths given as plain numbers are in: pixels, points, picas, inches, feet, yards, millimeters, centimeters or meters, converted at the image's resolution. A length can also be given as text with a unit of its own: "8.5in", "21 cm". Default: "px".
        """
    def transform_selection(self, *, document: int | None = None, x: float | str | Expr | None = None, y: float | str | Expr | None = None, width: float | str | Expr | None = None, height: float | str | Expr | None = None, angle: float | str | Expr | None = None, fit: Literal["stretch", "inside", "cover", "shrink"] = "stretch", anchor: Literal["top-left", "top", "top-right", "left", "center", "right", "bottom-left", "bottom", "bottom-right"] = "top-left", from_layer: int | None = None, from_anchor: Literal["top-left", "top", "top-right", "left", "center", "right", "bottom-left", "bottom", "bottom-right"] = "top-left", unit: Literal["px", "pt", "pc", "in", "ft", "yd", "mm", "cm", "m"] = "px") -> Any:
        """Move, size or turn the selection itself in a box.

        document: The image, by id. Default: the active image.
        x: Where the box's anchor point (its top-left corner, unless anchor says) goes, across from the point from_layer and from_anchor give (the canvas's top-left corner, unless they say). From -10000000.0 to 10000000.0 pixels. Default: where the box is.
        y: Where the box's anchor point (its top-left corner, unless anchor says) goes, down from the point from_layer and from_anchor give (the canvas's top-left corner, unless they say). From -10000000.0 to 10000000.0 pixels. Default: where the box is.
        width: The box's width. From 0.01 to 1000000.0 pixels. Default: in proportion to the height given, or as it is.
        height: The box's height. From 0.01 to 1000000.0 pixels. Default: in proportion to the width given, or as it is.
        angle: The box's angle, in degrees clockwise, about its anchor point. From -360.0 to 360.0 degrees. Default: as it is.
        fit: How the box takes width and height, given both: stretch, to exactly them (along its own sides, turned as it is); inside, its proportions kept, fitted as it is turned inside the rectangle they make on the canvas (placed by its anchor point at x and y), centered on it; cover, its proportions kept, covering that rectangle, centered on it; shrink, as inside but never enlarged (a box that fits already is only centered on it). Given neither, inside, cover and shrink fit it to the canvas instead (placed so, if x and y are given), as the box's Fit and Fill buttons do; stretch leaves it as it is. Default: "stretch".
        anchor: Which point of the box x and y give, and what a size or angle given scales and turns it about (a rectangle given with width and height is placed by its same point). Default: "top-left".
        from_layer: A layer x and y count from (from a point of the bounds of what it holds, as from_anchor says), rather than from the canvas. Held where it is when the call begins (a layer moved counts from where it was). The layers placed remember x and y counted so, plain numbers too (as they remember expressions naming the image): once that layer has moved, reapply_placement puts them where they say again. Default: the canvas.
        from_anchor: Which point of the canvas (or of from_layer) x and y count from. Default: "top-left".
        unit: What the lengths given as plain numbers are in: pixels, points, picas, inches, feet, yards, millimeters, centimeters or meters, converted at the image's resolution. A length can also be given as text with a unit of its own: "8.5in", "21 cm". Default: "px".
        """
    def save_selection(self, *, document: int | None = None, name: str) -> Any:
        """Keep what is selected under a name, to load back.

        document: The image, by id. Default: the active image.
        name: The name it is saved under: a selection saved under it already (whatever the case of its letters) is replaced.
        """
    def load_selection(self, *, document: int | None = None, name: str, combine: Literal["replace", "add", "subtract", "intersect"] = "replace", invert: bool = False) -> Any:
        """Select a saved selection again, or combine it with what is selected.

        document: The image, by id. Default: the active image.
        name: The selection saved in the image under this name (whatever the case of its letters).
        combine: How it combines with what is selected: in its place, added to it, taken away from it, or keeping only what is in both. Default: "replace".
        invert: Invert it first: what it does not select, before it combines. Default: false.
        """
    def crop_to_content(self, *, document: int | None = None) -> Any:
        """Shrink (or grow) the canvas to fit what the visible layers hold.

        document: The image, by id. Default: the active image.
        """
    def trim(self, *, document: int | None = None, based_on: Literal["transparent", "top_left", "bottom_right"] = "transparent", tolerance: float | str | Expr = 0, top: bool = True, bottom: bool = True, left: bool = True, right: bool = True) -> Any:
        """Cut the canvas in to the content, by transparency or the colour of a corner.

        document: The image, by id. Default: the active image.
        based_on: What the border is: transparent pixels, or the colour of the top-left or bottom-right pixel. Default: "transparent".
        tolerance: How far a pixel may differ from the border and be border still: the largest difference of a channel (alpha included), from 0 to 255, in 8-bit sRGB terms. From 0.0 to 255.0. Default: 0.
        top: Trim the top. Default: true.
        bottom: Trim the bottom. Default: true.
        left: Trim the left. Default: true.
        right: Trim the right. Default: true.
        """
    def reveal_all(self, *, document: int | None = None) -> Any:
        """Grow the canvas to show everything its layers hold, hidden ones too.

        document: The image, by id. Default: the active image.
        """
    def resize_image(self, *, document: int | None = None, width: float | str | Expr | None = None, height: float | str | Expr | None = None, resolution: float | str | Expr | None = None, unit: Literal["px", "pt", "pc", "in", "ft", "yd", "mm", "cm", "m"] = "px", resample: bool | None = None) -> Any:
        """Change the image's size, scaling everything in it.

        document: The image, by id. Default: the active image.
        width: The new width. From 1.0 to 300000.0 pixels. Default: the canvas's, or in proportion to the height given.
        height: The new height. From 1.0 to 300000.0 pixels. Default: the canvas's, or in proportion to the width given.
        resolution: The new resolution, in pixels per inch, which lengths in other units than pixels are converted at. Given without a size, it changes no pixels: only how large they print. From 0.01 to 1000000.0. Default: the image's.
        unit: What the lengths given as plain numbers are in: pixels, points, picas, inches, feet, yards, millimeters, centimeters or meters, converted at the image's resolution. A length can also be given as text with a unit of its own: "8.5in", "21 cm". Default: "px".
        resample: Resample the pixel layers now (smaller, but enlarging again later cannot bring their detail back), rather than keep their pixels and draw them at the new size. Default: the preference.
        """
    def resize_canvas(self, *, document: int | None = None, width: float | str | Expr | None = None, height: float | str | Expr | None = None, anchor: Literal["top-left", "top", "top-right", "left", "center", "right", "bottom-left", "bottom", "bottom-right"] | None = None, left: float | str | Expr | None = None, top: float | str | Expr | None = None, right: float | str | Expr | None = None, bottom: float | str | Expr | None = None, unit: Literal["px", "pt", "pc", "in", "ft", "yd", "mm", "cm", "m"] = "px") -> Any:
        """Change the canvas's size without scaling what is on it.

        document: The image, by id. Default: the active image.
        width: The new width. From 1.0 to 300000.0 pixels. Default: the canvas's.
        height: The new height. From 1.0 to 300000.0 pixels. Default: the canvas's.
        anchor: Where the old canvas sits in the new. Default: the center.
        left: How much to add on that side, rather than give a new size (a negative length cuts it). From -300000.0 to 300000.0 pixels. Default: none: the width and height say.
        top: How much to add on that side, rather than give a new size (a negative length cuts it). From -300000.0 to 300000.0 pixels. Default: none: the width and height say.
        right: How much to add on that side, rather than give a new size (a negative length cuts it). From -300000.0 to 300000.0 pixels. Default: none: the width and height say.
        bottom: How much to add on that side, rather than give a new size (a negative length cuts it). From -300000.0 to 300000.0 pixels. Default: none: the width and height say.
        unit: What the lengths given as plain numbers are in: pixels, points, picas, inches, feet, yards, millimeters, centimeters or meters, converted at the image's resolution. A length can also be given as text with a unit of its own: "8.5in", "21 cm". Default: "px".
        """
    def rotate_cw(self, *, document: int | None = None) -> Any:
        """Turn the whole image a quarter turn clockwise.

        document: The image, by id. Default: the active image.
        """
    def rotate_ccw(self, *, document: int | None = None) -> Any:
        """Turn the whole image a quarter turn counterclockwise.

        document: The image, by id. Default: the active image.
        """
    def rotate180(self, *, document: int | None = None) -> Any:
        """Turn the whole image upside down.

        document: The image, by id. Default: the active image.
        """
    def rotate_by(self, *, document: int | None = None, degrees: float | str | Expr, grow: bool = True) -> Any:
        """Turn the whole image by any angle.

        document: The image, by id. Default: the active image.
        degrees: The angle, clockwise. From -360.0 to 360.0 degrees.
        grow: Grow the canvas so that nothing is cut off. Default: true.
        """
    def straighten(self, *, document: int | None = None, crop: bool | None = None) -> Any:
        """Turn the image so the line measured is level, or plumb.

        document: The image, by id. Default: the active image.
        crop: Crop the turned image to the largest rectangle of its shape within what was there; false grows the canvas to hold all of it. Default: the Measure tool's Crop when straightening.
        """
    def straighten_layers(self, *, document: int | None = None, layers: list[int] | None = None) -> Any:
        """Turn the selected layers so the line measured is level, or plumb.

        document: The image, by id. Default: the active image.
        layers: The layers, by id: what it acts on, which leaves the layers selected as they are (select_layers chooses those). Default: the selected layers.
        """
    def clear_measurement(self, *, document: int | None = None) -> Any:
        """Remove the line the Measure tool measured.

        document: The image, by id. Default: the active image.
        """
    def clear_color_samplers(self, *, document: int | None = None) -> Any:
        """Remove every color sampler from the image.

        document: The image, by id. Default: the active image.
        """
    def reset_colors(self) -> Any:
        """Make the primary color black and the secondary white."""
    def swap_colors(self) -> Any:
        """Swap the primary and secondary colors."""
    def fill_primary(self, *, document: int | None = None, layer: int | None = None) -> Any:
        """Fill what is selected on the active layer with the primary color.

        document: The image, by id. Default: the active image.
        layer: The layer, by id: what it acts on, which leaves the layers selected as they are (select_layers chooses those). Default: the active layer.
        """
    def fill_secondary(self, *, document: int | None = None, layer: int | None = None) -> Any:
        """Fill what is selected on the active layer with the secondary color.

        document: The image, by id. Default: the active image.
        layer: The layer, by id: what it acts on, which leaves the layers selected as they are (select_layers chooses those). Default: the active layer.
        """
    def flip_horizontal(self, *, document: int | None = None) -> Any:
        """Mirror the whole image left to right.

        document: The image, by id. Default: the active image.
        """
    def flip_vertical(self, *, document: int | None = None) -> Any:
        """Mirror the whole image top to bottom.

        document: The image, by id. Default: the active image.
        """
    def toggle_visible(self, *, document: int | None = None, layers: list[int] | None = None, visible: bool | None = None) -> Any:
        """Show or hide the active layer. Here it acts on the layers given, or else on the selected ones: each shown or hidden as visible says, or else the opposite of what it is, all as one step of history (none if nothing changes). Answers with the layers it acted on (layers).

        document: The image, by id. Default: the active image.
        layers: The layers, by id: what it acts on, which leaves the layers selected as they are (select_layers chooses those). Default: the selected layers.
        visible: Shown, or hidden. Default: each the opposite of what it is.
        """
    def toggle_lock(self, *, document: int | None = None, layers: list[int] | None = None, locked: bool | None = None) -> Any:
        """Protect the active layer from changes. Here it acts on the layers given, or else on the selected ones: each locked or not as locked says, or else the opposite of what it is, all as one step of history (none if nothing changes). Answers with the layers it acted on (layers).

        document: The image, by id. Default: the active image.
        layers: The layers, by id: what it acts on, which leaves the layers selected as they are (select_layers chooses those). Default: the selected layers.
        locked: Locked, or not. Default: each the opposite of what it is.
        """
    def rename(self, *, document: int | None = None, layer: int | None = None, name: str) -> Any:
        """Give the active layer a new name.

        document: The image, by id. Default: the active image.
        layer: The layer, by id: what it acts on, which leaves the layers selected as they are (select_layers chooses those). Default: the active layer.
        name: Its new name.
        """
    def metadata(self, *, document: int | None = None) -> Any:
        """What an image's file said of it besides its pixels (EXIF, IPTC, XMP), kept with it: description (as File Info edits it: title, caption, creators, email, website, copyright, copyright_status (copyrighted, public domain or unknown), copyright_url, keywords), capture (as File Info shows it, label by label), exif (IFD by IFD: image, exif, gps, interop, thumbnail; each tag by its name, or 0xNNNN if it has none: text as text, numbers as numbers, a fraction worked out), iptc (each dataset by record:number, as 2:120 for the caption, a list of texts) and xmp (each property by prefix:name, or {namespace}name for a namespace with no usual prefix: text, a list, {language: text} for an alternative, {field: value} for a structure).

        document: The image, by id. Default: the active image.
        """
    def file_metadata(self, *, path: str | os.PathLike[str]) -> Any:
        """An image file's metadata, as the metadata query tells it, read without opening its image: a JPEG's, a PNG's, or an Opal Studio file's.

        path: The file, by its absolute path.
        """
    def selection(self, *, document: int | None = None) -> Any:
        """What is selected in an image: the rectangle round it, as [x, y, width, height] from the canvas's corner (null if nothing is; "unbounded" where it reaches past every edge, inverted or feathered along a curve whose outer end is above 0), and the steps that made it, in order: shapes (rectangles and ellipses, by their middle, size and angle, and how each combines), inversions, grow steps (by, corners), feather steps (width, side, falloff), smooth steps (radius) and border steps (width, side), as grow_selection, feather_selection, smooth_selection and border_selection take them, and masks (a "mask" step is, as its of says, a layer's pixels, from select_layer_pixels; the subject a model found, from select_subject; an object pointed at, from select_object; the pixels like one, from magic_wand; what the steps before it came to, carried pixel by pixel by Rotate, Flip or Resize Image, which could not carry them exactly; or a saved selection, combined by load_selection; it gives no numbers, only how it combines), and outlines (their start and segments, lines and curves, from select_outline or the outline tool). select_all, deselect, reselect, invert_selection, select_layer_pixels, select_subject, select_object and magic_wand answer with it too.

        document: The image, by id. Default: the active image.
        """
    def color_samplers(self, *, document: int | None = None) -> Any:
        """What an image's color samplers read, in order (numbered from 1, as the Info panel numbers them): each one's pixel, from the canvas's corner, and its colour (as color_at tells one), averaged over the Color Sampler tool's sample size, as the image shows (with an edit in progress, as it would leave it) and, while that differs, before (as the image is without it).

        document: The image, by id. Default: the active image.
        """
    def color_at(self, *, document: int | None = None, x: int | str | Expr, y: int | str | Expr, size: Literal["1", "3", "5", "11", "31", "51", "101"] = "1", shown_as: Literal["srgb", "linear-srgb", "adobergb", "hsb", "hsl", "cmy", "lab", "lch", "oklab", "oklch", "xyz", "lms", "opponent", "hex"] = "srgb") -> Any:
        """The colour an image shows at a pixel, from the canvas's corner: linear (the image's own linear sRGB, not premultiplied: values past 0 to 1 for colours outside sRGB), alpha (0 to 1), srgb (0 to 255, rounded and clamped), hex, and values in the model asked for (as its channels count: sRGB 0 to 255, Lab's L* 0 to 100, a hue in degrees), with that model's id.

        document: The image, by id. Default: the active image.
        x: The pixel's column, from the canvas's left edge. From -10000000 to 10000000 pixels.
        y: The pixel's row, from the canvas's top edge. From -10000000 to 10000000 pixels.
        size: How many pixels a side the square averaged about it is. Default: "1".
        shown_as: How it shows its colour: in a colour model, or as sRGB's hex code. Default: "srgb".
        """
    def measurement(self, *, document: int | None = None) -> Any:
        """What is measured on an image (the Measure tool, or measure): start and end, from the canvas's corner, in pixels, as it is now (turned, flipped or resized with the image since); width and height (how far the end is from the start, across and down); length; angle (degrees counterclockwise from the right, as a protractor reads it); straightening (the turn, in degrees clockwise, that straighten makes: the least that makes the line level or plumb); and for a protractor, arm (its second arm's end), arm_length and between (the angle between the arms, 0 to 180). Null if nothing is measured.

        document: The image, by id. Default: the active image.
        """
    def saved_selections(self, *, document: int | None = None) -> Any:
        """The selections saved in an image (save_selection), in the order they were first saved: each one's name, the rectangle round what it selects (as the selection query tells it; if the image has been turned, flipped, resized or cropped since it was saved, the rectangle round that rectangle carried so, which may be larger than what load_selection then selects), its steps as they were when it was saved, and whether the image has changed since (load_selection carries it so).

        document: The image, by id. Default: the active image.
        """
    def documents(self) -> Any:
        """The images open: for each, its id, title, file, canvas size, whether it has unsaved changes, and whether saving keeps its history (history)."""
    def layers(self, *, document: int | None = None) -> Any:
        """An image's layers, top first: for each, its id (layer), name, kind (pixels; objects, as an image with pixels of its own, placed, pasted or transformed; or group), whether it is shown (visible) and locked, its opacity (0 to 1), whether it is selected, its bounds (the rectangle round what it holds, [x, y, width, height] from the canvas's top-left corner, as expressions and aligning measure it: round its pixels, or round an image's box as it lies; for a group, round all inside it; null if it holds nothing), for a layer holding one image of its own its box (x and y of the box's top-left corner from the canvas's, its width and height along its own sides, its angle in degrees clockwise, and whether it is mirrored), and the layers inside a group (layers).

        document: The image, by id. Default: the active image.
        """
    def image(self, *, document: int | None = None, layer: int | None = None, x: int | str | Expr = 0, y: int | str | Expr = 0, width: int | str | Expr | None = None, height: int | str | Expr | None = None, max_side: int | str | Expr = 1024, selection: Literal["none", "outline", "overlay", "mask"] = "none") -> Any:
        """What an image shows (or one of its layers alone), all of its canvas or a rectangle of it, as a PNG scaled down to fit a size (never enlarged), what is selected shown if asked: its bytes in base64 (png), its width and height, the rectangle of the canvas it shows (region: [x, y, width, height] from the canvas's top-left corner), and how many of its pixels a pixel of the canvas is, across and down (scale: [sx, sy], which differ only by the rounding of its sides), so that its pixel px, py shows the canvas at x + px / sx, y + py / sy.

        document: The image, by id. Default: the active image.
        layer: One layer alone, by id: as if shown, at full opacity. Default: the image as shown, all its visible layers together.
        x: The rectangle's left edge, in pixels from the canvas's. From -300000 to 600000 pixels. Default: 0.
        y: The rectangle's top edge, in pixels from the canvas's. From -300000 to 600000 pixels. Default: 0.
        width: The rectangle's width, in pixels. From 1 to 300000 pixels. Default: to the canvas's right edge.
        height: The rectangle's height, in pixels. From 1 to 300000 pixels. Default: to the canvas's bottom edge.
        max_side: The most pixels it may be across or down: a larger rectangle is scaled down to it, a smaller one shown pixel for pixel (never enlarged), so a small rectangle shows its part of the canvas in full detail. From 16 to 8192 pixels. Default: 1024.
        selection: How what is selected shows: not at all; its outline (where pixels are at least half selected) drawn over the picture as a line of black and white dashes; the picture tinted red where it is not selected, less where partly (as View › Selection Overlay shows it); or the selection alone, as a grey picture: white where wholly selected, black where not, grey where partly. Default: "none".
        """
    def history(self, *, document: int | None = None) -> Any:
        """An image's history, a tree: each state kept (its id, what made it, when, the state before it and those after, the one redo goes to), the state it is in, the one last saved, and how many states were dropped to keep within the memory the history may use.

        document: The image, by id. Default: the active image.
        """
    def preferences(self) -> Any:
        """Every preference: for each, its key, label, section, help, value and default, and what it takes (its range or choices). set_preference changes them."""
    def colors(self) -> Any:
        """The colors the painting tools paint with: primary and secondary, each [red, green, blue, alpha], sRGB, 0 to 255."""
    def models(self) -> Any:
        """The AI models the editor may download and run (none comes with it): each one's id (model), name, task (what it is for, as "Select Subject"), about (what it is good at), bytes (its size), license (name, allows: what it lets you do, in a few words, url: where its text is, and commercial: whether it allows commercial use), source (where it comes from), gated (for a model Hugging Face gives only to an account let in, the page where it is let in, else null), downloaded (whether it is there to run), begun (bytes a download stopped or cut off left, which the next goes on from), downloading (bytes come so far of a download under way, else null) and chosen (whether its task runs it: Preferences › AI models)."""
    def set_metadata(self, *, document: int | None = None, changes: Any) -> Any:
        """Changes an image's metadata (see the metadata query) as one step of history, as File Info does, and answers with all of it as the metadata query does. Export writes it as its metadata setting says.

        document: The image, by id. Default: the active image.
        changes: What to change, as the metadata query tells it: description (the fields given; those not given kept), exif ({ifd: {tag: value}}), iptc ({"record:number": text or texts}) and xmp ({key: value}); null removes what it names. The description is written to XMP, IPTC and EXIF alike, as File Info writes it; the rest as given, and where another part holds the same (an IPTC dataset XMP holds too, as the city or the date created; EXIF's ImageDescription, Artist and Copyright), changed there too, unless the changes change that as well.
        """
    def set_file_metadata(self, *, path: str | os.PathLike[str], changes: Any) -> Any:
        """Rewrites a JPEG's or PNG's metadata in place, its image data untouched (not decoded, nor encoded again: no quality lost), and answers with all of it as file_metadata does. How a folder of photographs has its capture times shifted, or its captions filled in, without opening them. A part the file has that Opal Studio could not read (XMP no XML reader takes, say) is not written over: a change to it is refused, the file left as it is.

        path: The file, by its absolute path.
        changes: What to change, as set_metadata takes it.
        """
    def measure(self, *, document: int | None = None, points: list[tuple[float, float]]) -> Any:
        """Measures on an image as the Measure tool does, between points from the canvas's corner: two, a line from the first to the second; three, a protractor's second arm too, from the first to the third. What is measured stays until the next measure, and goes with the image turned or resized; straighten and straighten_layers use it. Answers as the measurement query does.

        document: The image, by id. Default: the active image.
        points: The line's start and end, and a protractor's second arm's end if it has one, each [x, y] in pixels from the canvas's top-left corner.
        """
    def add_color_sampler(self, *, document: int | None = None, x: int | str | Expr, y: int | str | Expr, shown_as: Literal["srgb", "linear-srgb", "adobergb", "hsb", "hsl", "cmy", "lab", "lch", "oklab", "oklch", "xyz", "lms", "opponent", "hex"] | None = None) -> Any:
        """Pins a color sampler on an image, as the Color Sampler tool does (ten at most): the pixel it samples, from the canvas's corner, which must be on the canvas. Answers as the color_samplers query does.

        document: The image, by id. Default: the active image.
        x: The pixel's column, from the canvas's left edge. From -10000000 to 10000000 pixels.
        y: The pixel's row, from the canvas's top edge. From -10000000 to 10000000 pixels.
        shown_as: How it shows its colour: in a colour model, or as sRGB's hex code. Default: the Color Sampler tool's New samplers show.
        """
    def move_color_sampler(self, *, document: int | None = None, number: int | str | Expr, x: int | str | Expr | None = None, y: int | str | Expr | None = None, shown_as: Literal["srgb", "linear-srgb", "adobergb", "hsb", "hsl", "cmy", "lab", "lch", "oklab", "oklch", "xyz", "lms", "opponent", "hex"] | None = None) -> Any:
        """Moves an image's color sampler to another pixel, or changes how it shows its colour. Answers as the color_samplers query does.

        document: The image, by id. Default: the active image.
        number: Which sampler, numbered from 1, as the color_samplers query and the Info panel number them. From 1 to 10.
        x: The pixel's column, from the canvas's left edge. From -10000000 to 10000000 pixels. Default: where it is.
        y: The pixel's row, from the canvas's top edge. From -10000000 to 10000000 pixels. Default: where it is.
        shown_as: How it shows its colour: in a colour model, or as sRGB's hex code. Default: as it shows it.
        """
    def delete_color_sampler(self, *, document: int | None = None, number: int | str | Expr) -> Any:
        """Removes one of an image's color samplers; those after it are numbered one less. Answers as the color_samplers query does.

        document: The image, by id. Default: the active image.
        number: Which sampler, numbered from 1, as the color_samplers query and the Info panel number them. From 1 to 10.
        """
    def select_outline(self, *, document: int | None = None, points: list[tuple[float, float]] | None = None, outline: dict[str, Any] | None = None, combine: Literal["replace", "add", "subtract", "intersect"] = "replace", smooth: bool | None = None) -> Any:
        """Selects what an outline encloses, as the outline tool does: points joined by straight sides, or an outline with curves, as the selection query tells one; the last point back to the first (a loop crossing itself selects each of its lobes). Give points or outline, one of them. Answers with what is selected then, as the selection query does.

        document: The image, by id. Default: the active image.
        points: The outline's points, in order, each [x, y] in pixels from the canvas's top-left corner, joined by straight sides. Default: outline, given instead.
        outline: The outline, as the selection query tells an outline step: its start [x, y]; its segments, each a line ({"kind": "line", "to": [x, y]}) or a curve ({"kind": "curve", "c1": [x, y], "c2": [x, y], "to": [x, y]}, pulled toward c1 and c2); and, if wanted, how its line goes through each point (joins: "sharp", "smooth" or "symmetric", one for each, its start first), and its symmetry (symmetry: {"order": copies round, "mirror": true or false, "center": [x, y], "angle": the axis's, in degrees clockwise from up}; then start and segments are one slice, not closed, which its copies complete). In pixels from the canvas's top-left corner. Default: points, given instead.
        combine: How it combines with what is selected: in its place, added to it, taken away from it, or keeping only what is in both. Default: "replace".
        smooth: Select a pixel the outline crosses as much as it encloses it; else all or nothing, by the pixel's middle. Default: the outline tool's Smooth edges.
        """
    def delete_saved_selection(self, *, document: int | None = None, name: str) -> Any:
        """Deletes a selection saved in the image (as the Selection panel does), by its name. Answers with the selections saved then, as saved_selections tells them.

        document: The image, by id. Default: the active image.
        name: The selection saved in the image under this name (whatever the case of its letters).
        """
    def remove_selection_step(self, *, document: int | None = None, index: int | str | Expr) -> Any:
        """Takes a step away from the recipe of what is selected, by its number among the selection query's steps; the selection is worked out again from the rest (as the selection panel does). Answers with what is selected then.

        document: The image, by id. Default: the active image.
        index: Which step: its number among the selection query's steps, from 0. From 0 to 1048576.
        """
    def edit_selection_step(self, *, document: int | None = None, index: int | str | Expr, combine: Literal["replace", "add", "subtract", "intersect"] | None = None, outline: dict[str, Any] | None = None, by: float | str | Expr | None = None, corners: Literal["round", "square", "diamond"] | None = None, width: float | str | Expr | None = None, side: Literal["inward", "outward", "centered"] | None = None, falloff: Literal["gaussian", "linear"] | dict[str, Any] | None = None, radius: float | str | Expr | None = None, unit: Literal["px", "pt", "pc", "in", "ft", "yd", "mm", "cm", "m"] = "px") -> Any:
        """Changes a step of the recipe of what is selected, by its number among the selection query's steps: a shape's or a mask's combine; an outline's combine and outline (its points, curves and joins); a grow's by and corners; a feather's width, side and falloff; a smooth's radius; a border's width and side (what is not given stays as it is; what the step does not take is refused). The selection is worked out again with it changed (as the selection panel does). Answers with what is selected then.

        document: The image, by id. Default: the active image.
        index: Which step: its number among the selection query's steps, from 0. From 0 to 1048576.
        combine: A shape's, an outline's or a mask's: how it combines with the steps before it. Default: as it is.
        outline: An outline's: the outline it becomes, as select_outline takes one (its points, curves and joins, from the canvas's top-left corner; its smoothing as it was, unless it says). Default: as it is.
        by: A grow's: how far it grows the selection (shrinks it, less than 0). From -1000.0 to 1000.0 pixels. Default: as it is.
        corners: A grow's: how its corners grow. Default: as it is.
        width: A feather's or a border's: how wide its falloff or its band is. From 0.0 to 1000.0 pixels. Default: as it is.
        side: A feather's or a border's: on which side of the outline it lies. Default: as it is.
        falloff: A feather's: the shape of its falloff, as feather_selection takes it. Default: as it is.
        radius: A smooth's: the radius it smooths over. From 0.0 to 1000.0 pixels. Default: as it is.
        unit: What the lengths given as plain numbers are in: pixels, points, picas, inches, feet, yards, millimeters, centimeters or meters, converted at the image's resolution. A length can also be given as text with a unit of its own: "8.5in", "21 cm". Default: "px".
        """
    def select_rectangle(self, *, document: int | None = None, x: float | str | Expr | None = None, y: float | str | Expr | None = None, width: float | str | Expr | None = None, height: float | str | Expr | None = None, angle: float | str | Expr = 0, combine: Literal["replace", "add", "subtract", "intersect"] = "replace", smooth: bool | None = None, anchor: Literal["top-left", "top", "top-right", "left", "center", "right", "bottom-left", "bottom", "bottom-right"] = "top-left", from_layer: int | None = None, from_anchor: Literal["top-left", "top", "top-right", "left", "center", "right", "bottom-left", "bottom", "bottom-right"] = "top-left", unit: Literal["px", "pt", "pc", "in", "ft", "yd", "mm", "cm", "m"] = "px") -> Any:
        """Selects a rectangle, which may be turned, as the Select tool's box numbers give it: the canvas, unless the numbers say otherwise. Answers with what is selected then, as the selection query does.

        document: The image, by id. Default: the active image.
        x: Where the shape's anchor point is (of the rectangle round an ellipse), across from the point from_layer and from_anchor give (the canvas's top-left corner, unless they say). From -10000000.0 to 10000000.0 pixels. Default: where that point of the canvas is.
        y: Where the shape's anchor point is, down from the point from_layer and from_anchor give (the canvas's top-left corner, unless they say). From -10000000.0 to 10000000.0 pixels. Default: where that point of the canvas is.
        width: The shape's width (an ellipse's across). From 0.01 to 10000000.0 pixels. Default: the canvas's.
        height: The shape's height. From 0.01 to 10000000.0 pixels. Default: the canvas's.
        angle: How far the shape is turned, in degrees clockwise, about its anchor point. From -360.0 to 360.0 degrees. Default: 0.
        combine: How it combines with what is selected: in its place, added to it, taken away from it, or keeping only what is in both. Default: "replace".
        smooth: Select a pixel its edge crosses as much as the shape covers it; else all or nothing, by the pixel's middle. Default: the Select tool's Smooth edges.
        anchor: Which point of the shape (of the rectangle round an ellipse) x and y give, and what the angle turns it about. Default: "top-left".
        from_layer: A layer x and y count from (from a point of the bounds of what it holds, as from_anchor says), rather than from the canvas. Held where it is when the call begins (a layer moved counts from where it was). The layers placed remember x and y counted so, plain numbers too (as they remember expressions naming the image): once that layer has moved, reapply_placement puts them where they say again. Default: the canvas.
        from_anchor: Which point of the canvas (or of from_layer) x and y count from. Default: "top-left".
        unit: What the lengths given as plain numbers are in: pixels, points, picas, inches, feet, yards, millimeters, centimeters or meters, converted at the image's resolution. A length can also be given as text with a unit of its own: "8.5in", "21 cm". Default: "px".
        """
    def select_ellipse(self, *, document: int | None = None, x: float | str | Expr | None = None, y: float | str | Expr | None = None, width: float | str | Expr | None = None, height: float | str | Expr | None = None, angle: float | str | Expr = 0, combine: Literal["replace", "add", "subtract", "intersect"] = "replace", smooth: bool | None = None, anchor: Literal["top-left", "top", "top-right", "left", "center", "right", "bottom-left", "bottom", "bottom-right"] = "top-left", from_layer: int | None = None, from_anchor: Literal["top-left", "top", "top-right", "left", "center", "right", "bottom-left", "bottom", "bottom-right"] = "top-left", unit: Literal["px", "pt", "pc", "in", "ft", "yd", "mm", "cm", "m"] = "px") -> Any:
        """Selects an ellipse, given by the rectangle round it (which may be turned), as the Select tool's box numbers give it: the one within the canvas, unless the numbers say otherwise. Answers with what is selected then, as the selection query does.

        document: The image, by id. Default: the active image.
        x: Where the shape's anchor point is (of the rectangle round an ellipse), across from the point from_layer and from_anchor give (the canvas's top-left corner, unless they say). From -10000000.0 to 10000000.0 pixels. Default: where that point of the canvas is.
        y: Where the shape's anchor point is, down from the point from_layer and from_anchor give (the canvas's top-left corner, unless they say). From -10000000.0 to 10000000.0 pixels. Default: where that point of the canvas is.
        width: The shape's width (an ellipse's across). From 0.01 to 10000000.0 pixels. Default: the canvas's.
        height: The shape's height. From 0.01 to 10000000.0 pixels. Default: the canvas's.
        angle: How far the shape is turned, in degrees clockwise, about its anchor point. From -360.0 to 360.0 degrees. Default: 0.
        combine: How it combines with what is selected: in its place, added to it, taken away from it, or keeping only what is in both. Default: "replace".
        smooth: Select a pixel its edge crosses as much as the shape covers it; else all or nothing, by the pixel's middle. Default: the Select tool's Smooth edges.
        anchor: Which point of the shape (of the rectangle round an ellipse) x and y give, and what the angle turns it about. Default: "top-left".
        from_layer: A layer x and y count from (from a point of the bounds of what it holds, as from_anchor says), rather than from the canvas. Held where it is when the call begins (a layer moved counts from where it was). The layers placed remember x and y counted so, plain numbers too (as they remember expressions naming the image): once that layer has moved, reapply_placement puts them where they say again. Default: the canvas.
        from_anchor: Which point of the canvas (or of from_layer) x and y count from. Default: "top-left".
        unit: What the lengths given as plain numbers are in: pixels, points, picas, inches, feet, yards, millimeters, centimeters or meters, converted at the image's resolution. A length can also be given as text with a unit of its own: "8.5in", "21 cm". Default: "px".
        """
    def crop(self, *, document: int | None = None, x: float | str | Expr | None = None, y: float | str | Expr | None = None, width: float | str | Expr | None = None, height: float | str | Expr | None = None, angle: float | str | Expr = 0, delete: bool | None = None, anchor: Literal["top-left", "top", "top-right", "left", "center", "right", "bottom-left", "bottom", "bottom-right"] = "top-left", from_layer: int | None = None, from_anchor: Literal["top-left", "top", "top-right", "left", "center", "right", "bottom-left", "bottom", "bottom-right"] = "top-left", unit: Literal["px", "pt", "pc", "in", "ft", "yd", "mm", "cm", "m"] = "px") -> Any:
        """Crops the image to a rectangle of its canvas, which may be turned: the canvas becomes the rectangle, and if it was turned, everything turns the other way, so its contents come out upright. Only the canvas moves (enlarging it again brings back what was cropped away), unless delete says.

        document: The image, by id. Default: the active image.
        x: Where the rectangle's anchor point is, across from the point from_layer and from_anchor give (the canvas's top-left corner, unless they say). From -10000000.0 to 10000000.0 pixels. Default: where that point of the canvas is.
        y: Where the rectangle's anchor point is, down from the point from_layer and from_anchor give (the canvas's top-left corner, unless they say). From -10000000.0 to 10000000.0 pixels. Default: where that point of the canvas is.
        width: The rectangle's width. From 1.0 to 300000.0 pixels. Default: the canvas's.
        height: The rectangle's height. From 1.0 to 300000.0 pixels. Default: the canvas's.
        angle: The rectangle's angle, in degrees clockwise, about its anchor point. From -360.0 to 360.0 degrees. Default: 0.
        delete: Remove the pixels outside the new canvas, rather than keep them for later. Default: the Crop tool's Delete cropped pixels.
        anchor: Which point of the rectangle x and y give, and what the angle turns it about. Default: "top-left".
        from_layer: A layer x and y count from (from a point of the bounds of what it holds, as from_anchor says), rather than from the canvas. Held where it is when the call begins (a layer moved counts from where it was). The layers placed remember x and y counted so, plain numbers too (as they remember expressions naming the image): once that layer has moved, reapply_placement puts them where they say again. Default: the canvas.
        from_anchor: Which point of the canvas (or of from_layer) x and y count from. Default: "top-left".
        unit: What the lengths given as plain numbers are in: pixels, points, picas, inches, feet, yards, millimeters, centimeters or meters, converted at the image's resolution. A length can also be given as text with a unit of its own: "8.5in", "21 cm". Default: "px".
        """
    def set_preference(self, *, key: str, value: Any | None = None) -> Any:
        """Changes a preference, as the Preferences window would, or puts it back to its default. Those of scripting (what runs scripts, who may connect) are changed in the Preferences window only.

        key: The preference, by its key (the preferences query lists them).
        value: Its new value: true or false, a number in its range, one of its choices, a color as [red, green, blue] or [red, green, blue, alpha] (0 to 255, sRGB), or text. Default: its default.
        """
    def set_layers(self, *, document: int | None = None, layers: list[int] | None = None, name: str | None = None, opacity: float | str | Expr | None = None, visible: bool | None = None, locked: bool | None = None) -> Any:
        """Changes layers' settings, as the Layers panel does: their name, opacity, whether they are shown, and whether they are locked; what is not given stays as it is. One step of history for all of it (none if nothing changes); which layers are selected stays as it is. The opacity of a locked layer, or of one in a locked group, is refused, as the panel's slider is, unless the same call unlocks what locks it. Answers with the layers, as the layers query tells them.

        document: The image, by id. Default: the active image.
        layers: The layers, by id: what it acts on, which leaves the layers selected as they are (select_layers chooses those). Default: the selected layers.
        name: Its new name (one layer's at a time). Default: as it is.
        opacity: How opaque each is, from 0 (not at all) to 1 (wholly), as the layers query tells it (the Layers panel shows it in percent). From 0.0 to 1.0. Default: as it is.
        visible: Shown, or hidden. Default: as it is.
        locked: Locked against changes, or not. Default: as it is.
        """
    def select_layers(self, *, document: int | None = None, layers: list[int], active: int | None = None) -> Any:
        """Selects layers in the Layers panel, as clicking them there does, one of them the active layer: the one paint, bucket_fill, magic_wand (sampling the layer), fill_primary, fill_secondary, a paste into_active and the commands given no layer act on, and new layers go above, when the call names none (layer, layers or above). Naming layers in a call leaves the selection as it is; this is how a script chooses it for the user. Not a step of history (no layer selection is). Answers with the layers selected and the active one.

        document: The image, by id. Default: the active image.
        layers: The layers to select, by id.
        active: Which of them is the active layer, by id. Default: the first given.
        """
    def move_layer(self, *, document: int | None = None, layer: int | None = None, above: int | None = None, below: int | None = None, into: int | None = None) -> Any:
        """Moves a layer in the stack, as dragging it in the Layers panel does: just above or just below another layer (into that one's group, if it is in one), or into a group, on top of what it holds. Give one of above, below and into. One step of history; refused when it would take the layer out of a locked group, put it into one, or put it inside itself. Which layers are selected stays as it is. Answers with the layer, the group it is in then (group: null at the top level) and where it is there (index, from 0 at the bottom).

        document: The image, by id. Default: the active image.
        layer: The layer to move, by id (a group moves with what it holds). Default: the active layer.
        above: The layer it goes just above, by id. Default: none: below or into says.
        below: The layer it goes just below, by id. Default: none: above or into says.
        into: The group it goes into, on top of what it holds, by id. Default: none: above or below says.
        """
    def set_colors(self, *, primary: Any | None = None, secondary: Any | None = None) -> Any:
        """Sets the colors the painting tools paint with, and answers with them as the colors query does.

        primary: [red, green, blue] or [red, green, blue, alpha], sRGB, 0 to 255. Default: as it is.
        secondary: As primary. Default: as it is.
        """
    def paint(self, *, document: int | None = None, layer: int | None = None, points: list[tuple[float, float]], erase: bool = False, size: float | str | Expr | None = None, hardness: float | str | Expr | None = None, opacity: float | str | Expr | None = None, flow: float | str | Expr | None = None, pencil: bool | None = None) -> Any:
        """Paints a stroke through points on the active layer (or the one named) with the primary color, as the Brush does (or erases, as the Eraser does): within the selection, if anything is selected; one history state. The tip as the tool's settings say, unless given.

        document: The image, by id. Default: the active image.
        layer: The layer, by id: what it acts on, which leaves the layers selected as they are (select_layers chooses those). Default: the active layer.
        points: The stroke's path, each [x, y] in pixels from the canvas's top-left corner: dabs of the tip along it, a single one for one point.
        erase: Erase to transparency, as the Eraser does, rather than paint. Default: false.
        size: The tip's diameter, in pixels. From 1.0 to 5000.0. Default: the tool's.
        hardness: How much of the tip, from its middle, is wholly paint, in percent. From 0.0 to 100.0. Default: the tool's.
        opacity: The most the stroke covers, in percent. From 1.0 to 100.0. Default: the tool's.
        flow: How much each dab adds, in percent. From 1.0 to 100.0. Default: the tool's.
        pencil: Each pixel painted or not, the edge hard (the Brush's Pencil variant). Default: the Brush's variant.
        """
    def bucket_fill(self, *, document: int | None = None, layer: int | None = None, x: float | str | Expr, y: float | str | Expr, tolerance: float | str | Expr | None = None, softness: float | str | Expr | None = None, contiguous: bool | None = None, sample: Literal["layer", "image"] | None = None, opacity: float | str | Expr | None = None) -> Any:
        """Fills what is like the pixel at x, y with the primary color, on the active layer (or the one named), as the Fill tool does: the pixels within the tolerance of its color wholly, those across the softness beyond it in part, joined to it or anywhere, on the canvas and within the selection. One history state.

        document: The image, by id. Default: the active image.
        layer: The layer, by id: what it acts on, which leaves the layers selected as they are (select_layers chooses those). Default: the active layer.
        x: The pixel's column, from the canvas's left edge. From -1.7976931348623157e+308 to 1.7976931348623157e+308.
        y: The pixel's row, from the canvas's top edge. From -1.7976931348623157e+308 to 1.7976931348623157e+308.
        tolerance: How far a color may be from the pixel's and match wholly, in percent of the way from black to white (or opaque to transparent), compared as the eye sees colors. From 0.0 to 100.0. Default: the Fill tool's.
        softness: How far beyond the tolerance a color still matches in part, less the farther it is, in percent; 0 makes the edge hard. From 0.0 to 100.0. Default: the Fill tool's.
        contiguous: Only what is joined to the pixel; false, every pixel like it. Default: the Fill tool's.
        sample: What decides which pixels are like it: the layer filled as it would show alone (a pasted image kept whole too), or the image as it shows. Default: the Fill tool's.
        opacity: How much the fill covers, in percent. From 1.0 to 100.0. Default: the Fill tool's.
        """
    def magic_wand(self, *, document: int | None = None, layer: int | None = None, x: float | str | Expr, y: float | str | Expr, tolerance: float | str | Expr | None = None, softness: float | str | Expr | None = None, contiguous: bool | None = None, sample: Literal["layer", "image"] | None = None, sample_size: float | str | Expr | None = None, combine: Literal["replace", "add", "subtract", "intersect"] = "replace") -> Any:
        """Selects the pixels like the one at x, y, as the Magic Wand does: those within the tolerance of its color wholly, those across the softness beyond it in part, joined to it or anywhere, judged by the active layer (or the one named) as it would show alone or by the image as it shows. Answers with what is selected then, as the selection query does.

        document: The image, by id. Default: the active image.
        layer: The layer judged by, by id, rather than the active one: naming it means sample "layer" (given with sample "image", the call is refused); which leaves the layers selected as they are. Default: the active layer.
        x: The pixel's column, from the canvas's left edge. From -1.7976931348623157e+308 to 1.7976931348623157e+308.
        y: The pixel's row, from the canvas's top edge. From -1.7976931348623157e+308 to 1.7976931348623157e+308.
        tolerance: How far a color may be from the pixel's and match wholly, in percent of the way from black to white (or opaque to transparent), compared as the eye sees colors. From 0.0 to 100.0. Default: the Magic Wand's.
        softness: How far beyond the tolerance a color still matches in part, less the farther it is, in percent; 0 makes the edge hard. From 0.0 to 100.0. Default: the Magic Wand's.
        contiguous: Only what is joined to the pixel; false, every pixel like it. Default: the Magic Wand's.
        sample: What decides which pixels are like it: the active layer (or the one named) as it would show alone, or the image as it shows. Default: the Magic Wand's; "layer" if a layer is named.
        sample_size: The color matched: the pixel's (1), or the mean of the 3 × 3, 5 × 5 or 11 × 11 pixels round it (3, 5, 11). From 1.0 to 11.0. Default: the Magic Wand's.
        combine: How it combines with what is selected: in its place, added to it, taken away from it, or keeping only what is in both. Default: "replace".
        """
    def select_object(self, *, document: int | None = None, points: list[tuple[float, float]] = [], outside: list[tuple[float, float]] = [], box: list[tuple[float, float]] | None = None, clean: float | str | Expr | None = None, combine: Literal["replace", "add", "subtract", "intersect"] = "replace") -> Any:
        """Selects the object pointed at, as the AI Object tool does: points in it, points out of it and a box round it (one of them at least), found by its model (Preferences › AI models; refused if it is not downloaded: download_model downloads it), its specks and pinholes cleaned up (never what is pointed at). The model looks at a square of the canvas round the box and points (given points alone, round them and the object as it finds it in the whole canvas first), with a margin round them, so that a small object in a large picture is seen at the model's full input size; the whole canvas when that square would be little smaller. Answers with what is selected then, and how sure the model is of it (sure, 0 to 1: below 0.5, unsure; points that disagree, or a box that does not hold them, confuse it), as the selection query does.

        document: The image, by id. Default: the active image.
        points: Points in the object, each [x, y] in pixels from the canvas's top-left corner. Default: [].
        outside: Points not in it (to tell it from what is beside it), each [x, y] as points are. Default: [].
        box: A box round it: two opposite corners, [[x, y], [x, y]], as points are. Default: none.
        clean: Specks of the object and pinholes in it smaller than this share of the picture the model looks at, in percent, are taken away (0 keeps all it found). From 0.0 to 5.0. Default: the AI Object tool's Clean up.
        combine: How it combines with what is selected: in its place, added to it, taken away from it, or keeping only what is in both. Default: "replace".
        """
    def download_model(self, *, model: Literal["birefnet-general", "birefnet-lite", "birefnet-portrait", "rmbg-2.0", "sam2.1-base-plus", "sam2.1-large", "sam2.1-small", "sam2.1-tiny"] | None = None) -> Any:
        """Downloads an AI model (see the models query: its size, and what its license allows, which downloading it agrees to), answering once it is in place (as the models query tells it), or why it is not; at once if it is there already. A download stopped or cut off before goes on from what came. One model downloads at a time: asked for another while one does, it is refused; for the same, it is answered when that one ends. Nothing downloads a model unless asked: select_subject refuses without its model. A gated model is downloaded with the user's Hugging Face token, kept in Preferences › AI models (scripts can neither see nor set it): refused without one.

        model: The model, by its id (the models query lists them). Default: the one Select Subject runs.
        """
    def delete_model(self, *, model: Literal["birefnet-general", "birefnet-lite", "birefnet-portrait", "rmbg-2.0", "sam2.1-base-plus", "sam2.1-large", "sam2.1-small", "sam2.1-tiny"] | None = None) -> Any:
        """Deletes an AI model from this computer, and what a download of it left: answers with the models query's account of it. Refused while it downloads.

        model: The model, by its id (the models query lists them). Default: the one Select Subject runs.
        """
    def begin_step(self, *, name: str) -> Any:
        """Begins a step of history: what the calls until end_step change in each image becomes one state, called name, which one undo takes back. A step begun inside another is part of it. One left open ends when the connection does, or, on a connection that is no script run (an assistant's), before a call that comes 10 minutes or more after the last.

        name: The step's name, as the History panel shows it.
        """
    def end_step(self) -> Any:
        """Ends the step begin_step began (the outermost, if they are inside one another)."""
