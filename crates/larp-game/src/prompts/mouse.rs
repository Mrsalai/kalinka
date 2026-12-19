//! A mouse drawn in place of the mouse buttons' and movements' labels: a
//! vertical outline split into two buttons, a wheel and the palm, from
//! lines and arcs as [`super::playstation`] draws its symbols. What is to be
//! pressed (a button, the wheel, a side button) or the way to move is
//! picked out: in its own colour where the icon has a shape to spare for it
//! (the hook can redraw an icon's shapes, not add any), else filled in the
//! outline's colour.

use std::f64::consts::PI;

use larp_formats::gfx::{Contour, Edge, Point};

use super::CELL_TWIPS;

/// A point in twips, y down, before it is rounded.
type Twips = [f64; 2];

/// The mouse's outline: half its width and half its height, in twips of
/// an icon's cell, and the width of its edge and of the lines inside it.
const HALF_WIDTH: f64 = 290.0;
const HALF_HEIGHT: f64 = 430.0;
const EDGE: f64 = 80.0;
const LINE: f64 = 64.0;
/// Where the buttons end, as a share of the inside's height from its top.
const BUTTONS: f64 = 0.44;
/// The wheel's slot: half its width and height, and the frame around it.
const WHEEL: [f64; 2] = [38.0, 68.0];
const WHEEL_FRAME: f64 = 42.0;
/// A side button: its width, half its height and its gap from the outline.
const SIDE: [f64; 3] = [70.0, 120.0, 30.0];
/// How far down the outline the side buttons sit, as a share of half its
/// height from the middle: forward (M5) above, back (M4) below.
const FORWARD_AT: f64 = 0.05;
const BACK_AT: f64 = 0.30;
/// A movement's arrow: its width and length.
const ARROW: [f64; 2] = [190.0, 130.0];
/// The mouse beside an arrow is this much smaller, moved this far away
/// from the arrow, with the arrow this far from its outline.
const BESIDE_ARROW: f64 = 0.72;
const AWAY_FROM_ARROW: f64 = 110.0;
const ARROW_GAP: f64 = 50.0;
/// With arrows all round: the mouse's size, the arrows' and their gap.
const AMID_ARROWS: f64 = 0.62;
const ROUND_ARROWS: f64 = 0.8;
const ROUND_ARROW_GAP: f64 = 70.0;
/// Points on each half circle of an outline.
const ARC_STEPS: u32 = 16;
const WHEEL_ARC_STEPS: u32 = 8;

/// What a mouse icon picks out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Part {
    Left,
    Right,
    Wheel,
    Back,
    Forward,
    None,
}

/// A way to move the mouse.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Way {
    Up,
    Down,
    Left,
    Right,
}

/// The drawing of a mouse label: the outline, and what is picked out. The
/// outline has a hole where a picked-out button is, which the picked-out
/// contours fill exactly.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Drawing {
    pub(super) outline: Vec<Contour>,
    pub(super) picked: Vec<Contour>,
}

impl Drawing {
    /// All of it in one colour: the picked-out buttons left uncut, and
    /// what lies outside the outline added to it.
    pub(super) fn one_colour(label: &str) -> Option<Vec<Contour>> {
        let parts = parts(label)?;
        let mut contours = parts.outline;
        contours.extend(parts.holes.into_iter().filter(|(_, picked)| !picked).map(|(hole, _)| hole));
        contours.extend(parts.outside);
        Some(rounded_all(&contours))
    }

    /// The outline and the picked-out parts apart, for two colours.
    pub(super) fn two_colours(label: &str) -> Option<Self> {
        let parts = parts(label)?;
        let mut outline = parts.outline;
        let mut picked = Vec::new();
        for (hole, is_picked) in parts.holes {
            if is_picked {
                picked.push(filled(&hole));
            }
            outline.push(hole);
        }
        picked.extend(parts.outside);
        Some(Self {
            outline: rounded_all(&outline),
            picked: rounded_all(&picked),
        })
    }
}

/// Whether `label` is one of the mouse's labels ([`super::key_label`] and
/// [`super::right_stick_mouse_labels`]).
pub(super) fn is_mouse(label: &str) -> bool {
    what(label).is_some()
}

/// The mouse's part or way a label names: `Err` for a way to move, `Ok`
/// for a part, `None` for no mouse label.
fn what(label: &str) -> Option<Result<Part, Option<Way>>> {
    Some(match label {
        "LMB" => Ok(Part::Left),
        "RMB" => Ok(Part::Right),
        "MMB" => Ok(Part::Wheel),
        "M4" => Ok(Part::Back),
        "M5" => Ok(Part::Forward),
        "M\u{2191}" => Err(Some(Way::Up)),
        "M\u{2193}" => Err(Some(Way::Down)),
        "M\u{2190}" => Err(Some(Way::Left)),
        "M\u{2192}" => Err(Some(Way::Right)),
        "Mouse" => Err(None),
        _ => return None,
    })
}

/// A mouse icon before its colours are chosen: the filled outline, the
/// holes in it (each marked when picked out), and the picked-out contours
/// outside it.
struct Parts {
    outline: Vec<Contour<Twips>>,
    holes: Vec<(Contour<Twips>, bool)>,
    outside: Vec<Contour<Twips>>,
}

fn parts(label: &str) -> Option<Parts> {
    let middle = f64::from(CELL_TWIPS) / 2.0;
    Some(match what(label)? {
        Ok(part @ (Part::Back | Part::Forward)) => mouse([middle + SIDE[0] - SIDE[2], middle], 1.0, part),
        Ok(part) => mouse([middle, middle], 1.0, part),
        Err(None) => {
            let mut parts = mouse([middle, middle], AMID_ARROWS, Part::None);
            let reach = [
                HALF_WIDTH * AMID_ARROWS + ROUND_ARROW_GAP,
                HALF_HEIGHT * AMID_ARROWS + ROUND_ARROW_GAP,
            ];
            for way in [Way::Up, Way::Down, Way::Left, Way::Right] {
                let [x, y] = step(way);
                parts.outside.push(arrow(
                    [middle + x * reach[0], middle + y * reach[1]],
                    way,
                    ROUND_ARROWS,
                ));
            }
            parts
        }
        Err(Some(way)) => {
            let [x, y] = step(way);
            let centre = [
                middle - x * AWAY_FROM_ARROW,
                middle - y * AWAY_FROM_ARROW,
            ];
            let mut parts = mouse(centre, BESIDE_ARROW, Part::None);
            let reach = [
                HALF_WIDTH * BESIDE_ARROW + ARROW_GAP,
                HALF_HEIGHT * BESIDE_ARROW + ARROW_GAP,
            ];
            let tail = if x == 0.0 {
                [middle, centre[1] + y * reach[1]]
            } else {
                [centre[0] + x * reach[0], middle]
            };
            parts.outside.push(arrow(tail, way, 1.0));
            parts
        }
    })
}

/// The unit step of a way, y down.
fn step(way: Way) -> Twips {
    match way {
        Way::Up => [0.0, -1.0],
        Way::Down => [0.0, 1.0],
        Way::Left => [-1.0, 0.0],
        Way::Right => [1.0, 0.0],
    }
}

/// An upright oval: two half circles `half[0]` across joined by straight
/// sides, `half[1]` from the middle to each end.
fn oval([x, y]: Twips, [half_width, half_height]: [f64; 2], steps: u32) -> Vec<Twips> {
    let radius = half_width;
    let (top, bottom) = (y - half_height + radius, y + half_height - radius);
    let at = |angle: f64, middle: f64| [x + radius * angle.cos(), middle + radius * angle.sin()];
    let count = f64::from(steps);
    let upper = (0..=steps).map(|i| at(PI + PI * f64::from(i) / count, top));
    let lower = (0..=steps).map(|i| at(PI * f64::from(i) / count, bottom));
    upper.chain(lower).collect()
}

/// The part of the polygon `points` where `inside` holds, the crossings
/// found by `cross`: one side of a straight line.
fn clip(
    points: &[Twips],
    inside: impl Fn(Twips) -> bool,
    cross: impl Fn(Twips, Twips) -> Twips,
) -> Vec<Twips> {
    let mut kept = Vec::new();
    for (index, &point) in points.iter().enumerate() {
        let before = points[(index + points.len() - 1) % points.len()];
        if inside(point) {
            if !inside(before) {
                kept.push(cross(before, point));
            }
            kept.push(point);
        } else if inside(before) {
            kept.push(cross(before, point));
        }
    }
    kept
}

/// The part of `points` on one side of the upright line through `x`.
fn clip_x(points: &[Twips], x: f64, below: bool) -> Vec<Twips> {
    clip(
        points,
        |p| (p[0] <= x) == below,
        |a, b| [x, a[1] + (x - a[0]) / (b[0] - a[0]) * (b[1] - a[1])],
    )
}

/// The part of `points` on one side of the level line through `y`.
fn clip_y(points: &[Twips], y: f64, below: bool) -> Vec<Twips> {
    clip(
        points,
        |p| (p[1] <= y) == below,
        |a, b| [a[0] + (y - a[1]) / (b[1] - a[1]) * (b[0] - a[0]), y],
    )
}

/// `points` with a step cut into its upright edge on `x`, in to `deep`
/// from `top` to `bottom`: room for the wheel's frame.
fn notch(points: &[Twips], x: f64, deep: f64, top: f64, bottom: f64) -> Vec<Twips> {
    let mut stepped = Vec::new();
    for (index, &point) in points.iter().enumerate() {
        let next = points[(index + 1) % points.len()];
        stepped.push(point);
        let on_edge = |p: Twips| (p[0] - x).abs() < 1e-6;
        if on_edge(point)
            && on_edge(next)
            && point[1].min(next[1]) < top
            && point[1].max(next[1]) > bottom
        {
            let (first, last) = if next[1] > point[1] { (top, bottom) } else { (bottom, top) };
            stepped.extend([[x, first], [deep, first], [deep, last], [x, last]]);
        }
    }
    stepped
}

/// A mouse around `centre`, `scale` times the full size, `picked` picked
/// out.
fn mouse(centre: Twips, scale: f64, picked: Part) -> Parts {
    let [x, y] = centre;
    let (half_width, half_height) = (HALF_WIDTH * scale, HALF_HEIGHT * scale);
    let (edge, line) = (EDGE * scale, LINE * scale);
    let inside = oval(centre, [half_width - edge, half_height - edge], ARC_STEPS);
    let top = y - half_height + edge;
    let divide = top + BUTTONS * 2.0 * (half_height - edge);
    let [wheel_width, wheel_height] = WHEEL.map(|size| size * scale);
    let frame = WHEEL_FRAME * scale;
    let wheel_y = (top + divide) / 2.0;
    let (notch_top, notch_bottom) = (
        wheel_y - wheel_height - frame,
        wheel_y + wheel_height + frame,
    );
    let button = |below: bool| {
        let side = if below { -1.0 } else { 1.0 };
        let half = clip_y(&clip_x(&inside, x + side * line / 2.0, below), divide - line / 2.0, true);
        notch(
            &half,
            x + side * line / 2.0,
            x + side * (wheel_width + frame),
            notch_top,
            notch_bottom,
        )
    };
    let holes = [
        (button(true), picked == Part::Left),
        (button(false), picked == Part::Right),
        (oval([x, wheel_y], [wheel_width, wheel_height], WHEEL_ARC_STEPS), picked == Part::Wheel),
        (clip_y(&inside, divide + line / 2.0, false), false),
    ];
    let mut outside = Vec::new();
    if matches!(picked, Part::Back | Part::Forward) {
        let [width, half, gap] = SIDE.map(|size| size * scale);
        let at = if picked == Part::Forward { FORWARD_AT } else { BACK_AT };
        let side_y = y + at * half_height;
        let right = x - half_width - gap;
        outside.push(polygon(
            &[
                [right - width, side_y - half],
                [right, side_y - half],
                [right, side_y + half],
                [right - width, side_y + half],
            ],
            true,
        ));
    }
    Parts {
        outline: vec![polygon(&oval(centre, [half_width, half_height], ARC_STEPS), true)],
        holes: holes
            .into_iter()
            .map(|(points, is_picked)| (polygon(&points, false), is_picked))
            .collect(),
        outside,
    }
}

/// The arrow of `way`, its back's middle at `tail`, `scale` times full size.
fn arrow(tail: Twips, way: Way, scale: f64) -> Contour<Twips> {
    let [width, length] = ARROW.map(|size| size * scale);
    let [x, y] = step(way);
    // Across the way: a quarter turn of the step.
    let [u, v] = [-y, x];
    polygon(
        &[
            [tail[0] + x * length, tail[1] + y * length],
            [tail[0] + u * width / 2.0, tail[1] + v * width / 2.0],
            [tail[0] - u * width / 2.0, tail[1] - v * width / 2.0],
        ],
        true,
    )
}

/// Twice the signed area of a polygon: above zero when it runs clockwise
/// on the screen (y down). As in [`super::playstation`].
fn turning(points: &[Twips]) -> f64 {
    let next = points.iter().cycle().skip(1);
    points
        .iter()
        .zip(next)
        .map(|(a, b)| a[0] * b[1] - b[0] * a[1])
        .sum()
}

/// A closed polygon through `points`, clockwise for a filled outline or
/// the other way for a hole, as `gfx::shape` fills them.
fn polygon(points: &[Twips], filled: bool) -> Contour<Twips> {
    let mut points = points.to_vec();
    if (turning(&points) > 0.0) != filled {
        points.reverse();
    }
    let start = points[0];
    Contour {
        start,
        edges: points[1..]
            .iter()
            .chain([&start])
            .map(|&point| Edge::Line(point))
            .collect(),
    }
}

/// A hole turned into a filled outline: the same points the other way
/// round.
fn filled(hole: &Contour<Twips>) -> Contour<Twips> {
    let mut points: Vec<Twips> = std::iter::once(hole.start)
        .chain(hole.edges.iter().map(|edge| edge.points()[1]))
        .collect();
    points.pop();
    polygon(&points, true)
}

// Every point lies inside one icon cell, so the conversion keeps it.
#[expect(clippy::cast_possible_truncation, reason = "a position inside one icon cell")]
fn rounded_all(contours: &[Contour<Twips>]) -> Vec<Contour> {
    contours
        .iter()
        .map(|contour| {
            contour.map(|[x, y]| Point {
                x: x.round() as i32,
                y: y.round() as i32,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{Drawing, is_mouse};
    use crate::prompts::CELL_TWIPS;

    const LABELS: [&str; 10] = [
        "LMB", "RMB", "MMB", "M4", "M5", "M\u{2191}", "M\u{2193}", "M\u{2190}", "M\u{2192}", "Mouse",
    ];

    #[test]
    fn every_mouse_label_is_drawn_closed_inside_the_cell() {
        for label in LABELS {
            assert!(is_mouse(label), "{label}");
            let two = Drawing::two_colours(label).unwrap();
            let one = Drawing::one_colour(label).unwrap();
            for contour in two.outline.iter().chain(&two.picked).chain(&one) {
                let end = contour.edges.last().map(|edge| edge.points()[1]);
                assert_eq!(end, Some(contour.start), "{label}");
                for point in contour.points() {
                    assert!((0..=CELL_TWIPS).contains(&point.x), "{label}");
                    assert!((0..=CELL_TWIPS).contains(&point.y), "{label}");
                }
            }
        }
    }

    #[test]
    fn each_icon_picks_something_out_and_keeps_its_four_holes() {
        for label in LABELS {
            let two = Drawing::two_colours(label).unwrap();
            assert!(!two.picked.is_empty(), "{label}");
            // Outline, four holes; one colour drops a picked hole or adds
            // what lies outside.
            assert_eq!(two.outline.len(), 5, "{label}");
        }
        assert_eq!(Drawing::one_colour("LMB").unwrap().len(), 4);
        assert_eq!(Drawing::one_colour("M4").unwrap().len(), 6);
        assert_eq!(Drawing::one_colour("Mouse").unwrap().len(), 9);
    }

    #[test]
    fn a_picked_button_fills_its_own_hole() {
        let two = Drawing::two_colours("LMB").unwrap();
        // The same corners, whichever the outline starts from.
        let corners = |contour: &larp_formats::gfx::Contour| {
            let mut points: Vec<_> = contour.points().map(|p| (p.x, p.y)).collect();
            points.sort_unstable();
            points.dedup();
            points
        };
        assert_eq!(corners(&two.outline[1]), corners(&two.picked[0]));
    }

    /// The same corners, whichever point a contour starts from.
    fn corners(contour: &larp_formats::gfx::Contour) -> Vec<(i32, i32)> {
        let mut points: Vec<_> = contour.points().map(|p| (p.x, p.y)).collect();
        points.sort_unstable();
        points.dedup();
        points
    }

    #[test]
    fn each_button_label_fills_its_own_button() {
        // The outline's holes, after the outline itself: left, right, wheel, rest.
        for (label, hole) in [("LMB", 1), ("RMB", 2), ("MMB", 3)] {
            let two = Drawing::two_colours(label).unwrap();
            assert_eq!(corners(&two.outline[hole]), corners(&two.picked[0]), "{label}");
            for other in (1..=4).filter(|&other| other != hole) {
                assert_ne!(corners(&two.outline[other]), corners(&two.picked[0]), "{label}");
            }
        }
    }

    #[test]
    fn the_side_buttons_sit_apart_forward_above_back() {
        let middle_y = |label: &str| {
            let two = Drawing::two_colours(label).unwrap();
            let points = corners(&two.picked[0]);
            points.iter().map(|&(_, y)| i64::from(y)).sum::<i64>() / points.len() as i64
        };
        let (back, forward) = (middle_y("M4"), middle_y("M5"));
        assert!(forward < back, "M5 {forward} should sit above M4 {back}");
    }

    #[test]
    fn keys_and_text_are_not_mouse_labels() {
        for label in ["W", "Space", "M", "Shift", "Mouse4"] {
            assert!(!is_mouse(label), "{label}");
        }
    }
}
