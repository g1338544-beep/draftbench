//! A design can be saved with `"draft2d"`: its 2D drafting page (layers, and lines, circles, arcs,
//! polylines, text, dimensions and hatches on them). Older designs have none and need no rewriting; the last
//! release refuses a design that has one (it reads the newer format number).
//! The page can also hold `"cam"`: milling and cutting operations on its shapes, with `"tools"` (the
//! tool library), `"machine"` and `"material"`.
//! An operation's `"kind"` is profile, pocket, drill, cut, turn, face, spot, chamfer, rough3d or
//! finish3d (the 3D ones cut the shown 3D model; `"angle"` sets their passes' direction).
//! Shapes can also be `ellipse` (c, major, ratio), `spline` (fit points) and `insert` (a placed
//! block: its name, at, scale, angle and its shapes); the page can hold `"blocks"` (name and
//! shapes) and `"dim_style"` (text, arrow, decimals, baseline). Dimensions can be `ordinate_x`,
//! `ordinate_y` and `leader`.
//! The page's `"stock"` (allowances or a fixed size) can say where the program's zero is:
//! `"zero_xy"` (auto, drawing, stock_centre, a stock corner, part_centre or custom), `"zero_z"`
//! (part_top, stock_top, stock_bottom or custom) and `"zero_at"` (the custom point); without them
//! the zero is the drawing's origin on the part's top.
