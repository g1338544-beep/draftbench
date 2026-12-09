//! A design can be saved with `"draft2d"`: its 2D drafting page (layers, and lines, circles, arcs,
//! polylines, text and dimensions on them). Older designs have none and need no rewriting; the last
//! release refuses a design that has one (it reads the newer format number).
//! The page can also hold `"cam"`: milling and cutting operations on its shapes.
