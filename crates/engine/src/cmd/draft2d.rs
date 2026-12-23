//! The 2D drafting page (`solidcraft_doc::draft2d`): drawing, editing and layers as commands, and
//! the page to and from DXF. Each change is one undo step. The 2D page in the UI, scripts and the
//! assistant all go through these.

use serde_json::{Value, json};
use solidcraft_doc::draft2d::{self, DimKind, Draft2d, DraftLayer, Shape};
use solidcraft_geom::Vec2;
use solidcraft_io::{DxfEntity, DxfLayer, DxfLinetype, DxfShape, Geom2};

use super::CommandSpec;
use crate::params::{bad, bool_, num, req_vec2, str_, vec2, vec2_list};
use crate::{EngineError, Result, Session};

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("draft2d.state", "2D Page", state).icon("list").noundo().doc_only().params(
        "→ page: the design's 2D page {layers: [{name, color, visible, locked, linetype}], current, entities: [{id, layer, color?, kind, …}]}, extents: [[x0,y0],[x1,y1]] | null",
    ),
    CommandSpec::new("draft2d.add", "Draw 2D", add).icon("line").doc_only().params(
        "shape or shapes: [{kind: line {a, b} | polyline {pts, closed?} | rectangle {p0, p1} | circle {c, r} | arc {c, r, start, end} (degrees, counter-clockwise) | arc3 {p0, p1, p2} (start, a point on it, end) | text {at, height, angle?, text} | dim {dim: horizontal|vertical|aligned|radius|diameter|angular, a, b, at, o? (the corner of an angular one), text?}}], layer?: name (default the current layer) → ids",
    ),
    CommandSpec::new("draft2d.delete", "Erase", delete).icon("delete").doc_only().params("ids: [entity ids] → removed"),
    CommandSpec::new("draft2d.transform", "Move / Copy / Rotate / Mirror / Scale", transform).icon("sketch_move").doc_only().params(
        "ids, and one of move: [dx, dy] | rotate: {center: [x,y], angle (degrees)} | mirror: {a: [x,y], b: [x,y]} | scale: {base: [x,y], factor}; copy?: bool (keep the originals; count?: copies one after another, default 1) → ids (the moved or new entities)",
    ),
    CommandSpec::new("draft2d.array", "Array", array).icon("pattern_rect").doc_only().params(
        "ids, and rows + cols + row_spacing + col_spacing (mm; a rectangular array) or polar: {center: [x, y], count, angle? (degrees to fill, default 360), rotate? (turn the copies, default true)} → ids of the copies",
    ),
    CommandSpec::new("draft2d.hatch", "Hatch", hatch).icon("boundary_fill").doc_only().params(
        "points: [[x, y], …] (one inside each area to fill; the smallest closed shape round it is the boundary and closed shapes inside it are islands), pattern?: ANSI31|ANSI37|LINE|SOLID (default ANSI31), scale? (default 1), angle? (degrees), layer? → ids",
    ),
    CommandSpec::new("draft2d.offset", "Offset", offset).icon("offset").doc_only().params("id, distance (mm), side: [x, y] (a point on the side to offset to) → id of the new entity"),
    CommandSpec::new("draft2d.trim", "Trim", trim).icon("trim").doc_only().params(
        "id, at: [x, y] (on the part to cut away): the part between the nearest crossings with every other shown entity goes; nothing crossing it erases it whole when erase_alone is true → removed, added",
    ),
    CommandSpec::new("draft2d.extend", "Extend", extend).icon("extend").doc_only().params("id (a line or an arc), at: [x, y] near the end to lengthen: it runs on to the nearest shown entity → id"),
    CommandSpec::new("draft2d.fillet", "Fillet", fillet).icon("sketch_fillet").doc_only().params(
        "a, b (two lines), at_a, at_b: [x, y] (on the parts that stay), radius (0 joins them in a sharp corner) → arc: id of the round (none for 0)",
    ),
    CommandSpec::new("draft2d.chamfer", "Chamfer 2D", chamfer).icon("sketch_chamfer").doc_only().params(
        "a, b (two lines), at_a, at_b: [x, y] (on the parts that stay), distance (on a), distance2? (on b, default the same) → line: id of the cut",
    ),
    CommandSpec::new("draft2d.explode", "Explode", explode).icon("sketch_break").doc_only().params("ids: polylines (rectangles) become separate lines, dimensions become lines → ids of the new entities"),
    CommandSpec::new("draft2d.break", "Break", break_cmd).icon("trim").doc_only().params(
        "id, a: [x, y], b?: [x, y] (default a): the part between the two points taken out (a circle keeps the arc from b counter-clockwise to a); one point splits a line, arc or open polyline in two → removed, added",
    ),
    CommandSpec::new("draft2d.join", "Join", join_cmd).icon("combine").doc_only().params(
        "ids: lines and open polylines that meet end to end become one polyline (a line when in one line; closed when the ends meet), arcs of one circle one arc or the circle → id, removed",
    ),
    CommandSpec::new("draft2d.lengthen", "Lengthen", lengthen_cmd).icon("extend").doc_only().params(
        "id, at: [x, y] (near the end to move), delta?: mm (negative shortens) | total?: mm: a line or arc made longer or shorter at that end → id",
    ),
    CommandSpec::new("draft2d.stretch", "Stretch", stretch_cmd).icon("move").doc_only().params(
        "lo, hi: [x, y] (the crossing box), by: [dx, dy], ids?: (default every editable entity): what is inside the box moves; lines, polylines and dimensions crossing it stretch → changed",
    ),
    CommandSpec::new("draft2d.dimstyle", "Dimension Style", dimstyle).icon("dimension").doc_only().params(
        "text?: mm (text height, default 3.5), arrow?: mm (default 3), decimals?: 0…6 (default 2), baseline?: mm (spacing of baseline dimensions, default 7) → style",
    ),
    CommandSpec::new("draft2d.block", "Block", block).icon("component").doc_only().params(
        "name, ids, base: [x, y] (its insertion point), keep?: bool (leave the objects as they are; default: they become one placed block) → name, id (the placed block, unless kept)",
    ),
    CommandSpec::new("draft2d.insert", "Insert Block", insert).icon("import").doc_only().params("name (a block of the page), at: [x, y], scale?: (default 1), angle?: degrees → id"),
    CommandSpec::new("draft2d.edit", "Change 2D Entity", edit).icon("edit").doc_only().params("id, shape: {kind, …} (as draft2d.add): replaces the entity's geometry, keeping its id and layer"),
    CommandSpec::new("draft2d.set", "Entity Properties", set).icon("settings").doc_only().params("ids, layer?: name, color?: AutoCAD colour number | null (the layer's colour) → changed"),
    CommandSpec::new("draft2d.layer", "2D Layer", layer).icon("eye").doc_only().params(
        "name, and any of: color (AutoCAD colour number), visible, locked, linetype: continuous|dashed|hidden|center, rename: new name, current: true (new entities go on it), delete: true (its entities move to layer 0) → layers, current",
    ),
    CommandSpec::new("draft2d.clear", "Clear 2D Page", clear).icon("delete").doc_only().params("No parameters: erases every entity (the layers stay)."),
    CommandSpec::new("draft2d.export_dxf", "Export 2D DXF", export_dxf).icon("dxf").noundo().doc_only().params("path: the .dxf file to write (every shown entity, on its layer) → path, entities"),
    CommandSpec::new("draft2d.from_model", "2D From 3D Model", from_model).icon("import").doc_only().params(
        "view?: top|front|right|left|back|bottom (default top), layer?, at?: [x, y]: the visible edges of the shown bodies seen from that side, flat on the page in the model's millimetres (top: X and Y; front: X and Z; right: Y and Z), round edges as circles and arcs → ids, circles, arcs, lines",
    ),
    CommandSpec::new("draft2d.import_dxf", "Import DXF to 2D", import_dxf).icon("import").doc_only().params(
        "path: a .dxf file (or text: its contents), layer?: the layer to put it on (default the current one), at?: [x, y] to move it by → ids",
    ),
];

/// The 2D page's ribbon buttons. The page lives in the desktop UI, so these only name the buttons;
/// the UI performs them. A programmatic call changes nothing.
pub static RIBBON: &[CommandSpec] = &[
    CommandSpec::new("draft2d.ribbon.line", "Line", ui_only).noundo().doc_only().at("2D", "DRAW").icon("line").params("No parameters. UI only (the 2D page): L: click the start, then each next point (they snap; typed x,y  @dx,dy  @length<angle work too). Enter or right-click ends."),
    CommandSpec::new("draft2d.ribbon.polyline", "Polyline", ui_only).noundo().doc_only().at("2D", "DRAW").icon("d2_polyline").params("No parameters. UI only (the 2D page): PL: click the points; C closes, Enter ends."),
    CommandSpec::new("draft2d.ribbon.rectangle", "Rectangle", ui_only).noundo().doc_only().at("2D", "DRAW").icon("rect").params("No parameters. UI only (the 2D page): REC: two opposite corners (or @width,height)."),
    CommandSpec::new("draft2d.ribbon.circle", "Circle", ui_only).noundo().doc_only().at("2D", "DRAW").icon("circle").params("No parameters. UI only (the 2D page): C: the centre, then a point on it or a typed radius (D number for the diameter)."),
    CommandSpec::new("draft2d.ribbon.arc", "Arc", ui_only).noundo().doc_only().at("2D", "DRAW").icon("arc3").params("No parameters. UI only (the 2D page): A: start, a point on the arc, end."),
    CommandSpec::new("draft2d.ribbon.dim_angular", "Angular Dimension", ui_only).noundo().doc_only().at("2D", "ANNOTATE").icon("measure_angle").params("No parameters. UI only (the 2D page): DAN: click two lines, then where the arc goes (the side it is on picks the angle)."),
    CommandSpec::new("draft2d.ribbon.hatch", "Hatch", ui_only).noundo().doc_only().at("2D", "ANNOTATE").icon("d2_hatch").params("No parameters. UI only (the 2D page): H: click inside each closed area to fill (shapes inside it stay clear), Enter ends. P sets the pattern (ANSI31, ANSI37, LINE, SOLID), S the scale, A the angle."),
    CommandSpec::new("draft2d.ribbon.text", "Text", ui_only).noundo().doc_only().at("2D", "ANNOTATE").icon("sketch_text").params("No parameters. UI only (the 2D page): T: click where the text starts, type it, Enter. H number sets the height."),
    CommandSpec::new("draft2d.ribbon.dim", "Dimension", ui_only).noundo().doc_only().at("2D", "ANNOTATE").icon("dimension").params("No parameters. UI only (the 2D page): DIM: two points then where the line goes (horizontal or vertical by where you put it; A for aligned); click a circle first for its diameter, an arc for its radius."),
    CommandSpec::new("draft2d.ribbon.offset", "Offset", ui_only).noundo().doc_only().at("2D", "MODIFY").icon("offset").params("No parameters. UI only (the 2D page): O: type the distance, click the object, then the side."),
    CommandSpec::new("draft2d.ribbon.trim", "Trim", ui_only).noundo().doc_only().at("2D", "MODIFY").icon("trim").params("No parameters. UI only (the 2D page): TR: click the parts to cut away; every other line is a cutting edge."),
    CommandSpec::new("draft2d.ribbon.extend", "Extend", ui_only).noundo().doc_only().at("2D", "MODIFY").icon("extend").params("No parameters. UI only (the 2D page): EX: click near the end of a line or an arc to lengthen it to the next line."),
    CommandSpec::new("draft2d.ribbon.fillet", "Fillet", ui_only).noundo().doc_only().at("2D", "MODIFY").icon("sketch_fillet").params("No parameters. UI only (the 2D page): F: R number sets the radius (0 makes a sharp corner); click two lines on the parts to keep."),
    CommandSpec::new("draft2d.ribbon.move", "Move", ui_only).noundo().doc_only().at("2D", "MODIFY").icon("sketch_move").params("No parameters. UI only (the 2D page): M: select, Enter, base point, second point."),
    CommandSpec::new("draft2d.ribbon.copy", "Copy", ui_only).noundo().doc_only().at("2D", "MODIFY").icon("copy").params("No parameters. UI only (the 2D page): CO: select, Enter, base point, then each place for a copy."),
    CommandSpec::new("draft2d.ribbon.rotate", "Rotate", ui_only).noundo().doc_only().at("2D", "MODIFY").icon("d2_rotate").params("No parameters. UI only (the 2D page): RO: select, Enter, base point, then an angle or a point."),
    CommandSpec::new("draft2d.ribbon.mirror", "Mirror", ui_only).noundo().doc_only().at("2D", "MODIFY").icon("sketch_mirror").params("No parameters. UI only (the 2D page): MI: select, Enter, then two points of the mirror line (the originals stay)."),
    CommandSpec::new("draft2d.ribbon.scale", "Scale", ui_only).noundo().doc_only().at("2D", "MODIFY").icon("sketch_scale").params("No parameters. UI only (the 2D page): SC: select, Enter, base point, then the factor."),
    CommandSpec::new("draft2d.ribbon.erase", "Erase", ui_only).noundo().doc_only().at("2D", "MODIFY").icon("delete").params("No parameters. UI only (the 2D page): E: erases the selection (or select, then Enter)."),
    CommandSpec::new("draft2d.ribbon.polygon", "Polygon", ui_only).noundo().doc_only().at("2D", "DRAW").icon("polygon").params("No parameters. UI only (the 2D page): POL: type the number of sides, click the centre, then a corner (or type the radius)."),
    CommandSpec::new("draft2d.ribbon.chamfer", "Chamfer", ui_only).noundo().doc_only().at("2D", "MODIFY").icon("sketch_chamfer").params("No parameters. UI only (the 2D page): CHA: D number (or two numbers) sets the distances; click two lines on the parts to keep."),
    CommandSpec::new("draft2d.ribbon.array", "Array", ui_only).noundo().doc_only().at("2D", "MODIFY").icon("d2_array").params("No parameters. UI only (the 2D page): AR: select objects, then R for rows and columns (rows,cols then row spacing,column spacing) or P for round a centre (the centre, the number of items, the angle to fill)."),
    CommandSpec::new("draft2d.ribbon.explode", "Explode", ui_only).noundo().doc_only().at("2D", "MODIFY").icon("d2_explode").params("No parameters. UI only (the 2D page): X: a polyline or rectangle becomes separate lines."),
    CommandSpec::new("draft2d.ribbon.stretch", "Stretch", ui_only).noundo().doc_only().at("2D", "MODIFY").icon("d2_stretch").params("No parameters. UI only (the 2D page): S: a crossing box, then base and second point; what is inside moves, lines crossing it stretch."),
    CommandSpec::new("draft2d.ribbon.break", "Break", ui_only).noundo().doc_only().at("2D", "MODIFY").icon("sketch_break").params("No parameters. UI only (the 2D page): BR: click the object at the first break point, then the second (@: split at the first)."),
    CommandSpec::new("draft2d.ribbon.join", "Join", ui_only).noundo().doc_only().at("2D", "MODIFY").icon("chain").params("No parameters. UI only (the 2D page): J: select lines, polylines or arcs that meet end to end, Enter: one object."),
    CommandSpec::new("draft2d.ribbon.lengthen", "Lengthen", ui_only).noundo().doc_only().at("2D", "MODIFY").icon("d2_lengthen").params("No parameters. UI only (the 2D page): LEN: type the change (or T and the total length), then click near the ends to change."),
    CommandSpec::new("draft2d.ribbon.pedit", "Edit Polyline", ui_only).noundo().doc_only().at("2D", "MODIFY").icon("d2_pedit").params("No parameters. UI only (the 2D page): PE: click a polyline or line, then C to close, O to open, J to join more to it."),
    CommandSpec::new("draft2d.ribbon.matchprop", "Match Properties", ui_only).noundo().doc_only().at("2D", "MODIFY").icon("d2_matchprop").params("No parameters. UI only (the 2D page): MA: click the source, then each object to take its layer and colour."),
    CommandSpec::new("draft2d.ribbon.dim_baseline", "Baseline", ui_only).noundo().doc_only().at("2D", "ANNOTATE").icon("d2_dim_baseline").params("No parameters. UI only (the 2D page): DBA: more dimensions from the last one's first point, each a step further out."),
    CommandSpec::new("draft2d.ribbon.dim_continue", "Continue", ui_only).noundo().doc_only().at("2D", "ANNOTATE").icon("d2_dim_continue").params("No parameters. UI only (the 2D page): DCO: more dimensions on from the last one, on its line."),
    CommandSpec::new("draft2d.ribbon.dim_ordinate", "Ordinate", ui_only).noundo().doc_only().at("2D", "ANNOTATE").icon("ordinate").params("No parameters. UI only (the 2D page): DOR: a point, then where the leader ends (up or down: its X from 0,0; sideways: its Y)."),
    CommandSpec::new("draft2d.ribbon.leader", "Leader", ui_only).noundo().doc_only().at("2D", "ANNOTATE").icon("d2_leader").params("No parameters. UI only (the 2D page): MLD: the arrow's point, the landing, then type the note."),
    CommandSpec::new("draft2d.ribbon.centermark", "Center Mark", ui_only).noundo().doc_only().at("2D", "ANNOTATE").icon("drawing_centre_mark").params("No parameters. UI only (the 2D page): CM: click circles and arcs for centre lines across them."),
    CommandSpec::new("draft2d.ribbon.dimstyle", "Dimension Style", ui_only).noundo().doc_only().at("2D", "ANNOTATE").icon("d2_dimstyle").params("No parameters. UI only (the 2D page): DIMSTYLE: shows the text height, arrow size and decimals; DIMSTYLE T 2.5 A 2 D 1 sets them."),
    CommandSpec::new("draft2d.ribbon.ellipse", "Ellipse", ui_only).noundo().doc_only().at("2D", "DRAW").icon("ellipse").params("No parameters. UI only (the 2D page): EL: the centre, an end of one axis, then the other half axis."),
    CommandSpec::new("draft2d.ribbon.spline", "Spline", ui_only).noundo().doc_only().at("2D", "DRAW").icon("spline").params("No parameters. UI only (the 2D page): SPL: the points the curve runs through; Enter ends, C closes."),
    CommandSpec::new("draft2d.ribbon.xline", "Construction Line", ui_only).noundo().doc_only().at("2D", "DRAW").icon("infinite").params("No parameters. UI only (the 2D page): XL: a point, then each point a line through it runs (very long, both ways); RAY one way."),
    CommandSpec::new("draft2d.ribbon.block", "Create Block", ui_only).noundo().doc_only().at("2D", "DRAW").icon("d2_block").params("No parameters. UI only (the 2D page): B: select the objects, Enter, the base point, then type the name."),
    CommandSpec::new("draft2d.ribbon.insert", "Insert Block", ui_only).noundo().doc_only().at("2D", "DRAW").icon("d2_insert").params("No parameters. UI only (the 2D page): I: type the block's name, then click where each goes (S number: scale, R number: rotation)."),
    CommandSpec::new("draft2d.ribbon.plot", "Plot", ui_only).noundo().doc_only().at("2D", "PAGE").icon("printer").params("No parameters. UI only (the 2D page): PLOT: everything drawn on A3 at the largest standard scale that fits, with a border and title block, as a PDF; PLOT A4 P 1:2 sets the paper, portrait and the scale."),
    CommandSpec::new("draft2d.ribbon.measure", "Measure", ui_only).noundo().doc_only().at("2D", "PAGE").icon("d2_measure").params("No parameters. UI only (the 2D page): MEA: two points for the distance (again until Esc), or R a circle's radius, A the angle of two lines, AR an area by its corners."),
    CommandSpec::new("draft2d.ribbon.quick_measure", "Quick Measure", ui_only).noundo().doc_only().at("2D", "PAGE").icon("d2_quick_measure").params("No parameters. UI only (the 2D page): QM: point at an object to see its length, radius or area beside the cursor; again to turn it off."),
    CommandSpec::new("draft2d.ribbon.id", "ID Point", ui_only).noundo().doc_only().at("2D", "PAGE").icon("d2_id").params("No parameters. UI only (the 2D page): ID: click a point to see its X and Y."),
    CommandSpec::new("draft2d.ribbon.distance", "Measure Distance", ui_only).noundo().doc_only().at("2D", "PAGE").icon("measure_distance").params("No parameters. UI only (the 2D page): DI: two points; the command line shows the distance, the angle and the X and Y differences. LI lists the selected objects with the area of closed ones."),
    CommandSpec::new("draft2d.ribbon.cam_auto", "Auto CAM", ui_only).noundo().doc_only().at("CAM", "SETUP").icon("cam_auto").params("No parameters. UI only (Manufacture): makes the whole program in one go from the machine, material and thickness in the panel: drill-size holes drilled, the rest milled or cut (cam.auto)."),
    CommandSpec::new("draft2d.ribbon.cam_profile", "Profile", ui_only).noundo().doc_only().at("CAM", "MILLING").icon("cam_profile").params("No parameters. UI only (the 2D page): mills round the selected closed shapes (outside, inside or on the line) in passes; set the tool, depth and feeds in the panel."),
    CommandSpec::new("draft2d.ribbon.cam_pocket", "Pocket", ui_only).noundo().doc_only().at("CAM", "MILLING").icon("cam_pocket").params("No parameters. UI only (the 2D page): clears the inside of the selected closed shapes, ring by ring."),
    CommandSpec::new("draft2d.ribbon.cam_drill", "Drill", ui_only).noundo().doc_only().at("CAM", "MILLING").icon("cam_drill").params("No parameters. UI only (the 2D page): drills the centres of the selected circles (G81, or G83 with a peck)."),
    CommandSpec::new("draft2d.ribbon.cam_laser", "Laser Cut", ui_only).noundo().doc_only().at("CAM", "CUT AND TURN").icon("cam_laser").params("No parameters. UI only (the 2D page): cuts the selected closed shapes with a laser (kerf offset, holes first, beam on and off with M03 and M05)."),
    CommandSpec::new("draft2d.ribbon.cam_plasma", "Plasma Cut", ui_only).noundo().doc_only().at("CAM", "CUT AND TURN").icon("cam_plasma").params("No parameters. UI only (the 2D page): as Laser Cut with a plasma kerf and feed."),
    CommandSpec::new("draft2d.ribbon.cam_turn", "Lathe Turn", ui_only).noundo().doc_only().at("CAM", "CUT AND TURN").icon("cam_turn").params("No parameters. UI only (the 2D page): turns the selected profile on a lathe (the top half of the part: page X along the spindle, Y the radius): G71 roughing and G70 finishing."),
    CommandSpec::new("draft2d.ribbon.cam_sim", "Simulate", ui_only).noundo().doc_only().at("CAM", "RUN").icon("cam_sim").params("No parameters. UI only (the 2D page): SIM: plays the program back: the tool moving, the line being run, the stock cut away (from above, or the lathe bar), alarms for cuts into the part and rapids into material, and a 3D view."),
    CommandSpec::new("draft2d.ribbon.cam_show", "Show Tool Paths", ui_only).noundo().doc_only().at("CAM", "RUN").icon("cam_show").params("No parameters. UI only (the 2D page): shows or hides the tool paths on the page."),
    CommandSpec::new("draft2d.ribbon.cam_nc", "Save NC", ui_only).noundo().doc_only().at("CAM", "RUN").icon("cam_nc").params("No parameters. UI only (the 2D page): saves the operations as a Fanuc-style NC program."),
    CommandSpec::new("draft2d.ribbon.layers", "Layers", ui_only).noundo().doc_only().at("2D", "PAGE").icon("d2_layers").params("No parameters. UI only (the 2D page): Shows or hides the Layers panel."),
    CommandSpec::new("draft2d.ribbon.cam_stock", "Stock", ui_only).noundo().doc_only().at("CAM", "SETUP").icon("cam_stock").params("No parameters. UI only (Manufacture): the raw stock: the part and its allowances (sides, top faced off, under it for the vise) or a fixed size, and how it is held (cam.stock)."),
    CommandSpec::new("draft2d.ribbon.cam_sort", "Sort Operations", ui_only).noundo().doc_only().at("CAM", "RUN").icon("cam_sort").params("No parameters. UI only (Manufacture): puts the operations in machining order (cam.sort)."),
    CommandSpec::new("draft2d.ribbon.cam_check", "Check Program", ui_only).noundo().doc_only().at("CAM", "RUN").icon("cam_check").params("No parameters. UI only (Manufacture): the check before cutting: tool reach, flutes, speeds, order, threads, the stock and how it is held (cam.check)."),
    CommandSpec::new("draft2d.ribbon.cam_3d", "Auto CAM 3D", ui_only).noundo().doc_only().at("CAM", "SETUP").icon("cam_auto3d").params("No parameters. UI only (the 2D page): CAM3D: 3-axis roughing with a flat end mill and finishing with a ball end mill over the shown 3D model, its top at Z0 (cam.auto3d)."),
    CommandSpec::new("draft2d.ribbon.cam_face", "Facing", ui_only).noundo().doc_only().at("CAM", "MILLING").icon("cam_face").params("No parameters. UI only (Manufacture): faces the top flat down to Z0 (over the 3D model, or over the selected shapes) with a face mill."),
    CommandSpec::new("draft2d.ribbon.cam_spot", "Spot Drill", ui_only).noundo().doc_only().at("CAM", "MILLING").icon("cam_spot").params("No parameters. UI only (Manufacture): spot drills the centres of the selected circles (a short 90° point that starts the drill true)."),
    CommandSpec::new("draft2d.ribbon.cam_chamfer", "Chamfer Mill", ui_only).noundo().doc_only().at("CAM", "MILLING").icon("cam_chamfer").params("No parameters. UI only (Manufacture): chamfers the top edges of the selected shapes with a 90° chamfer mill."),
    CommandSpec::new("draft2d.ribbon.cam_rough3d", "3D Rough", ui_only).noundo().doc_only().at("CAM", "3D MILLING").icon("cam_rough").params("No parameters. UI only (Manufacture): roughs the shown 3D model level by level with a flat end mill, leaving stock on."),
    CommandSpec::new("draft2d.ribbon.cam_rest", "Rest Rough", ui_only).noundo().doc_only().at("CAM", "3D MILLING").icon("cam_rest").params("No parameters. UI only (Manufacture): rest roughing: a smaller flat end mill roughs only where the roughing tool before it could not reach (corners, narrow slots, small hollows)."),
    CommandSpec::new("draft2d.ribbon.cam_waterline", "Waterline", ui_only).noundo().doc_only().at("CAM", "3D MILLING").icon("cam_waterline").params("No parameters. UI only (Manufacture): finishes the steep walls of the 3D model, round and round at one height after another."),
    CommandSpec::new("draft2d.ribbon.cam_finish3d", "3D Finish", ui_only).noundo().doc_only().at("CAM", "3D MILLING").icon("cam_finish").params("No parameters. UI only (Manufacture): finishes the flatter faces of the 3D model with parallel passes of a ball end mill."),
    CommandSpec::new("draft2d.ribbon.cam_tools", "Tool Library", ui_only).noundo().doc_only().at("CAM", "SETUP").icon("cam_tools").params("No parameters. UI only (Manufacture): the tool library: numbers, types, sizes, stick-out and flute lengths."),
    CommandSpec::new("draft2d.ribbon.cam_gcode", "G-code", ui_only).noundo().doc_only().at("CAM", "RUN").icon("cam_gcode").params("No parameters. UI only (Manufacture): shows the NC program the operations make, line by line."),
    CommandSpec::new("draft2d.ribbon.cam_nc_split", "Save NC by Tool", ui_only).noundo().doc_only().at("CAM", "RUN").icon("cam_nc_split").params("No parameters. UI only (Manufacture): saves one NC program for each tool in turn (roughing, then drilling, …), numbered one after the other, to send to the machine one at a time and change the tool between (cam.export split)."),
    CommandSpec::new("draft2d.ribbon.cam_sheet", "Setup Sheet", ui_only).noundo().doc_only().at("CAM", "RUN").icon("cam_sheet").params("No parameters. UI only (Manufacture): makes the setup sheet for the machine as a PDF: the stock and how it is held, where G54 is, the tools with their stick-out, and the operations with speeds, feeds and times."),
    CommandSpec::new("draft2d.ribbon.from_model", "From 3D Model", ui_only).noundo().doc_only().at("2D", "PAGE").icon("cam_from3d").params("No parameters. UI only (the 2D page): FROM3D: the 3D model's visible edges seen from above onto the page (round edges as circles and arcs), ready for CAM; FROM3D FRONT, RIGHT, LEFT, BACK or BOTTOM for another side."),
    CommandSpec::new("draft2d.ribbon.import", "Import DXF", ui_only).noundo().doc_only().at("2D", "PAGE").icon("import").params("No parameters. UI only (the 2D page): Adds the entities of a DXF file to the page."),
    CommandSpec::new("draft2d.ribbon.export", "Export DXF", ui_only).noundo().doc_only().at("2D", "PAGE").icon("dxf").params("No parameters. UI only (the 2D page): Saves the page as a DXF file."),
    CommandSpec::new("draft2d.ribbon.fit", "Zoom Extents", ui_only).noundo().doc_only().at("2D", "PAGE").icon("fit").params("No parameters. UI only (the 2D page): Frames everything on the page."),
    CommandSpec::new("draft2d.ribbon.close", "Back to Design", ui_only).noundo().doc_only().at("2D", "PAGE").icon("home").params("No parameters. UI only (the 2D page): Leaves the 2D page."),
];

fn ui_only(_: &mut Session, _: &Value) -> Result<Value> {
    Ok(json!({"ui_only": true}))
}

fn page(s: &Session) -> Draft2d {
    let d = s.doc.draft2d.clone();
    if d.layers.is_empty() { Draft2d { layers: Draft2d::new().layers, current: Draft2d::new().current, ..d } } else { d }
}

/// Keep `next` as the design's page (one undo step, only when it changed).
fn commit(s: &mut Session, next: Draft2d) {
    if next != s.doc.draft2d {
        s.doc_mut().draft2d = next;
    }
}

fn ids(cmd: &str, p: &Value) -> Result<Vec<String>> {
    let a = p.get("ids").and_then(Value::as_array).ok_or_else(|| bad(cmd, "`ids` must list entity ids"))?;
    if a.len() > draft2d::MAX_ENTITIES {
        return Err(bad(cmd, "too many ids"));
    }
    a.iter().map(|v| v.as_str().map(str::to_string).ok_or_else(|| bad(cmd, "`ids` must be text"))).collect()
}

/// The shape described by `v` (`kind` and its fields, with the shortcuts `rectangle` and `arc3`).
pub fn shape_of(cmd: &str, v: &Value) -> Result<Shape> {
    let kind = str_(v, "kind").ok_or_else(|| bad(cmd, "a shape needs `kind`"))?;
    let shape = match kind {
        "rectangle" => {
            let (a, b) = (req_vec2(cmd, v, "p0")?, req_vec2(cmd, v, "p1")?);
            Shape::Polyline { pts: vec![a, Vec2::new(b.x, a.y), b, Vec2::new(a.x, b.y)], closed: true }
        }
        "arc3" => {
            let (a, m, b) = (req_vec2(cmd, v, "p0")?, req_vec2(cmd, v, "p1")?, req_vec2(cmd, v, "p2")?);
            arc3(a, m, b).ok_or_else(|| bad(cmd, "the three points of an arc must not lie on a line"))?
        }
        "polyline" => Shape::Polyline { pts: vec2_list(cmd, v, "pts", draft2d::MAX_POLY_POINTS)?, closed: bool_(v, "closed").unwrap_or(false) },
        _ => serde_json::from_value::<Shape>(v.clone()).map_err(|e| bad(cmd, format!("shape `{kind}`: {e}")))?,
    };
    if !shape.valid() {
        return Err(bad(cmd, format!("the {kind} has no size or a number out of range")));
    }
    Ok(shape)
}

/// The arc from `a` through `m` to `b`.
pub fn arc3(a: Vec2, m: Vec2, b: Vec2) -> Option<Shape> {
    draft2d::arc3(a, m, b)
}

fn state(s: &mut Session, _: &Value) -> Result<Value> {
    let d = page(s);
    let extents = d.extents().map(|(lo, hi)| json!([[lo.x, lo.y], [hi.x, hi.y]]));
    Ok(json!({"page": d, "extents": extents}))
}

fn on_layer(cmd: &str, d: &mut Draft2d, p: &Value) -> Result<String> {
    let keep = d.current.clone();
    if let Some(l) = str_(p, "layer") {
        if d.layer(l).is_none() {
            return Err(bad(cmd, format!("no layer `{l}`")));
        }
        d.current = l.to_string();
    }
    Ok(keep)
}

fn add(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "draft2d.add";
    let list: Vec<Value> = match (p.get("shapes"), p.get("shape")) {
        (Some(Value::Array(a)), _) => a.clone(),
        (_, Some(v)) => vec![v.clone()],
        _ => return Err(bad(cmd, "give `shape` or `shapes`")),
    };
    if list.is_empty() || list.len() > 10_000 {
        return Err(bad(cmd, "`shapes` must hold 1…10000 shapes"));
    }
    let mut d = page(s);
    let keep = on_layer(cmd, &mut d, p)?;
    let mut out = Vec::new();
    for v in &list {
        out.push(d.add(shape_of(cmd, v)?).map_err(|e| bad(cmd, e))?);
    }
    d.current = keep;
    commit(s, d);
    Ok(json!({"ids": out}))
}

/// Most copies one array makes.
const MAX_ARRAY: usize = 10_000;

fn array(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "draft2d.array";
    let ids = ids(cmd, p)?;
    let mut d = page(s);
    let picked: Vec<_> = d.entities.iter().filter(|e| ids.contains(&e.id) && d.editable(e)).cloned().collect();
    if picked.is_empty() {
        return Err(bad(cmd, "no object to copy: `ids` names none that can be changed"));
    }
    type Place = Box<dyn Fn(&Shape) -> Shape>;
    let mut places: Vec<Place> = Vec::new();
    if let Some(pol) = p.get("polar") {
        let c = req_vec2(cmd, pol, "center")?;
        let n = num(pol, "count").ok_or_else(|| bad(cmd, "`polar.count` must be the number of items"))?.round();
        if !(2.0..=MAX_ARRAY as f64).contains(&n) {
            return Err(bad(cmd, "`polar.count` must be 2 or more"));
        }
        let n = n as usize;
        let fill = num(pol, "angle").unwrap_or(360.0);
        if !fill.is_finite() || fill.abs() < 1e-9 || fill.abs() > 360.0 {
            return Err(bad(cmd, "`polar.angle` must be between -360 and 360 degrees, not 0"));
        }
        let turn = bool_(pol, "rotate").unwrap_or(true);
        // A full turn spaces the items round it; a part of one puts the last item at its end.
        let step = if (fill.abs() - 360.0).abs() < 1e-9 { fill / n as f64 } else { fill / (n - 1) as f64 };
        for k in 1..n {
            let a = step * k as f64;
            let (sn, cs) = a.to_radians().sin_cos();
            let rot = move |q: Vec2| {
                let v = q - c;
                c + Vec2::new(v.x * cs - v.y * sn, v.x * sn + v.y * cs)
            };
            places.push(Box::new(move |sh: &Shape| {
                if turn {
                    sh.map(&rot, a, false)
                } else {
                    // Moved round the centre without turning: by where its middle goes.
                    let mid = draft2d::bounds(&sh.points()).map_or(c, |(lo, hi)| lo.lerp(hi, 0.5));
                    let by = rot(mid) - mid;
                    sh.map(&|q| q + by, 0.0, false)
                }
            }));
        }
    } else {
        let rows = num(p, "rows").unwrap_or(1.0).round();
        let cols = num(p, "cols").unwrap_or(1.0).round();
        if !(1.0..=1000.0).contains(&rows) || !(1.0..=1000.0).contains(&cols) || rows * cols < 2.0 {
            return Err(bad(cmd, "give `rows` and `cols` (1…1000, at least 2 items) or `polar`"));
        }
        let dy = num(p, "row_spacing").unwrap_or(0.0);
        let dx = num(p, "col_spacing").unwrap_or(0.0);
        if !dx.is_finite() || !dy.is_finite() || dx.abs() > 1e8 || dy.abs() > 1e8 {
            return Err(bad(cmd, "the spacings must be numbers"));
        }
        for r in 0..rows as usize {
            for c in 0..cols as usize {
                if r == 0 && c == 0 {
                    continue;
                }
                let by = Vec2::new(dx * c as f64, dy * r as f64);
                places.push(Box::new(move |sh: &Shape| sh.map(&|q| q + by, 0.0, false)));
            }
        }
    }
    if places.len() * picked.len() > MAX_ARRAY {
        return Err(bad(cmd, format!("that makes more than {MAX_ARRAY} objects")));
    }
    let mut out = Vec::new();
    for f in &places {
        for e in &picked {
            let keep = std::mem::replace(&mut d.current, e.layer.clone());
            let id = d.add(f(&e.shape)).map_err(|m| bad(cmd, m))?;
            d.current = keep;
            if let Some(n) = d.entities.last_mut() {
                n.color = e.color;
            }
            out.push(id);
        }
    }
    commit(s, d);
    Ok(json!({"ids": out}))
}

/// The closed loops of the page's shown shapes (circles as many-sided polygons), for hatching.
fn closed_loops(d: &Draft2d) -> Vec<Vec<Vec2>> {
    let ids: Vec<String> = d
        .entities
        .iter()
        .filter(|e| d.shown(e) && matches!(e.shape, Shape::Line { .. } | Shape::Arc { .. } | Shape::Circle { .. } | Shape::Polyline { .. }))
        .map(|e| e.id.clone())
        .collect();
    let (outlines, _) = solidcraft_doc::cam2d::outlines(d, &ids);
    outlines
        .into_iter()
        .map(|o| match o {
            solidcraft_doc::cam2d::Outline::Circle(c, r) => {
                (0..96).map(|i| c + Vec2::from_angle(std::f64::consts::TAU * f64::from(i) / 96.0) * r).collect()
            }
            solidcraft_doc::cam2d::Outline::Polygon(p) => p,
        })
        .collect()
}

fn loop_area(l: &[Vec2]) -> f64 {
    let m = l.len();
    ((0..m).map(|i| l[i].cross(l[(i + 1) % m])).sum::<f64>() / 2.0).abs()
}

fn hatch(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "draft2d.hatch";
    let points = match (p.get("points"), p.get("at")) {
        (Some(_), _) => vec2_list(cmd, p, "points", 1000)?,
        (None, Some(_)) => vec![req_vec2(cmd, p, "at")?],
        _ => return Err(bad(cmd, "give `points`: a point inside each area to fill")),
    };
    let pattern = str_(p, "pattern").unwrap_or("ANSI31").to_ascii_uppercase();
    if !draft2d::HATCH_PATTERNS.contains(&pattern.as_str()) {
        return Err(bad(cmd, format!("`pattern` must be one of {}", draft2d::HATCH_PATTERNS.join(", "))));
    }
    let scale = num(p, "scale").unwrap_or(1.0);
    let angle = num(p, "angle").unwrap_or(0.0);
    let mut d = page(s);
    let loops = closed_loops(&d);
    let keep = on_layer(cmd, &mut d, p)?;
    let mut out = Vec::new();
    for at in points {
        let inside = |l: &Vec<Vec2>, q: Vec2| draft2d::hatch_contains(std::slice::from_ref(l), q);
        // The smallest loop round the point is the boundary.
        let Some(outer) = loops.iter().filter(|l| inside(l, at)).min_by(|a, b| loop_area(a).total_cmp(&loop_area(b))) else {
            d.current = keep;
            return Err(bad(cmd, format!("no closed shape is round ({}, {}): the area must be closed", at.x, at.y)));
        };
        // Islands: loops inside the boundary that do not hold the point, not inside another island.
        let within: Vec<&Vec<Vec2>> = loops
            .iter()
            .filter(|l| *l != outer && l.first().is_some_and(|q| inside(outer, *q)) && !inside(l, at) && loop_area(l) < loop_area(outer))
            .collect();
        let mut all = vec![outer.clone()];
        for l in &within {
            let nested = within.iter().any(|o| !std::ptr::eq(*o, *l) && l.first().is_some_and(|q| inside(o, *q)) && loop_area(o) > loop_area(l));
            if !nested {
                all.push((*l).clone());
            }
        }
        let shape = Shape::Hatch { loops: all, pattern: pattern.clone(), scale, angle };
        if !shape.valid() {
            d.current = keep;
            return Err(bad(cmd, "the area is too big or a number is out of range"));
        }
        out.push(d.add(shape).map_err(|e| bad(cmd, e))?);
    }
    d.current = keep;
    commit(s, d);
    Ok(json!({"ids": out}))
}

fn delete(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "draft2d.delete";
    let ids = ids(cmd, p)?;
    let mut d = page(s);
    let before = d.entities.len();
    d.entities.retain(|e| !ids.contains(&e.id) || !s.doc.draft2d.editable(e));
    let removed = before - d.entities.len();
    commit(s, d);
    Ok(json!({"removed": removed}))
}

fn transform(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "draft2d.transform";
    let ids = ids(cmd, p)?;
    type Map = Box<dyn Fn(&Shape, usize) -> Shape>;
    let f: Map = if let Some(by) = p.get("move").and_then(vec2) {
        Box::new(move |sh: &Shape, k: usize| sh.map(&|q| q + by * k as f64, 0.0, false))
    } else if let Some(r) = p.get("rotate") {
        let c = req_vec2(cmd, r, "center")?;
        let a = num(r, "angle").ok_or_else(|| bad(cmd, "`rotate.angle` must be degrees"))?;
        Box::new(move |sh: &Shape, k: usize| {
            let t = (a * k as f64).to_radians();
            let (sn, cs) = t.sin_cos();
            sh.map(
                &|q| {
                    let d = q - c;
                    c + Vec2::new(d.x * cs - d.y * sn, d.x * sn + d.y * cs)
                },
                a * k as f64,
                false,
            )
        })
    } else if let Some(m) = p.get("mirror") {
        let (a, b) = (req_vec2(cmd, m, "a")?, req_vec2(cmd, m, "b")?);
        let u = (b - a).normalized().ok_or_else(|| bad(cmd, "the mirror line needs two different points"))?;
        Box::new(move |sh: &Shape, _| {
            let mut out = sh.map(
                &|q| {
                    let d = q - a;
                    a + u * (2.0 * d.dot(u)) - d
                },
                0.0,
                true,
            );
            // Text stays readable: only its place is mirrored.
            if let (Shape::Text { angle, .. }, Shape::Text { angle: old, .. }) = (&mut out, sh) {
                *angle = *old;
            }
            out
        })
    } else if let Some(sc) = p.get("scale") {
        let base = req_vec2(cmd, sc, "base")?;
        let k0 = num(sc, "factor").filter(|k| *k > 1e-9).ok_or_else(|| bad(cmd, "`scale.factor` must be a positive number"))?;
        Box::new(move |sh: &Shape, k: usize| sh.scaled(base, k0.powi(k as i32)))
    } else {
        return Err(bad(cmd, "give one of `move`, `rotate`, `mirror` or `scale`"));
    };
    let copy = bool_(p, "copy").unwrap_or(false);
    let count = if copy { num(p, "count").map_or(1, |n| n.round().clamp(1.0, 1000.0) as usize) } else { 1 };
    let mut d = page(s);
    let mut out = Vec::new();
    let picked: Vec<usize> = d.entities.iter().enumerate().filter(|(_, e)| ids.contains(&e.id) && d.editable(e)).map(|(i, _)| i).collect();
    for i in picked {
        let Some(e) = d.entities.get(i).cloned() else { continue };
        if copy {
            for k in 1..=count {
                let sh = f(&e.shape, k);
                let keep = std::mem::replace(&mut d.current, e.layer.clone());
                let id = d.add(sh).map_err(|m| bad(cmd, m))?;
                d.current = keep;
                if let Some(n) = d.entities.last_mut() {
                    n.color = e.color;
                }
                out.push(id);
            }
        } else if let Some(t) = d.entities.get_mut(i) {
            t.shape = f(&e.shape, 1);
            out.push(t.id.clone());
        }
    }
    commit(s, d);
    Ok(json!({"ids": out}))
}

fn editable_entity<'a>(cmd: &str, d: &'a Draft2d, id: &str) -> Result<&'a draft2d::DraftEntity> {
    let e = d.entity(id).ok_or_else(|| bad(cmd, format!("no entity `{id}`")))?;
    if !d.editable(e) {
        return Err(bad(cmd, format!("`{id}` is on a hidden or locked layer")));
    }
    Ok(e)
}

fn offset(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "draft2d.offset";
    let id = str_(p, "id").ok_or_else(|| bad(cmd, "`id` must name an entity"))?;
    let dist = num(p, "distance").filter(|d| *d > 0.0).ok_or_else(|| bad(cmd, "`distance` must be a positive number"))?;
    let side = req_vec2(cmd, p, "side")?;
    let mut d = page(s);
    let e = editable_entity(cmd, &d, id)?.clone();
    let sh = draft2d::offset(&e.shape, dist, side).ok_or_else(|| bad(cmd, "this entity cannot be offset by that distance"))?;
    let keep = std::mem::replace(&mut d.current, e.layer.clone());
    let new = d.add(sh).map_err(|m| bad(cmd, m))?;
    d.current = keep;
    if let Some(n) = d.entities.last_mut() {
        n.color = e.color;
    }
    commit(s, d);
    Ok(json!({"id": new}))
}

fn trim(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "draft2d.trim";
    let id = str_(p, "id").ok_or_else(|| bad(cmd, "`id` must name an entity"))?;
    let at = req_vec2(cmd, p, "at")?;
    let mut d = page(s);
    let e = editable_entity(cmd, &d, id)?.clone();
    // Every other shown entity near it cuts (far ones cannot cross it).
    let cutters: Vec<Shape> = d.entities.iter().filter(|o| o.id != e.id && d.shown(o)).map(|o| o.shape.clone()).collect();
    let pieces = match draft2d::trim(&e.shape, &cutters, at) {
        Some(p) => p,
        None if bool_(p, "erase_alone").unwrap_or(false) => Vec::new(),
        None => return Err(bad(cmd, "nothing crosses this entity: there is no piece to trim")),
    };
    let i = d.entities.iter().position(|x| x.id == e.id).ok_or_else(|| bad(cmd, "the entity is gone"))?;
    d.entities.remove(i);
    let mut added = Vec::new();
    let keep = std::mem::replace(&mut d.current, e.layer.clone());
    for (k, sh) in pieces.into_iter().enumerate() {
        if k == 0 {
            // The first piece keeps the id, so a second trim click finds it.
            d.entities.insert(i, draft2d::DraftEntity { id: e.id.clone(), layer: e.layer.clone(), color: e.color, shape: sh });
            added.push(e.id.clone());
        } else {
            added.push(d.add(sh).map_err(|m| bad(cmd, m))?);
            if let Some(n) = d.entities.last_mut() {
                n.color = e.color;
            }
        }
    }
    d.current = keep;
    commit(s, d);
    Ok(json!({"removed": [id], "added": added}))
}

fn extend(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "draft2d.extend";
    let id = str_(p, "id").ok_or_else(|| bad(cmd, "`id` must name an entity"))?;
    let at = req_vec2(cmd, p, "at")?;
    let mut d = page(s);
    let e = editable_entity(cmd, &d, id)?.clone();
    let others: Vec<Shape> = d.entities.iter().filter(|o| o.id != e.id && d.shown(o)).map(|o| o.shape.clone()).collect();
    let sh = draft2d::extend(&e.shape, &others, at).ok_or_else(|| bad(cmd, "nothing lies ahead of this end to extend to"))?;
    if let Some(t) = d.entities.iter_mut().find(|x| x.id == e.id) {
        t.shape = sh;
    }
    commit(s, d);
    Ok(json!({"id": id}))
}

fn fillet(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "draft2d.fillet";
    let (ia, ib) = (str_(p, "a").ok_or_else(|| bad(cmd, "`a` must name a line"))?, str_(p, "b").ok_or_else(|| bad(cmd, "`b` must name a line"))?);
    let (pa, pb) = (req_vec2(cmd, p, "at_a")?, req_vec2(cmd, p, "at_b")?);
    let r = num(p, "radius").filter(|r| *r >= 0.0).ok_or_else(|| bad(cmd, "`radius` must be 0 or more"))?;
    let mut d = page(s);
    let line = |id: &str| -> Result<(Vec2, Vec2)> {
        match &editable_entity(cmd, &d, id)?.shape {
            Shape::Line { a, b } => Ok((*a, *b)),
            _ => Err(bad(cmd, format!("`{id}` is not a line"))),
        }
    };
    let (la, lb) = (line(ia)?, line(ib)?);
    let (na, nb, arc) = draft2d::fillet(la, pa, lb, pb, r).ok_or_else(|| bad(cmd, "the lines are parallel, or too short for this radius"))?;
    let layer = d.entity(ia).map(|e| e.layer.clone()).unwrap_or_default();
    for (id, (x, y)) in [(ia, na), (ib, nb)] {
        if let Some(t) = d.entities.iter_mut().find(|e| e.id == id) {
            t.shape = Shape::Line { a: x, b: y };
        }
    }
    let mut out = Value::Null;
    if r > 0.0 {
        let keep = std::mem::replace(&mut d.current, layer);
        out = json!(d.add(arc).map_err(|m| bad(cmd, m))?);
        d.current = keep;
    }
    d.entities.retain(|e| e.shape.valid());
    commit(s, d);
    Ok(json!({"arc": out}))
}

fn chamfer(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "draft2d.chamfer";
    let (ia, ib) = (str_(p, "a").ok_or_else(|| bad(cmd, "`a` must name a line"))?, str_(p, "b").ok_or_else(|| bad(cmd, "`b` must name a line"))?);
    let (pa, pb) = (req_vec2(cmd, p, "at_a")?, req_vec2(cmd, p, "at_b")?);
    let d1 = num(p, "distance").filter(|r| *r >= 0.0).ok_or_else(|| bad(cmd, "`distance` must be 0 or more"))?;
    let d2 = num(p, "distance2").filter(|r| *r >= 0.0).unwrap_or(d1);
    let mut d = page(s);
    let line = |id: &str| -> Result<(Vec2, Vec2)> {
        match &editable_entity(cmd, &d, id)?.shape {
            Shape::Line { a, b } => Ok((*a, *b)),
            _ => Err(bad(cmd, format!("`{id}` is not a line"))),
        }
    };
    let (la, lb) = (line(ia)?, line(ib)?);
    let (na, nb, cut) =
        draft2d::chamfer(la, pa, lb, pb, d1, d2).ok_or_else(|| bad(cmd, "the lines are parallel, or too short for these distances"))?;
    let layer = d.entity(ia).map(|e| e.layer.clone()).unwrap_or_default();
    for (id, (x, y)) in [(ia, na), (ib, nb)] {
        if let Some(t) = d.entities.iter_mut().find(|e| e.id == id) {
            t.shape = Shape::Line { a: x, b: y };
        }
    }
    let mut out = Value::Null;
    if cut.valid() {
        let keep = std::mem::replace(&mut d.current, layer);
        out = json!(d.add(cut).map_err(|m| bad(cmd, m))?);
        d.current = keep;
    }
    d.entities.retain(|e| e.shape.valid());
    commit(s, d);
    Ok(json!({"line": out}))
}

fn explode(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "draft2d.explode";
    let ids = ids(cmd, p)?;
    let mut d = page(s);
    let picked: Vec<draft2d::DraftEntity> = d
        .entities
        .iter()
        .filter(|e| {
            ids.contains(&e.id)
                && d.editable(e)
                && matches!(
                    e.shape,
                    Shape::Polyline { .. }
                        | Shape::Dim { .. }
                        | Shape::Insert { .. }
                        | Shape::Ellipse { .. }
                        | Shape::Spline { .. }
                        | Shape::Hatch { .. }
                )
        })
        .cloned()
        .collect();
    let mut out = Vec::new();
    for e in picked {
        d.entities.retain(|x| x.id != e.id);
        let keep = std::mem::replace(&mut d.current, e.layer.clone());
        for sh in draft2d::explode(&e.shape) {
            out.push(d.add(sh).map_err(|m| bad(cmd, m))?);
            if let Some(n) = d.entities.last_mut() {
                n.color = e.color;
            }
        }
        d.current = keep;
    }
    commit(s, d);
    Ok(json!({"ids": out}))
}

/// Put `pieces` in the place of entity `e` (the first keeps its id), on its layer and colour.
fn replace_with(cmd: &str, d: &mut Draft2d, e: &draft2d::DraftEntity, pieces: Vec<Shape>) -> Result<Vec<String>> {
    let i = d.entities.iter().position(|x| x.id == e.id).ok_or_else(|| bad(cmd, "the entity is gone"))?;
    d.entities.remove(i);
    let mut added = Vec::new();
    let keep = std::mem::replace(&mut d.current, e.layer.clone());
    for (k, sh) in pieces.into_iter().enumerate() {
        if k == 0 {
            d.entities.insert(i, draft2d::DraftEntity { id: e.id.clone(), layer: e.layer.clone(), color: e.color, shape: sh });
            added.push(e.id.clone());
        } else {
            added.push(d.add(sh).map_err(|m| bad(cmd, m))?);
            if let Some(n) = d.entities.last_mut() {
                n.color = e.color;
            }
        }
    }
    d.current = keep;
    Ok(added)
}

fn break_cmd(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "draft2d.break";
    let id = str_(p, "id").ok_or_else(|| bad(cmd, "`id` must name an entity"))?;
    let a = req_vec2(cmd, p, "a")?;
    let b = if p.get("b").is_some() { req_vec2(cmd, p, "b")? } else { a };
    let mut d = page(s);
    let e = editable_entity(cmd, &d, id)?.clone();
    let pieces = draft2d::break_at(&e.shape, a, b).ok_or_else(|| bad(cmd, "this cannot be broken there (a circle needs two points)"))?;
    let added = replace_with(cmd, &mut d, &e, pieces)?;
    commit(s, d);
    Ok(json!({"removed": [id], "added": added}))
}

fn join_cmd(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "draft2d.join";
    let ids = ids(cmd, p)?;
    let mut d = page(s);
    let picked: Vec<draft2d::DraftEntity> = d.entities.iter().filter(|e| ids.contains(&e.id) && d.editable(e)).cloned().collect();
    let shapes: Vec<Shape> = picked.iter().map(|e| e.shape.clone()).collect();
    let joined =
        draft2d::join(&shapes).ok_or_else(|| bad(cmd, "these do not meet end to end (or are not lines, polylines or arcs of one circle)"))?;
    let first = picked.first().cloned().ok_or_else(|| bad(cmd, "nothing to join"))?;
    d.entities.retain(|e| !picked.iter().skip(1).any(|x| x.id == e.id));
    replace_with(cmd, &mut d, &first, vec![joined])?;
    commit(s, d);
    let removed: Vec<String> = picked.iter().skip(1).map(|e| e.id.clone()).collect();
    Ok(json!({"id": first.id, "removed": removed}))
}

fn lengthen_cmd(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "draft2d.lengthen";
    let id = str_(p, "id").ok_or_else(|| bad(cmd, "`id` must name an entity"))?;
    let at = req_vec2(cmd, p, "at")?;
    let total = num(p, "total");
    let delta = num(p, "delta").unwrap_or(0.0);
    if total.is_none() && p.get("delta").is_none() {
        return Err(bad(cmd, "give `delta` (mm) or `total` (mm)"));
    }
    let mut d = page(s);
    let e = editable_entity(cmd, &d, id)?.clone();
    let sh = draft2d::lengthen(&e.shape, at, delta, total).ok_or_else(|| bad(cmd, "only a line or an arc can be lengthened, and not to nothing"))?;
    replace_with(cmd, &mut d, &e, vec![sh])?;
    commit(s, d);
    Ok(json!({"id": id}))
}

fn stretch_cmd(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "draft2d.stretch";
    let (a, b) = (req_vec2(cmd, p, "lo")?, req_vec2(cmd, p, "hi")?);
    let (lo, hi) = (Vec2::new(a.x.min(b.x), a.y.min(b.y)), Vec2::new(a.x.max(b.x), a.y.max(b.y)));
    let by = req_vec2(cmd, p, "by")?;
    let only: Option<Vec<String>> = p.get("ids").map(|_| ids(cmd, p)).transpose()?;
    let mut d = page(s);
    let mut changed = Vec::new();
    for i in 0..d.entities.len() {
        let Some(e) = d.entities.get(i) else { continue };
        if !d.editable(e) || only.as_ref().is_some_and(|o| !o.contains(&e.id)) {
            continue;
        }
        if let Some(sh) = draft2d::stretch(&e.shape, lo, hi, by) {
            changed.push(e.id.clone());
            if let Some(m) = d.entities.get_mut(i) {
                m.shape = sh;
            }
        }
    }
    commit(s, d);
    Ok(json!({"changed": changed}))
}

fn dimstyle(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "draft2d.dimstyle";
    let mut d = page(s);
    let mut st = d.dim_style_or_default();
    for (k, v, lo, hi) in [("text", &mut st.text, 0.1, 100.0), ("arrow", &mut st.arrow, 0.0, 100.0), ("baseline", &mut st.baseline, 0.5, 200.0)] {
        if let Some(x) = num(p, k) {
            if !(lo..=hi).contains(&x) {
                return Err(bad(cmd, format!("`{k}` must be {lo} to {hi} mm")));
            }
            *v = x;
        }
    }
    if let Some(x) = num(p, "decimals") {
        if !(0.0..=6.0).contains(&x) {
            return Err(bad(cmd, "`decimals` must be 0 to 6"));
        }
        st.decimals = x.round() as u8;
    }
    d.dim_style = Some(st.clone());
    commit(s, d);
    Ok(json!({"style": st}))
}

fn block(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "draft2d.block";
    let name =
        str_(p, "name").map(str::trim).filter(|n| !n.is_empty() && n.len() <= 100).ok_or_else(|| bad(cmd, "`name` must name the block"))?.to_string();
    let ids = ids(cmd, p)?;
    let base = req_vec2(cmd, p, "base")?;
    let mut d = page(s);
    let picked: Vec<draft2d::DraftEntity> = d.entities.iter().filter(|e| ids.contains(&e.id) && d.editable(e)).cloned().collect();
    if picked.is_empty() {
        return Err(bad(cmd, "select the objects the block is made of"));
    }
    if picked.len() > draft2d::MAX_BLOCK_SHAPES {
        return Err(bad(cmd, format!("a block holds at most {} objects", draft2d::MAX_BLOCK_SHAPES)));
    }
    // Its shapes about the base point (a block inside goes in as its shapes).
    let shapes: Vec<Shape> = picked.iter().flat_map(|e| e.shape.world()).map(|sh| sh.map(&|q| q - base, 0.0, false)).collect();
    match d.blocks.iter_mut().find(|b| b.name.eq_ignore_ascii_case(&name)) {
        Some(b) => {
            b.shapes = shapes.clone();
            // Redefined: every placed copy takes the new shapes.
            for e in d.entities.iter_mut() {
                if let Shape::Insert { block, shapes: placed, .. } = &mut e.shape
                    && block.eq_ignore_ascii_case(&name)
                {
                    *placed = shapes.clone();
                }
            }
        }
        None => d.blocks.push(draft2d::Block { name: name.clone(), shapes: shapes.clone() }),
    }
    let mut id = Value::Null;
    if !bool_(p, "keep").unwrap_or(false) {
        let first = picked.first().cloned().ok_or_else(|| bad(cmd, "nothing picked"))?;
        d.entities.retain(|e| !picked.iter().skip(1).any(|x| x.id == e.id));
        let placed = Shape::Insert { block: name.clone(), at: base, scale: 1.0, angle: 0.0, shapes };
        if !placed.valid() {
            return Err(bad(cmd, "these objects cannot make a block"));
        }
        replace_with(cmd, &mut d, &first, vec![placed])?;
        id = json!(first.id);
    }
    commit(s, d);
    Ok(json!({"name": name, "id": id}))
}

fn insert(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "draft2d.insert";
    let name = str_(p, "name").ok_or_else(|| bad(cmd, "`name` must name a block"))?;
    let at = req_vec2(cmd, p, "at")?;
    let scale = num(p, "scale").unwrap_or(1.0);
    let angle = num(p, "angle").unwrap_or(0.0);
    let mut d = page(s);
    let b = d.blocks.iter().find(|b| b.name.eq_ignore_ascii_case(name)).cloned().ok_or_else(|| bad(cmd, format!("no block `{name}` on the page")))?;
    let sh = Shape::Insert { block: b.name, at, scale, angle, shapes: b.shapes };
    if !sh.valid() {
        return Err(bad(cmd, "the scale must be more than 0 and the numbers sensible"));
    }
    let id = d.add(sh).map_err(|m| bad(cmd, m))?;
    commit(s, d);
    Ok(json!({"id": id}))
}

fn edit(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "draft2d.edit";
    let id = str_(p, "id").ok_or_else(|| bad(cmd, "`id` must name an entity"))?;
    let sh = shape_of(cmd, p.get("shape").ok_or_else(|| bad(cmd, "`shape` is required"))?)?;
    let mut d = page(s);
    editable_entity(cmd, &d, id)?;
    if let Some(t) = d.entities.iter_mut().find(|e| e.id == id) {
        t.shape = sh;
    }
    commit(s, d);
    Ok(json!({"id": id}))
}

fn set(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "draft2d.set";
    let ids = ids(cmd, p)?;
    let mut d = page(s);
    let layer = str_(p, "layer").map(str::to_string);
    if let Some(l) = &layer
        && d.layer(l).is_none()
    {
        return Err(bad(cmd, format!("no layer `{l}`")));
    }
    let color = match p.get("color") {
        None => None,
        Some(Value::Null) => Some(None),
        Some(v) => Some(Some(v.as_u64().filter(|c| *c <= 255).ok_or_else(|| bad(cmd, "`color` must be 0…255 or null"))? as u8)),
    };
    let editable: Vec<bool> = d.entities.iter().map(|e| ids.contains(&e.id) && d.editable(e)).collect();
    let mut changed = 0;
    for (e, ok) in d.entities.iter_mut().zip(editable) {
        if !ok {
            continue;
        }
        if let Some(l) = &layer {
            e.layer = l.clone();
        }
        if let Some(c) = color {
            e.color = c;
        }
        changed += 1;
    }
    commit(s, d);
    Ok(json!({"changed": changed}))
}

fn layer(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "draft2d.layer";
    let name = str_(p, "name").map(str::trim).filter(|n| !n.is_empty() && n.len() <= 120).ok_or_else(|| bad(cmd, "`name` must be a layer name"))?;
    let mut d = page(s);
    if bool_(p, "delete") == Some(true) {
        if name == "0" {
            return Err(bad(cmd, "layer 0 cannot be deleted"));
        }
        d.layers.retain(|l| l.name != name);
        for e in d.entities.iter_mut().filter(|e| e.layer == name) {
            e.layer = "0".into();
        }
        if d.current == name {
            d.current = "0".into();
        }
        commit(s, d.clone());
        return Ok(json!({"layers": d.layers, "current": d.current}));
    }
    if d.layer(name).is_none() {
        if d.layers.len() >= draft2d::MAX_LAYERS {
            return Err(bad(cmd, format!("a page holds at most {} layers", draft2d::MAX_LAYERS)));
        }
        d.layers.push(DraftLayer { name: name.to_string(), ..DraftLayer::default() });
    }
    let mut name = name.to_string();
    if let Some(new) = str_(p, "rename").map(str::trim).filter(|n| !n.is_empty() && n.len() <= 120 && *n != name) {
        if d.layer(new).is_some() {
            return Err(bad(cmd, format!("a layer `{new}` already exists")));
        }
        if name == "0" {
            return Err(bad(cmd, "layer 0 cannot be renamed"));
        }
        for e in d.entities.iter_mut().filter(|e| e.layer == name) {
            e.layer = new.to_string();
        }
        if d.current == name {
            d.current = new.to_string();
        }
        if let Some(l) = d.layers.iter_mut().find(|l| l.name == name) {
            l.name = new.to_string();
        }
        name = new.to_string();
    }
    let l = d.layers.iter_mut().find(|l| l.name == name).ok_or_else(|| bad(cmd, "the layer is gone"))?;
    if let Some(c) = p.get("color") {
        l.color = c.as_u64().filter(|c| (1..=255).contains(c)).ok_or_else(|| bad(cmd, "`color` must be an AutoCAD colour number 1…255"))? as u8;
    }
    if let Some(v) = bool_(p, "visible") {
        l.visible = v;
    }
    if let Some(v) = bool_(p, "locked") {
        l.locked = v;
    }
    if let Some(t) = str_(p, "linetype") {
        if !matches!(t, "continuous" | "dashed" | "hidden" | "center") {
            return Err(bad(cmd, "`linetype` must be continuous, dashed, hidden or center"));
        }
        l.linetype = t.to_string();
    }
    if bool_(p, "current") == Some(true) {
        d.current = name.clone();
    }
    commit(s, d.clone());
    Ok(json!({"layers": d.layers, "current": d.current}))
}

fn clear(s: &mut Session, _: &Value) -> Result<Value> {
    let mut d = page(s);
    let n = d.entities.len();
    d.entities.clear();
    commit(s, d);
    Ok(json!({"removed": n}))
}

/// The page's shown entities as DXF entities and layers (dimensions and their arrows as lines and text).
pub fn to_dxf(d: &Draft2d) -> (Vec<DxfLayer>, Vec<DxfEntity>) {
    let style = d.dim_style_or_default();
    let layers = d
        .layers
        .iter()
        .map(|l| DxfLayer {
            name: l.name.clone(),
            color: i16::from(l.color.max(1)),
            linetype: match l.linetype.as_str() {
                "dashed" => DxfLinetype::Dashed,
                "hidden" => DxfLinetype::Hidden,
                "center" => DxfLinetype::Center,
                _ => DxfLinetype::Continuous,
            },
        })
        .collect();
    let mut out = Vec::new();
    for e in d.entities.iter().filter(|e| d.shown(e)) {
        let mut push = |shape: DxfShape| out.push(DxfEntity { layer: e.layer.clone(), shape });
        // A block's shapes as they stand on the page.
        for sh in e.shape.world() {
            match &sh {
                Shape::Ellipse { .. } | Shape::Spline { .. } => push(DxfShape::Polyline { points: draft2d::sample(&sh) }),
                Shape::Insert { .. } => {}
                Shape::Line { a, b } => push(DxfShape::Line(*a, *b)),
                Shape::Circle { c, r } => push(DxfShape::Circle { c: *c, r: *r }),
                Shape::Arc { c, r, start, end } => push(DxfShape::Arc { c: *c, r: *r, a0: *start, a1: *end }),
                Shape::Polyline { pts, closed } => {
                    let mut pts = pts.clone();
                    if *closed && let Some(f) = pts.first().copied() {
                        pts.push(f);
                    }
                    push(DxfShape::Polyline { points: pts });
                }
                Shape::Text { at, height, angle, text } => {
                    let dir = Vec2::from_angle(angle.to_radians());
                    let w = height * 0.7 * text.chars().count() as f64;
                    push(DxfShape::Text { at: *at + dir * (w / 2.0), height: *height, angle_deg: *angle, text: text.clone() });
                }
                Shape::Hatch { loops, pattern, .. } => {
                    // As lines (a solid fill as its boundary).
                    if pattern == "SOLID" {
                        for l in loops {
                            let mut pts = l.clone();
                            if let Some(f) = pts.first().copied() {
                                pts.push(f);
                            }
                            push(DxfShape::Polyline { points: pts });
                        }
                    } else {
                        for (a, b) in draft2d::hatch_lines(&sh, None) {
                            push(DxfShape::Line(a, b));
                        }
                    }
                }
                Shape::Dim { text, .. } => {
                    let Some(l) = draft2d::dim_layout(&sh) else { continue };
                    for (a, b) in &l.lines {
                        push(DxfShape::Line(*a, *b));
                    }
                    for (tip, dir) in &l.arrows {
                        let back = *tip - *dir * style.arrow;
                        let n = dir.perp() * (style.arrow * 0.2);
                        push(DxfShape::Polyline { points: vec![back + n, *tip, back - n, back + n] });
                    }
                    let value = dim_text_with(&sh, text, style.decimals);
                    let mut ang = l.text_dir.angle().to_degrees();
                    if !(-90.0..=90.0).contains(&ang) {
                        ang += 180.0;
                    }
                    let up = Vec2::from_angle(ang.to_radians()).perp();
                    push(DxfShape::Text { at: l.text_at + up * 1.0, height: style.text, angle_deg: ang, text: value });
                }
            }
        }
    }
    (layers, out)
}

/// The words a dimension shows: its own text, else the measured value (`%%c` before a diameter, R before a radius).
pub fn dim_text(s: &Shape, text: &str) -> String {
    dim_text_with(s, text, 2)
}

/// As `dim_text`, to `decimals` places (DIMSTYLE).
pub fn dim_text_with(s: &Shape, text: &str, decimals: u8) -> String {
    if !text.is_empty() {
        return text.to_string();
    }
    let Some(v) = s.measured() else { return String::new() };
    let n = format!("{v:.*}", usize::from(decimals.min(8)));
    let n = n.trim_end_matches('0').trim_end_matches('.').to_string();
    match s {
        Shape::Dim { dim: DimKind::Diameter, .. } => format!("%%c{n}"),
        Shape::Dim { dim: DimKind::Radius, .. } => format!("R{n}"),
        Shape::Dim { dim: DimKind::Angular, .. } => format!("{n}%%d"),
        _ => n,
    }
}

fn export_dxf(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "draft2d.export_dxf";
    let path = str_(p, "path").filter(|x| !x.is_empty()).ok_or_else(|| bad(cmd, "`path` must name the file to write"))?;
    let (layers, ents) = to_dxf(&page(s));
    let text = solidcraft_io::write_dxf_r12(&layers, &ents);
    solidcraft_io::vfs::write(path, text.as_bytes()).map_err(|e| EngineError::Other(format!("{path}: {e}")))?;
    Ok(json!({"path": path, "entities": ents.len()}))
}

/// What a DXF entity becomes on the page.
fn from_geom(g: &Geom2) -> Option<Shape> {
    let poly = |pts: Vec<Vec2>| (pts.len() >= 2).then_some(Shape::Polyline { pts, closed: false });
    let s = match g {
        Geom2::Point(_) => return None,
        Geom2::Line(a, b) => Shape::Line { a: *a, b: *b },
        Geom2::Circle(c, r) => Shape::Circle { c: *c, r: *r },
        Geom2::Arc { c, a, b } => Shape::Arc { c: *c, r: c.dist(*a), start: (*a - *c).angle().to_degrees(), end: (*b - *c).angle().to_degrees() },
        Geom2::Ellipse { c, major, minor } => {
            poly((0..=96).map(|i| solidcraft_sketch::ellipse_point(*c, *major, *minor, i as f64 / 96.0 * std::f64::consts::TAU)).collect())?
        }
        Geom2::Spline { pts, control, degree } => poly(solidcraft_sketch::spline_polyline_mode(pts, *control, *degree, false))?,
        Geom2::Conic { a, apex, b, rho } => poly((0..=32).map(|i| solidcraft_sketch::conic_point(*a, *apex, *b, *rho, i as f64 / 32.0)).collect())?,
        Geom2::Text { text, at, height, angle } => Shape::Text { at: *at, height: *height, angle: angle.to_degrees(), text: text.clone() },
    };
    s.valid().then_some(s)
}

/// Points joined end to end into runs (closed when they come back to their start).
fn chain_segments(segs: &[(Vec2, Vec2)]) -> Vec<(Vec<Vec2>, bool)> {
    let tol = 1e-3;
    // The same edge drawn twice (as along a seam) counts once.
    let key = |p: Vec2| ((p.x / tol).round() as i64, (p.y / tol).round() as i64);
    let mut seen = std::collections::HashSet::new();
    let mut left: Vec<(Vec2, Vec2)> = Vec::new();
    for (a, b) in segs.iter().copied().filter(|(a, b)| a.dist(*b) > 1e-9) {
        let (ka, kb) = (key(a), key(b));
        if seen.insert(if ka <= kb { (ka, kb) } else { (kb, ka) }) {
            left.push((a, b));
        }
    }
    let mut out = Vec::new();
    while let Some((a, b)) = left.pop() {
        let mut run = vec![a, b];
        while let (Some(end), Some(start)) = (run.last().copied(), run.first().copied()) {
            if run.len() > 2 && end.dist(start) < tol {
                break;
            }
            if let Some(i) = left.iter().position(|(p, q)| p.dist(end) < tol || q.dist(end) < tol) {
                let (p, q) = left.swap_remove(i);
                run.push(if p.dist(end) < tol { q } else { p });
            } else if let Some(i) = left.iter().position(|(p, q)| p.dist(start) < tol || q.dist(start) < tol) {
                let (p, q) = left.swap_remove(i);
                run.insert(0, if p.dist(start) < tol { q } else { p });
            } else {
                break;
            }
            if run.len() > 100_000 {
                break;
            }
        }
        let closed = run.len() > 3 && run.first().zip(run.last()).is_some_and(|(f, l)| f.dist(*l) < tol);
        if closed {
            run.pop();
        }
        out.push((run, closed));
    }
    out
}

/// The circle through three points.
fn circle3(a: Vec2, b: Vec2, c: Vec2) -> Option<(Vec2, f64)> {
    let d = 2.0 * (a.x * (b.y - c.y) + b.x * (c.y - a.y) + c.x * (a.y - b.y));
    if d.abs() < 1e-12 {
        return None;
    }
    let (a2, b2, c2) = (a.dot(a), b.dot(b), c.dot(c));
    let o = Vec2::new((a2 * (b.y - c.y) + b2 * (c.y - a.y) + c2 * (a.y - b.y)) / d, (a2 * (c.x - b.x) + b2 * (a.x - c.x) + c2 * (b.x - a.x)) / d);
    Some((o, o.dist(a)))
}

/// A run of points (from a drawing of the model, where round edges come as many short lines)
/// as shapes again: a closed run on a circle is a circle; else straight runs are lines and
/// runs that turn steadily on a circle are arcs.
fn shapes_of_run(pts: &[Vec2], closed: bool) -> Vec<Shape> {
    let n = pts.len();
    let mut out = Vec::new();
    if n < 2 {
        return out;
    }
    let tol = |r: f64| (r * 0.004).max(0.02);
    if closed && n >= 8 {
        let c = pts.iter().fold(Vec2::ZERO, |s, p| s + *p) * (1.0 / n as f64);
        let r = pts.iter().map(|p| p.dist(c)).sum::<f64>() / n as f64;
        if r > 1e-6 && pts.iter().all(|p| (p.dist(c) - r).abs() < tol(r)) {
            out.push(Shape::Circle { c, r });
            return out;
        }
    }
    let mut pts = pts.to_vec();
    if closed && let Some(f) = pts.first().copied() {
        pts.push(f);
    }
    let n = pts.len();
    let mut i = 0;
    while i + 1 < n {
        // The longest arc from here: at least four steps, every point on the circle, turning one way.
        let mut arc_end = None;
        let mut j = i + 4;
        while j < n {
            let Some((c, r)) = circle3(pts[i], pts[(i + j) / 2], pts[j]) else { break };
            let turn = (pts[i + 1] - pts[i]).cross(pts[i + 2] - pts[i + 1]).signum();
            let fits = r < 1e5
                && (i..=j).all(|k| (pts[k].dist(c) - r).abs() < tol(r))
                && (i + 1..j).all(|k| (pts[k] - pts[k - 1]).cross(pts[k + 1] - pts[k]).signum() == turn);
            if !fits {
                break;
            }
            arc_end = Some((j, c, r, turn));
            j += 1;
        }
        if let Some((j, c, r, turn)) = arc_end {
            let (a0, a1) = ((pts[i] - c).angle().to_degrees(), (pts[j] - c).angle().to_degrees());
            let arc = if turn > 0.0 { Shape::Arc { c, r, start: a0, end: a1 } } else { Shape::Arc { c, r, start: a1, end: a0 } };
            if arc.valid() {
                out.push(arc);
                i = j;
                continue;
            }
        }
        // The longest straight run from here.
        let mut k = i + 1;
        while k + 1 < n {
            let (a, b) = (pts[i], pts[k + 1]);
            let Some(u) = (b - a).normalized() else { break };
            if (i + 1..=k).all(|m| (pts[m] - a).cross(u).abs() < 0.01) {
                k += 1;
            } else {
                break;
            }
        }
        let line = Shape::Line { a: pts[i], b: pts[k] };
        if line.valid() {
            out.push(line);
        }
        i = k;
    }
    out
}

fn from_model(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "draft2d.from_model";
    use std::f64::consts::{FRAC_PI_2, PI};
    let (yaw, pitch) = match str_(p, "view").unwrap_or("top") {
        "top" => (0.0, FRAC_PI_2),
        "bottom" => (0.0, -FRAC_PI_2),
        "front" => (0.0, 0.0),
        "back" => (PI, 0.0),
        "right" => (-FRAC_PI_2, 0.0),
        "left" => (FRAC_PI_2, 0.0),
        _ => return Err(bad(cmd, "`view` must be top, front, right, left, back or bottom")),
    };
    let cam =
        solidcraft_render::Camera { target: solidcraft_geom::Vec3::ZERO, yaw, pitch, roll: 0.0, distance: 2000.0, fov: 0.0, ..Default::default() };
    let r = super::view_dxf::export(s, &json!({"camera": cam, "hidden": "omit", "tolerance": 0.01}))
        .map_err(|e| bad(cmd, format!("the model cannot be drawn: {e}")))?;
    let text = r["dxf"].as_str().unwrap_or_default();
    let geom = solidcraft_io::read_dxf(text).map_err(|e| bad(cmd, e.to_string()))?;
    let mut segs = Vec::new();
    let mut other = Vec::new();
    for g in &geom {
        match g {
            Geom2::Line(a, b) => segs.push((*a, *b)),
            g => other.extend(from_geom(g)),
        }
    }
    if segs.len() > 400_000 {
        return Err(bad(cmd, "the model is too detailed to draw on the page"));
    }
    let mut shapes = other;
    for (run, closed) in chain_segments(&segs) {
        shapes.extend(shapes_of_run(&run, closed));
    }
    let shapes = join_arcs(shapes);
    if shapes.is_empty() {
        return Err(bad(cmd, "no edges seen from that side: show a body first"));
    }
    let by = p.get("at").and_then(vec2).unwrap_or(Vec2::ZERO);
    let mut d = page(s);
    let keep = on_layer(cmd, &mut d, p)?;
    let (mut circles, mut arcs, mut lines) = (0, 0, 0);
    let mut out = Vec::new();
    for sh in shapes {
        match sh {
            Shape::Circle { .. } => circles += 1,
            Shape::Arc { .. } => arcs += 1,
            _ => lines += 1,
        }
        let sh = if by == Vec2::ZERO { sh } else { sh.map(&|q| q + by, 0.0, false) };
        out.push(d.add(sh).map_err(|m| bad(cmd, m))?);
    }
    d.current = keep;
    commit(s, d);
    Ok(json!({"ids": out, "circles": circles, "arcs": arcs, "lines": lines}))
}

/// Arcs of one circle (the pieces a hole's edge comes in where it crosses a curved face) put
/// back together: a full turn of them becomes the circle.
fn join_arcs(shapes: Vec<Shape>) -> Vec<Shape> {
    // Arcs within 0.05 mm of one centre and radius; a circle when they go round nearly all of it.
    let mut groups: Vec<(Vec2, f64, [bool; 360], Vec<Shape>)> = Vec::new();
    let mut out = Vec::new();
    for sh in shapes {
        let Shape::Arc { c, r, start, end } = sh else {
            out.push(sh);
            continue;
        };
        let k = match groups.iter().position(|g| g.0.dist(c) < 0.05 && (g.1 - r).abs() < 0.05) {
            Some(k) => k,
            None => {
                if groups.len() > 10_000 {
                    out.push(sh);
                    continue;
                }
                groups.push((c, r, [false; 360], Vec::new()));
                groups.len() - 1
            }
        };
        if let Some(g) = groups.get_mut(k) {
            // Start and end are degrees, counter-clockwise.
            let (a0, sweep) = (start.rem_euclid(360.0), (end - start).rem_euclid(360.0));
            let n = sweep.ceil() as usize;
            for d in 0..n.min(360) {
                if let Some(b) = g.2.get_mut(((a0 + d as f64).floor() as usize) % 360) {
                    *b = true;
                }
            }
            g.3.push(sh);
        }
    }
    let mut circles = Vec::new();
    for (c, r, seen, arcs) in groups {
        // Three quarters round in pieces: a hole whose edge crosses curved faces (short
        // straight pieces fill the gaps, and go with it).
        if arcs.len() > 2 && seen.iter().filter(|b| **b).count() >= 270 {
            let round = |v: f64| (v * 100.0).round() / 100.0;
            circles.push((Vec2::new(round(c.x), round(c.y)), round(r)));
        } else {
            out.extend(arcs);
        }
    }
    let on = |p: Vec2| circles.iter().any(|(c, r)| (p.dist(*c) - r).abs() < 0.06);
    out.retain(|sh| !matches!(sh, Shape::Line { a, b } if on(*a) && on(*b)));
    out.extend(circles.into_iter().map(|(c, r)| Shape::Circle { c, r }));
    out
}

fn import_dxf(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "draft2d.import_dxf";
    let text = match (str_(p, "text"), str_(p, "path")) {
        (Some(t), _) => t.to_string(),
        (None, Some(path)) => {
            let bytes = solidcraft_io::vfs::read(path, solidcraft_io::MAX_DRAWING_BYTES).map_err(|e| EngineError::Other(format!("{path}: {e}")))?;
            String::from_utf8_lossy(&bytes).into_owned()
        }
        _ => return Err(bad(cmd, "give `path` (a .dxf file) or `text`")),
    };
    let geom = solidcraft_io::read_dxf(&text).map_err(|e| bad(cmd, e.to_string()))?;
    let by = p.get("at").and_then(vec2).unwrap_or(Vec2::ZERO);
    let mut d = page(s);
    let keep = on_layer(cmd, &mut d, p)?;
    let mut out = Vec::new();
    for g in &geom {
        if let Some(sh) = from_geom(g) {
            let sh = if by == Vec2::ZERO { sh } else { sh.map(&|q| q + by, 0.0, false) };
            out.push(d.add(sh).map_err(|m| bad(cmd, m))?);
        }
    }
    d.current = keep;
    if out.is_empty() {
        return Err(bad(cmd, "the file holds nothing to draw"));
    }
    commit(s, d);
    Ok(json!({"ids": out}))
}

#[cfg(test)]
#[path = "draft2d_tests.rs"]
mod tests;
