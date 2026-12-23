//! A motion study can save a simulation: `rate`, `carries` (parts held by a gripper or moved by a
//! straight or curved conveyor), `shown` (parts shown for part of the time), `marks` (its named steps), `works` (parts formed, filled, bent, cut, welded or checked, cylinders let air in) and the
//! `program` it was made from; an assembly can save `"sensors"` and `"conveyors"`. Older designs have none and need no
//! rewriting; the last release refuses a design that has one (it reads the newer format number).
