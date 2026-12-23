//! Component hull proposals with ECC200 border scoring and projective sampling.
use crate::DetectorMode;
use crate::{Detection, datamatrix, qr_detect::map};
type Point = [f32; 2];
fn cross(a: Point, b: Point, c: Point) -> f32 {
    (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
}
/// Append `point` to the convex chain `chain`, whose first `fixed` points stay.
fn extend_chain(chain: &mut Vec<Point>, fixed: usize, point: Point) {
    while chain.len() > fixed && cross(chain[chain.len() - 2], chain[chain.len() - 1], point) <= 0.
    {
        chain.pop();
    }
    chain.push(point);
}
pub(crate) fn hull(mut points: Vec<Point>) -> Vec<Point> {
    points.sort_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
    points.dedup();
    if points.len() < 4 {
        return points;
    }
    let mut result = Vec::new();
    for &point in &points {
        extend_chain(&mut result, 1, point);
    }
    let fixed = result.len();
    for &point in points.iter().rev().skip(1) {
        extend_chain(&mut result, fixed, point);
    }
    result.pop();
    result
}
pub(crate) fn quad(mut poly: Vec<Point>) -> Option<[Point; 4]> {
    // Twice the area that each point adds to the polygon.
    let area = |poly: &[Point], i: usize| {
        let n = poly.len();
        cross(poly[(i + n - 1) % n], poly[i], poly[(i + 1) % n]).abs()
    };
    let mut areas: Vec<f32> = (0..poly.len()).map(|i| area(&poly, i)).collect();
    while poly.len() > 4 {
        let i = (0..poly.len()).min_by(|&a, &b| areas[a].total_cmp(&areas[b]))?;
        poly.remove(i);
        areas.remove(i);
        let n = poly.len();
        for beside in [(i + n - 1) % n, i % n] {
            areas[beside] = area(&poly, beside);
        }
    }
    if poly.len() != 4 {
        return None;
    }
    Some([poly[0], poly[1], poly[2], poly[3]])
}
// Intersect supporting hull edges to retain a missing white corner. Simply
// deleting hull vertices gives an inscribed quadrilateral and clips that corner.
pub(crate) fn enclosing_quad(
    poly: &[Point],
    pixel_margin: f32,
    limited: &mut bool,
) -> Option<[Point; 4]> {
    if poly.len() < 4 {
        return None;
    }
    let lengths: Vec<f32> = (0..poly.len())
        .map(|i| {
            let p = poly[i];
            let q = poly[(i + 1) % poly.len()];
            (p[0] - q[0]).hypot(p[1] - q[1])
        })
        .collect();
    let mut edges: Vec<_> = (0..poly.len()).collect();
    edges.sort_by(|&a, &b| lengths[b].total_cmp(&lengths[a]));
    *limited |= edges.len() > 12;
    edges.truncate(12);
    edges.sort_unstable();
    let lines: Vec<_> = edges
        .iter()
        .map(|&i| {
            let p = poly[i];
            let q = poly[(i + 1) % poly.len()];
            let a = p[1] - q[1];
            let b = q[0] - p[0];
            [
                a,
                b,
                a * p[0] + b * p[1] - pixel_margin * (a.abs() + b.abs()),
            ]
        })
        .collect();
    // The same ordered edge pair appears in many four-edge combinations.
    // Cache its exact intersection and half-plane violations once. Keep both
    // directions: reversing the floating-point arithmetic need not be bitwise identical.
    let mut intersections = [[None; 12]; 12];
    let mut violations = [[0_u16; 12]; 12];
    for (i, p) in lines.iter().enumerate() {
        for (j, q) in lines.iter().enumerate() {
            if i == j {
                continue;
            }
            let denominator = p[0] * q[1] - q[0] * p[1];
            if denominator.abs() < 1e-5 {
                continue;
            }
            let point = [
                (p[2] * q[1] - q[2] * p[1]) / denominator,
                (p[0] * q[2] - q[0] * p[2]) / denominator,
            ];
            intersections[i][j] = Some(point);
            for (k, l) in lines.iter().enumerate() {
                if l[0] * point[0] + l[1] * point[1] < l[2] - 0.02 {
                    violations[i][j] |= 1 << k;
                }
            }
        }
    }
    let mut best = None;
    let mut best_area = f32::INFINITY;
    for a in 0..lines.len() {
        for b in a + 1..lines.len() {
            for c in b + 1..lines.len() {
                for d in c + 1..lines.len() {
                    let selected = [a, b, c, d];
                    let selected_mask = (1 << a) | (1 << b) | (1 << c) | (1 << d);
                    let mut quad = [[0.; 2]; 4];
                    let mut valid = true;
                    for i in 0..4 {
                        let p = selected[i];
                        let q = selected[(i + 1) % 4];
                        let Some(point) = intersections[p][q] else {
                            valid = false;
                            break;
                        };
                        if violations[p][q] & selected_mask != 0 {
                            valid = false;
                            break;
                        }
                        quad[i] = point;
                    }
                    if !valid {
                        continue;
                    }
                    let area = (0..4)
                        .map(|i| {
                            let p = quad[i];
                            let q = quad[(i + 1) % 4];
                            p[0] * q[1] - p[1] * q[0]
                        })
                        .sum::<f32>()
                        * 0.5;
                    if area > 0. && area < best_area {
                        best_area = area;
                        best = Some(quad);
                    }
                }
            }
        }
    }
    best
}
pub(crate) fn rotated_rectangle(poly: &[Point]) -> Option<[Point; 4]> {
    if poly.len() < 4 {
        return None;
    }
    let mut best = None;
    let mut best_area = f32::INFINITY;
    for i in 0..poly.len() {
        let edge_start = poly[i];
        let edge_end = poly[(i + 1) % poly.len()];
        let dx = edge_end[0] - edge_start[0];
        let dy = edge_end[1] - edge_start[1];
        let length = dx.hypot(dy);
        if length < 1e-5 {
            continue;
        }
        let c = dx / length;
        let s = dy / length;
        let mut a0 = f32::INFINITY;
        let mut a1 = f32::NEG_INFINITY;
        let mut b0 = f32::INFINITY;
        let mut b1 = f32::NEG_INFINITY;
        for p in poly {
            let a = p[0] * c + p[1] * s;
            let b = -p[0] * s + p[1] * c;
            a0 = a0.min(a);
            a1 = a1.max(a);
            b0 = b0.min(b);
            b1 = b1.max(b);
        }
        let area = (a1 - a0) * (b1 - b0);
        if area < best_area {
            best_area = area;
            best = Some(
                [[a0, b0], [a1, b0], [a1, b1], [a0, b1]]
                    .map(|[a, b]| [a * c - b * s, a * s + b * c]),
            );
        }
    }
    best
}
#[derive(Clone, Copy, Debug)]
pub(crate) struct Span {
    y: usize,
    left: usize,
    right: usize,
}

#[derive(Clone, Debug)]
pub(crate) struct Component {
    origin: usize,
    pub(crate) count: usize,
    pub(crate) x0: usize,
    pub(crate) x1: usize,
    pub(crate) y0: usize,
    pub(crate) y1: usize,
    // First and last entry of the component's run list.
    head: usize,
    tail: usize,
}

// Union-find parents are kept apart from the component data: lookups walk a
// dense index array instead of striding over whole components.
fn find_component(parents: &mut [usize], mut index: usize) -> usize {
    let mut root = index;
    while parents[root] != root {
        root = parents[root];
    }
    while parents[index] != index {
        let parent = parents[index];
        parents[index] = root;
        index = parent;
    }
    root
}

// Connected-component labelling over horizontal runs. A current run overlaps
// the previous row when their half-open intervals are at most one pixel apart;
// that is precisely 8-connectivity. Each source pixel is inspected once while
// locating its run, avoiding the flood fill's repeated neighbor scans.
//
// Labelling keeps only each component's size, bounds and origin, and links its
// row extremes into a list. Proposals use the largest eligible components only, so the
// rows of a component are gathered when a proposal needs its hull. Downstream
// orders proposals by size and origin, so the order of the returned components
// does not matter.
pub(crate) fn fast_components(image: &[bool], w: usize, h: usize) -> Components {
    fast_components_impl(image, w, h, false)
}

/// All components, however small or filled.
pub(crate) fn fast_all_components(image: &[bool], w: usize, h: usize) -> Components {
    fast_components_impl(image, w, h, true)
}

fn fast_components_impl(image: &[bool], w: usize, h: usize, all: bool) -> Components {
    let mut labeller = Labeller::default();
    let mut offsets = Vec::new();
    for y in 0..h {
        let line = &image[y * w..(y + 1) * w];
        // Word-wise transitions give the same runs, left to right: offsets start
        // at 0 and end at w, and runs of set pixels alternate with unset ones.
        crate::transition_offsets_into(line, &mut offsets);
        let first_set = usize::from(!line.first().copied().unwrap_or(false));
        labeller.row(y, y * w, offsets[first_set..].as_chunks::<2>().0);
    }
    labeller.finish(all)
}

/// The components of `image` and of its inverse. The inverse image has the same
/// transition offsets, with the set and unset runs exchanged, so one extraction
/// per row serves both labellings.
fn fast_component_pair(
    (image, rows): (&[bool], &crate::binarization::RowOffsets),
    w: usize,
    h: usize,
) -> [Components; 2] {
    let mut labellers = [Labeller::default(), Labeller::default()];
    let mut offsets = Vec::new();
    for y in 0..h {
        let line = &image[y * w..(y + 1) * w];
        rows.copy_or_extract(y, line, &mut offsets);
        let first_set = usize::from(!line.first().copied().unwrap_or(false));
        labellers[0].row(y, y * w, offsets[first_set..].as_chunks::<2>().0);
        labellers[1].row(y, y * w, offsets[1 - first_set..].as_chunks::<2>().0);
    }
    labellers.map(|labeller| labeller.finish(false))
}

/// No run: the end of a component's run list.
const NO_RUN: usize = usize::MAX;

/// A labelled run and the next run of its component.
#[derive(Clone, Copy)]
struct Run {
    span: Span,
    next: usize,
}

/// Components with the lists of their row extremes.
pub(crate) struct Components {
    pub(crate) list: Vec<Component>,
    runs: Vec<Run>,
}

impl Components {
    /// The convex hull of the pixel centers of `component`, from its leftmost and there
    /// topmost point.
    pub(crate) fn hull(&self, component: &Component) -> Vec<Point> {
        // A union may append older rows behind newer ones, and rows twice.
        let mut rows = vec![[usize::MAX, 0]; component.y1 + 1 - component.y0];
        let mut next = component.head;
        while next != NO_RUN {
            let run = self.runs[next];
            let [left, right] = &mut rows[run.span.y - component.y0];
            *left = run.span.left.min(*left);
            *right = run.span.right.max(*right);
            next = run.next;
        }
        // An eight-connected component has pixels on all of its rows, so that its hull
        // runs down the right ends of the rows and up the left ones.
        let center = |x: usize, row: usize| {
            [x, component.y0 + row].map(|v| crate::numeric::usize_f32(v) + 0.5)
        };
        let mut hull = vec![center(rows[0][0], 0)];
        for (y, [_, right]) in rows.iter().enumerate() {
            extend_chain(&mut hull, 1, center(right - 1, y));
        }
        let fixed = hull.len();
        for (y, [left, _]) in rows.iter().enumerate().rev() {
            extend_chain(&mut hull, fixed, center(*left, y));
        }
        hull.pop();
        let first = (0..hull.len()).min_by(|&a, &b| {
            let [a, b] = [hull[a], hull[b]];
            a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1]))
        });
        hull.rotate_left(first.unwrap_or(0));
        hull
    }
}

/// Union-find state of `fast_components_impl`, fed one row of runs at a time.
/// The component of a label is current only while the label is a root.
#[derive(Default)]
struct Labeller {
    parents: Vec<usize>,
    labels: Vec<Component>,
    runs: Vec<Run>,
    previous: Vec<(usize, usize, usize)>,
    current: Vec<(usize, usize, usize)>,
}

impl Labeller {
    /// Label the set runs `[left, right)` of row `y`, which starts at pixel `row`.
    fn row(&mut self, y: usize, row: usize, runs: &[[usize; 2]]) {
        let mut current = std::mem::take(&mut self.current);
        current.clear();
        let previous = std::mem::take(&mut self.previous);
        let mut previous_start = 0;
        for &[left, right] in runs {
            while previous_start < previous.len() && previous[previous_start].1 < left {
                previous_start += 1;
            }
            let mut overlap = previous_start;
            let mut label = NO_RUN;
            while overlap < previous.len() && previous[overlap].0 <= right {
                let previous_label = find_component(&mut self.parents, previous[overlap].2);
                label = if label == NO_RUN {
                    previous_label
                } else {
                    self.union(label, previous_label)
                };
                overlap += 1;
            }
            let end = self.runs.len();
            let run = Run {
                span: Span { y, left, right },
                next: NO_RUN,
            };
            // Lookups and unions return roots, so `label` is a root here.
            if label == NO_RUN {
                label = self.parents.len();
                self.parents.push(label);
                self.labels.push(Component {
                    origin: row + left,
                    count: right - left,
                    x0: left,
                    x1: right - 1,
                    y0: y,
                    y1: y,
                    head: end,
                    tail: end,
                });
                self.runs.push(run);
            } else {
                let component = &mut self.labels[label];
                component.count += right - left;
                component.x0 = component.x0.min(left);
                component.x1 = component.x1.max(right - 1);
                component.y1 = y;
                // The hull needs only each row's extremes: a run on the row of
                // the list's last entry widens that entry.
                let tail = &mut self.runs[component.tail];
                if tail.span.y == y {
                    tail.span.left = tail.span.left.min(left);
                    tail.span.right = tail.span.right.max(right);
                } else {
                    tail.next = end;
                    component.tail = end;
                    self.runs.push(run);
                }
            }
            current.push((left, right, label));
        }
        self.previous = current;
        self.current = previous;
    }

    /// Unite the components of roots `a` and `b` and return the new root.
    fn union(&mut self, a: usize, b: usize) -> usize {
        if a == b {
            return a;
        }
        let larger = self.labels[a].count >= self.labels[b].count;
        let (root, child) = if larger { (a, b) } else { (b, a) };
        self.parents[child] = root;
        let child = self.labels[child].clone();
        let component = &mut self.labels[root];
        component.origin = component.origin.min(child.origin);
        component.count += child.count;
        component.x0 = component.x0.min(child.x0);
        component.x1 = component.x1.max(child.x1);
        component.y0 = component.y0.min(child.y0);
        component.y1 = component.y1.max(child.y1);
        self.runs[component.tail].next = child.head;
        component.tail = child.tail;
        root
    }

    /// The eligible components, or `all`.
    fn finish(self, all: bool) -> Components {
        let labels = self.labels.into_iter().zip(self.parents).enumerate();
        let list = labels
            .filter(|(label, (component, parent))| {
                label == parent && (all || component_is_eligible(component))
            })
            .map(|(_, (component, _))| component)
            .collect();
        Components {
            list,
            runs: self.runs,
        }
    }
}

/// Append `spans`, at least one, to `runs` as one list and return its first and last entry.
#[cfg(test)]
fn push_run_list(runs: &mut Vec<Run>, spans: impl Iterator<Item = Span>) -> (usize, usize) {
    let head = runs.len();
    for span in spans {
        let next = runs.len() + 1;
        runs.push(Run { span, next });
    }
    runs.last_mut().expect("a component has a row").next = NO_RUN;
    (head, runs.len() - 1)
}

// Flood-fill reference extractor; tests check the streaming labeller against it.
#[cfg(test)]
fn flood_fill_components(image: &[bool], w: usize, h: usize) -> Components {
    flood_fill_components_impl(image, w, h, false)
}

#[cfg(test)]
fn flood_fill_all_components(image: &[bool], w: usize, h: usize) -> Components {
    flood_fill_components_impl(image, w, h, true)
}

#[cfg(test)]
fn flood_fill_components_impl(image: &[bool], w: usize, h: usize, all: bool) -> Components {
    let mut seen = vec![false; image.len()];
    let mut components = Vec::new();
    let mut runs: Vec<Run> = Vec::new();
    let mut row_min = vec![w; h];
    let mut row_max = vec![0; h];
    // Reused across components: texture yields millions of tiny components.
    let mut stack = Vec::new();
    let mut touched_rows = Vec::new();
    for origin in 0..image.len() {
        if !image[origin] || seen[origin] {
            continue;
        }
        stack.clear();
        stack.push(origin);
        touched_rows.clear();
        let mut count = 0;
        let (mut x0, mut x1, mut y0, mut y1) = (w, 0, h, 0);
        // Scanline flood fill visits the same eight-connected components while
        // marking contiguous spans instead of testing eight neighbors per pixel.
        while let Some(i) = stack.pop() {
            if seen[i] {
                continue;
            }
            let x = i % w;
            let y = i / w;
            let row = y * w;
            let mut left = x;
            let mut right = x + 1;
            while left > 0 && image[row + left - 1] && !seen[row + left - 1] {
                left -= 1;
            }
            while right < w && image[row + right] && !seen[row + right] {
                right += 1;
            }
            seen[row + left..row + right].fill(true);
            count += right - left;
            x0 = x0.min(left);
            x1 = x1.max(right - 1);
            y0 = y0.min(y);
            y1 = y1.max(y);
            if row_min[y] == w {
                touched_rows.push(y);
            }
            row_min[y] = row_min[y].min(left);
            row_max[y] = row_max[y].max(right - 1);
            for adjacent in [y.checked_sub(1), (y + 1 < h).then_some(y + 1)]
                .into_iter()
                .flatten()
            {
                let neighbor = adjacent * w;
                let mut at = left.saturating_sub(1);
                let end = (right + 1).min(w);
                while at < end {
                    if image[neighbor + at] && !seen[neighbor + at] {
                        stack.push(neighbor + at);
                        at += 1;
                        while at < end && image[neighbor + at] && !seen[neighbor + at] {
                            at += 1;
                        }
                    } else {
                        at += 1;
                    }
                }
            }
        }
        let width = x1 - x0 + 1;
        let height = y1 - y0 + 1;
        let eligible = count >= 30
            && width >= 9
            && height >= 7
            && crate::numeric::usize_f32(count) / crate::numeric::usize_f32(width * height) <= 0.92;
        if eligible || all {
            let (head, tail) = push_run_list(
                &mut runs,
                touched_rows.iter().map(|&y| Span {
                    y,
                    left: row_min[y],
                    right: row_max[y] + 1,
                }),
            );
            components.push(Component {
                origin,
                count,
                x0,
                x1,
                y0,
                y1,
                head,
                tail,
            });
        }
        for &y in &touched_rows {
            row_min[y] = w;
            row_max[y] = 0;
        }
    }
    Components {
        list: components,
        runs,
    }
}

/// Background texture in large photos binarizes into long thin lines whose pixel
/// counts outrank a small symbol; such sparse components rank after compact ones.
fn component_is_sparse(component: &Component) -> bool {
    let width = component.x1 - component.x0 + 1;
    let height = component.y1 - component.y0 + 1;
    crate::numeric::usize_f32(component.count)
        < SPARSE_FILL * crate::numeric::usize_f32(width * height)
}

fn component_is_eligible(component: &Component) -> bool {
    let width = component.x1 - component.x0 + 1;
    let height = component.y1 - component.y0 + 1;
    component.count >= 30
        && width >= 9
        && height >= 7
        && crate::numeric::usize_f32(component.count) / crate::numeric::usize_f32(width * height)
            <= 0.92
}

/// The outline of a candidate, and the corner completed from the other three if one was:
/// the corner between the clock tracks is a light module.
type Proposal = ([Point; 4], Option<usize>);
/// Components of a threshold image whose outlines are tried.
const COMPONENTS: usize = 100;
/// Grids of a frame that are sampled.
const ATTEMPTS: usize = 1600;
/// Share of its bounding box below which a component ranks after all fuller ones.
const SPARSE_FILL: f32 = 0.03;
/// Distance in pixels below which two places of a corner count as one.
const SAME_CORNER: f32 = 1.;
/// Largest tangent of the angle between a side of a hull and the side of the outline it is
/// part of.
const SIDE_TURN: f32 = 0.36;

/// The corner `i` of the outline `q` of `hull` where the longest sides of the hull beside it
/// that run along the opposite sides of `q` meet.
fn tangent_corner(hull: &[Point], q: &[Point; 4], i: usize) -> Option<Point> {
    let [corner, next, opposite, before] = std::array::from_fn(|k| q[(i + k) % 4]);
    let vector = |[a, b]: [Point; 2]| [b[0] - a[0], b[1] - a[1]];
    let turn = |a: Point, b: Point| cross([0.; 2], a, b);
    let beside = |point: Point| cross(before, next, point) * cross(before, next, corner) >= 0.;
    let longest = |along: [Point; 2]| {
        let along = vector(along);
        (0..hull.len())
            .map(|k| [hull[k], hull[(k + 1) % hull.len()]])
            .filter(|side| side.iter().all(|&point| beside(point)))
            .map(|side| (side[0], vector(side)))
            .filter(|&(_, side)| {
                let ahead = along[0] * side[0] + along[1] * side[1];
                turn(along, side).abs() < SIDE_TURN * ahead
            })
            .max_by(|(_, a), (_, b)| a[0].hypot(a[1]).total_cmp(&b[0].hypot(b[1])))
    };
    let (start, first) = longest([opposite, next])?;
    let (end, second) = longest([before, opposite])?;
    let along = turn(vector([start, end]), second) / turn(first, second);
    along
        .is_finite()
        .then(|| [0, 1].map(|axis| start[axis] + along * first[axis]))
}

fn proposals_from_components(components: &Components) -> (Vec<Proposal>, bool) {
    // The final proposal order is compact before sparse components, then
    // descending component size, then origin (unique per component). The
    // hull test below only drops components, so building hulls and
    // quadrilaterals lazily in that order, until the proposal budget is
    // filled, gives the same proposals.
    let mut eligible_components: Vec<&Component> = components
        .list
        .iter()
        .filter(|component| component_is_eligible(component))
        .collect();
    eligible_components.sort_unstable_by(|a, b| {
        component_is_sparse(a)
            .cmp(&component_is_sparse(b))
            .then(b.count.cmp(&a.count))
            .then(a.origin.cmp(&b.origin))
    });
    let mut proposals = Vec::new();
    let mut taken = 0;
    let mut limited = false;
    for component in eligible_components {
        let polygon = components.hull(component);
        let mut area = 0_f32;
        let mut perimeter = 0_f32;
        for i in 0..polygon.len() {
            let p = polygon[i];
            let q = polygon[(i + 1) % polygon.len()];
            area += p[0] * q[1] - p[1] * q[0];
            perimeter += (p[0] - q[0]).hypot(p[1] - q[1]);
        }
        // A filled convex stroke has no alternating clock track or data cells.
        // This rejects oblique 1D bars whose axis-aligned boxes look square.
        // The half-pixel perimeter allowance accounts for pixel-center hulls.
        if crate::numeric::usize_f32(component.count)
            > area.abs() * 0.5 * 0.92 + perimeter * 0.5 + 1.
        {
            continue;
        }
        if taken == COMPONENTS {
            limited = true;
            break;
        }
        taken += 1;
        let &Component { x0, x1, y0, y1, .. } = component;
        if let Some(q) = rotated_rectangle(&polygon) {
            proposals.push((q, None));
        }
        if let Some(q) = enclosing_quad(&polygon, 0., &mut limited) {
            proposals.push((q, None));
        }
        let [x0, x1, y0, y1] = [x0, x1 + 1, y0, y1 + 1].map(crate::numeric::usize_f32);
        proposals.push(([[x0, y0], [x1, y0], [x1, y1], [x0, y1]], None));
        // The corner between the timing sides is light in most sizes, or lost. The sides of the
        // hull that lead to it place it, or the other three corners under an affine view.
        if let Some(q) = quad(polygon.clone()) {
            for i in 0..4 {
                let far = |a: Point, b: Point| (a[0] - b[0]).hypot(a[1] - b[1]);
                let [next, opposite, before] = [1, 2, 3].map(|k| q[(i + k) % 4]);
                let affine = [0, 1].map(|axis| next[axis] + before[axis] - opposite[axis]);
                let tangent = tangent_corner(&polygon, &q, i);
                let differs = tangent.is_none_or(|corner| far(corner, affine) >= SAME_CORNER);
                for corner in [tangent, differs.then_some(affine)].into_iter().flatten() {
                    if far(corner, q[i]) >= SAME_CORNER {
                        let mut completed = q;
                        completed[i] = corner;
                        proposals.push((completed, Some(i)));
                    }
                }
            }
        }
    }
    (proposals, limited)
}

#[cfg(test)]
mod component_fastpath_tests {
    use super::*;

    #[derive(Debug, PartialEq)]
    struct ComponentSignature {
        origin: usize,
        count: usize,
        bounds: (usize, usize, usize, usize),
        hull: Vec<Point>,
    }

    fn signatures(components: &Components) -> Vec<ComponentSignature> {
        let mut signatures: Vec<_> = components
            .list
            .iter()
            .map(|component| ComponentSignature {
                origin: component.origin,
                count: component.count,
                bounds: (component.x0, component.x1, component.y0, component.y1),
                hull: components.hull(component),
            })
            .collect();
        signatures.sort_by_key(|component| component.origin);
        signatures
    }

    fn assert_streaming_matches_flood_fill(image: &[bool], w: usize, h: usize) {
        assert_eq!(
            signatures(&fast_all_components(image, w, h)),
            signatures(&flood_fill_all_components(image, w, h)),
            "component count, bounds, row extremes, or hull changed"
        );
        assert_eq!(
            proposals_from_components(&fast_components(image, w, h)),
            proposals_from_components(&flood_fill_components(image, w, h)),
            "proposal order or geometry changed"
        );
        let inverse: Vec<bool> = image.iter().map(|&bit| !bit).collect();
        let [direct, inverted] = fast_component_pair(
            (image, &crate::binarization::RowOffsets::new(image, w, h)),
            w,
            h,
        );
        assert_eq!(
            signatures(&direct),
            signatures(&fast_components(image, w, h)),
            "paired labelling changed the direct components"
        );
        assert_eq!(
            signatures(&inverted),
            signatures(&fast_components(&inverse, w, h)),
            "paired labelling changed the inverse components"
        );
        for components in [direct, inverted] {
            for component in &components.list {
                assert_eq!(
                    components.hull(component),
                    sorted_component_hull_reference(spans(&components, component)),
                    "the hull differs from that of the sorted row ends"
                );
            }
        }
    }

    /// The entries of the run list of `component`.
    fn spans(components: &Components, component: &Component) -> Vec<Span> {
        let mut spans = Vec::new();
        let mut next = component.head;
        while next != NO_RUN {
            spans.push(components.runs[next].span);
            next = components.runs[next].next;
        }
        assert_eq!(components.runs[component.tail].next, NO_RUN);
        spans
    }

    fn sorted_component_hull_reference(mut spans: Vec<Span>) -> Vec<Point> {
        spans.sort_unstable_by_key(|span| (span.y, span.left));
        let mut boundary = Vec::with_capacity(spans.len() * 2);
        let mut start = 0;
        while start < spans.len() {
            let y = spans[start].y;
            let mut left = spans[start].left;
            let mut right = spans[start].right;
            let mut end = start + 1;
            while end < spans.len() && spans[end].y == y {
                left = left.min(spans[end].left);
                right = right.max(spans[end].right);
                end += 1;
            }
            boundary.push([
                crate::numeric::usize_f32(left) + 0.5,
                crate::numeric::usize_f32(y) + 0.5,
            ]);
            boundary.push([
                crate::numeric::usize_f32(right) - 0.5,
                crate::numeric::usize_f32(y) + 0.5,
            ]);
            start = end;
        }
        hull(boundary)
    }

    #[test]
    fn a_hull_joins_the_repeated_and_unordered_rows_of_a_run_list() {
        // Late unions put rows behind newer ones, and the same row in entries apart.
        let spans = [
            (3, 5, 12),
            (5, 8, 9),
            (1, 2, 15),
            (3, 5, 12),
            (5, 7, 9),
            (2, 3, 14),
            (4, 6, 11),
        ]
        .map(|(y, left, right)| Span { y, left, right });
        let mut runs = Vec::new();
        let (head, tail) = push_run_list(&mut runs, spans.into_iter());
        let component = Component {
            origin: 0,
            count: 34,
            x0: 2,
            x1: 14,
            y0: 1,
            y1: 5,
            head,
            tail,
        };
        let components = Components {
            list: Vec::new(),
            runs,
        };
        assert_eq!(
            components.hull(&component),
            sorted_component_hull_reference(spans.to_vec())
        );
    }

    fn paint(image: &mut [bool], w: usize, x: usize, y: usize) {
        image[y * w + x] = true;
    }

    #[test]
    fn a_small_outline_behind_larger_ones_with_lost_corners_is_proposed() {
        let (w, h) = (700, 60 * COMPONENTS.div_ceil(10));
        let mut image = vec![false; w * h];
        // Each outline lacks a corner, in a different way for each side beside it.
        for k in 0..COMPONENTS {
            let size = if k + 1 == COMPONENTS { 20 } else { 40 };
            let [left, top] = [70 * (k % 10) + 5, 60 * (k / 10) + 5];
            for i in 0..size {
                for t in 0..3 {
                    paint(&mut image, w, left + t, top + i);
                    paint(&mut image, w, left + i, top + size - 1 - t);
                    if i < size * 2 / 3 {
                        paint(&mut image, w, left + i, top + t + i / 8);
                    }
                    if i > size / 2 {
                        paint(&mut image, w, left + size - 1 - t - (size - i) / 9, top + i);
                    }
                }
            }
        }
        let (proposals, limited) = proposals_from_components(&fast_components(&image, w, h));
        assert!(!limited);
        assert!(
            proposals.len() > 8 * (COMPONENTS - 1),
            "{}",
            proposals.len()
        );
        let last = [
            70 * ((COMPONENTS - 1) % 10) + 15,
            60 * ((COMPONENTS - 1) / 10) + 15,
        ];
        let last = last.map(crate::numeric::usize_f32);
        let around =
            |quad: &[Point; 4]| (0..4).all(|i| cross(quad[i], quad[(i + 1) % 4], last) > 0.);
        assert!(proposals.iter().any(|(quad, _)| around(quad)));
    }

    #[test]
    fn preserves_diagonal_touching_runs_and_component_first_order() {
        let (w, h) = (71, 43);
        let mut image = vec![false; w * h];
        // Both diagonals are only 8-connected, and the right branch joins two
        // earlier roots on a later row. The isolated dots exercise tie order.
        for y in 4..34 {
            paint(&mut image, w, 8 + y, y);
            paint(&mut image, w, 66 - y, y);
        }
        for y in 18..25 {
            paint(&mut image, w, 35, y);
        }
        paint(&mut image, w, 2, 2);
        paint(&mut image, w, 68, 39);
        assert_streaming_matches_flood_fill(&image, w, h);
    }

    #[test]
    fn preserves_multi_run_rows_that_merge_later() {
        let (w, h) = (96, 58);
        let mut image = vec![false; w * h];
        for y in 4..18 {
            for x in (6..88).step_by(6) {
                paint(&mut image, w, x + y / 5, y);
            }
        }
        for y in 18..41 {
            for x in 8..88 {
                if (x + y) % 5 == 0 || y % 9 == 0 {
                    paint(&mut image, w, x, y);
                }
            }
        }
        for y in 41..54 {
            for x in (10..90).step_by(7) {
                paint(&mut image, w, x - (y - 41) / 4, y);
            }
        }
        assert_streaming_matches_flood_fill(&image, w, h);
    }

    #[test]
    fn compresses_same_root_row_runs_without_changing_the_component() {
        let (w, h) = (24, 3);
        let mut image = vec![false; w * h];
        for x in 3..21 {
            paint(&mut image, w, x, 0);
        }
        paint(&mut image, w, 3, 1);
        paint(&mut image, w, 20, 1);
        let components = fast_all_components(&image, w, h);
        assert_eq!(components.list.len(), 1);
        // One entry per row: the two runs of the second row share theirs.
        assert_eq!(spans(&components, &components.list[0]).len(), 2);
        assert_streaming_matches_flood_fill(&image, w, h);
    }

    #[test]
    fn union_by_size_keeps_the_earliest_component_origin() {
        let (w, h) = (32, 3);
        let mut image = vec![false; w * h];
        paint(&mut image, w, 1, 0);
        paint(&mut image, w, 2, 1);
        for x in 10..24 {
            paint(&mut image, w, x, 0);
            paint(&mut image, w, x, 1);
        }
        for x in 2..24 {
            paint(&mut image, w, x, 2);
        }
        let components = fast_all_components(&image, w, h).list;
        assert_eq!(components.len(), 1);
        assert_eq!(components[0].origin, 1);
        assert_streaming_matches_flood_fill(&image, w, h);
    }

    #[test]
    fn preserves_random_noise_at_multiple_resolutions() {
        let mut seed = 0x4d59_5df4_u32;
        for (w, h) in [(17, 31), (91, 57), (181, 149)] {
            let mut image = vec![false; w * h];
            for pixel in &mut image {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                *pixel = seed >> 30 != 0;
            }
            assert_streaming_matches_flood_fill(&image, w, h);
        }
    }

    #[test]
    fn preserves_rotated_connected_shapes() {
        let (w, h) = (241, 193);
        for angle in [0.19_f32, 0.63, 1.11] {
            let (sin, cos) = angle.sin_cos();
            let mut image = vec![false; w * h];
            for y in 0..h {
                for x in 0..w {
                    let dx = crate::numeric::usize_f32(x) - crate::numeric::usize_f32(w) * 0.5;
                    let dy = crate::numeric::usize_f32(y) - crate::numeric::usize_f32(h) * 0.5;
                    let along = dx * cos + dy * sin;
                    let across = -dx * sin + dy * cos;
                    let border = along.abs() < 76. && (across.abs() - 20.).abs() < 1.1;
                    let stripes = along.abs() < 76.
                        && across.abs() < 20.
                        && crate::numeric::f32_i32((along + 76.).floor()).rem_euclid(7) == 0;
                    if border || stripes {
                        paint(&mut image, w, x, y);
                    }
                }
            }
            assert_streaming_matches_flood_fill(&image, w, h);
        }
    }

    #[test]
    fn checkerboards_and_dense_noise_match_the_flood_fill_extractor() {
        // These once exceeded the run budget of the non-streaming labeller.
        let (w, h) = (512, 512);
        let checkerboard: Vec<_> = (0..h)
            .flat_map(|y| (0..w).map(move |x| (x + y) % 2 == 0))
            .collect();
        assert_streaming_matches_flood_fill(&checkerboard, w, h);
        let mut seed = 0x2f6b_1c3d_u32;
        for (w, h, cut) in [(640, 480, 1), (1200, 900, 2), (333, 777, 3)] {
            let image: Vec<_> = (0..w * h)
                .map(|_| {
                    seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    seed >> 30 >= cut
                })
                .collect();
            assert_streaming_matches_flood_fill(&image, w, h);
        }
    }
}
fn pixel(image: &[bool], w: usize, h: usize, transform: &[f32; 8], x: f32, y: f32) -> Option<bool> {
    let mapped = map(transform, x, y);
    let xx = crate::numeric::f32_isize(mapped[0].floor());
    let yy = crate::numeric::f32_isize(mapped[1].floor());
    pixel_at(image, w, h, xx, yy)
}
#[inline]
fn pixel_at(image: &[bool], w: usize, h: usize, xx: isize, yy: isize) -> Option<bool> {
    if xx < 0 || yy < 0 || xx >= (w).cast_signed() || yy >= (h).cast_signed() {
        return None;
    }
    Some(image[(yy).cast_unsigned() * w + (xx).cast_unsigned()])
}
/// Sample a complete hypothesis in row order, reusing storage across attempts.
/// Invalid coordinates are skipped; only a full grid is eligible for decoding.
fn sample_grid(
    image: &[bool],
    [w, h]: [usize; 2],
    transform: &[f32; 8],
    [cols, rows]: [usize; 2],
    matrix: &mut Vec<bool>,
) -> bool {
    matrix.clear();
    matrix.reserve(cols * rows);
    for y in 0..rows {
        for x in 0..cols {
            if let Some(value) = pixel(
                image,
                w,
                h,
                transform,
                crate::numeric::usize_f32(x) + 0.5,
                crate::numeric::usize_f32(y) + 0.5,
            ) {
                matrix.push(value);
            }
        }
    }
    matrix.len() == cols * rows
}

#[cfg(test)]
mod grid_sampling_tests {
    use super::sample_grid;

    #[test]
    fn reuse_preserves_row_order_and_rejects_partial_grids() {
        let image = [
            true, false, false, true, false, true, false, false, true, true, false, true,
        ];
        let identity = [1., 0., 0., 0., 1., 0., 0., 0.];
        let mut left = identity;
        left[2] = -1.;
        let mut outside = identity;
        outside[2] = 4.;
        let mut matrix = Vec::new();
        for (size, transform, valid, expected) in [
            ([2, 2], identity, true, vec![true, false, false, true]),
            ([4, 3], identity, true, image.to_vec()),
            ([3, 2], left, false, vec![true, false, false, true]),
            ([4, 3], outside, false, vec![]),
            ([2, 2], identity, true, vec![true, false, false, true]),
            ([3, 1], identity, true, vec![true, false, false]),
        ] {
            assert_eq!(
                sample_grid(&image, [4, 3], &transform, size, &mut matrix),
                valid
            );
            assert_eq!(matrix, expected);
        }
    }
}

/// Whether the binary image just inside one open side of a candidate is a flat line.
/// A clock track alternates along its whole length, so it shows at least five
/// transitions at one of several depths; solid blocks, rules and blank areas do not.
/// A side that leaves the frame is not called flat, so nothing is rejected on a guess.
fn clock_track_is_flat(
    image: &[bool],
    (width, height): (usize, usize),
    start: Point,
    end: Point,
    toward: Point,
) -> bool {
    const DEPTHS: [f32; 5] = [0.75, 1.5, 3., 5., 8.];
    const STEPS: usize = 160;
    let along = [end[0] - start[0], end[1] - start[1]];
    let length = along[0].hypot(along[1]);
    if length < 12. {
        return false;
    }
    let direction = [along[0] / length, along[1] / length];
    // Component of the direction to the opposite side that is perpendicular to the side.
    let dot = toward[0] * direction[0] + toward[1] * direction[1];
    let perpendicular = [
        toward[0] - dot * direction[0],
        toward[1] - dot * direction[1],
    ];
    let norm = perpendicular[0].hypot(perpendicular[1]);
    if norm < 1e-3 {
        return false;
    }
    let inward = [perpendicular[0] / norm, perpendicular[1] / norm];
    let steps = crate::numeric::f32_usize(length).clamp(16, STEPS);
    for depth in DEPTHS {
        let mut transitions = 0;
        let mut previous = false;
        for step in 0..steps {
            let at =
                (crate::numeric::usize_f32(step) + 0.5) / crate::numeric::usize_f32(steps) * length;
            let column = crate::numeric::f32_isize(
                (start[0] + direction[0] * at + inward[0] * depth).floor(),
            );
            let row = crate::numeric::f32_isize(
                (start[1] + direction[1] * at + inward[1] * depth).floor(),
            );
            if column < 0 || row < 0 || column >= width.cast_signed() || row >= height.cast_signed()
            {
                return false;
            }
            let bit = image[row.cast_unsigned() * width + column.cast_unsigned()];
            transitions += usize::from(step > 0 && bit != previous);
            previous = bit;
            // The two outer runs are cut by the ends of the quad. A later sample
            // outside the frame would also end the check with `false`.
            if transitions >= 5 {
                return false;
            }
        }
    }
    true
}
/// Direction from the middle of each side of `quad` toward its center, with its length;
/// `None` when a side lies within a pixel of the center, which leaves no L to measure.
fn l_border_insets(quad: [Point; 4]) -> Option<[([f32; 2], f32); 4]> {
    let center = quad
        .iter()
        .fold([0., 0.], |s, p| [s[0] + p[0] * 0.25, s[1] + p[1] * 0.25]);
    let mut insets = [([0.; 2], 0.); 4];
    for (edge, inset) in insets.iter_mut().enumerate() {
        let (edge_start, edge_end) = (quad[edge], quad[(edge + 1) % 4]);
        let inward = [
            center[0] - f32::midpoint(edge_start[0], edge_end[0]),
            center[1] - f32::midpoint(edge_start[1], edge_end[1]),
        ];
        let length = inward[0].hypot(inward[1]);
        if length < 1. {
            return None;
        }
        *inset = (inward, length);
    }
    Some(insets)
}

/// Positions along a side that [`l_border_edge`] samples, jittered so that no
/// clock-track frequency is locked to.
fn l_border_fractions() -> [f32; 24] {
    std::array::from_fn(|i| {
        let i = crate::numeric::usize_f32(i);
        (i + 0.2 + (i * 0.381_966).fract() * 0.6) / 24.
    })
}

/// Most solid samples (of 24 per offset) found just inside one side of `quad`.
/// Consumers only distinguish <15, 15..17 and >=18 samples, and with `only_solid` only
/// >=18 from the rest, so the count stops growing when it cannot change that class.
fn l_border_edge(
    image: &[bool],
    (w, h): (usize, usize),
    quad: [Point; 4],
    edge: usize,
    (inward, length): ([f32; 2], f32),
    fractions: &[f32; 24],
    only_solid: bool,
) -> usize {
    let (edge_start, edge_end) = (quad[edge], quad[(edge + 1) % 4]);
    let along = [edge_end[0] - edge_start[0], edge_end[1] - edge_start[1]];
    let mut solid = 0;
    for offset in [0.25, 0.75, 1.5, length / 32., length / 12.] {
        let shift = [inward[0] * offset / length, inward[1] * offset / length];
        let mut black = 0;
        for (i, &fraction) in fractions.iter().enumerate() {
            let x =
                crate::numeric::f32_isize((edge_start[0] + fraction * along[0] + shift[0]).floor());
            let y =
                crate::numeric::f32_isize((edge_start[1] + fraction * along[1] + shift[1]).floor());
            if x >= 0
                && y >= 0
                && x < (w).cast_signed()
                && y < (h).cast_signed()
                && image[(y).cast_unsigned() * w + (x).cast_unsigned()]
            {
                black += 1;
            }
            // Stop when this offset cannot improve that classification,
            // or when it has already reached the highest class.
            let needed = if only_solid || solid >= 15 { 18 } else { 15 };
            if black >= 18 || black + (23 - i) < needed {
                break;
            }
        }
        solid = solid.max(black);
        if black >= 18 {
            break;
        }
    }
    solid
}

#[cfg(test)]
fn l_border_edges(image: &[bool], w: usize, h: usize, quad: [Point; 4]) -> [usize; 4] {
    let Some(insets) = l_border_insets(quad) else {
        return [0; 4];
    };
    let fractions = l_border_fractions();
    std::array::from_fn(|edge| {
        l_border_edge(image, (w, h), quad, edge, insets[edge], &fractions, false)
    })
}

/// The edge counts of [`l_border_edges`] when two adjacent sides are mostly solid (at
/// least 18 of 24 samples), else `None`. Every such pair holds one of the sides 0 and 2,
/// so a quad with neither is rejected after those two; and when side 0 is not solid, side 2
/// is measured only for whether it is. A quad whose corner `completed` had no ink has its
/// L on the two sides away from that corner, and only those are measured.
fn l_border_admitted(
    image: &[bool],
    w: usize,
    h: usize,
    (quad, completed): Proposal,
) -> Option<[usize; 4]> {
    let insets = l_border_insets(quad)?;
    let fractions = l_border_fractions();
    let measure = |edge: usize, only_solid: bool| {
        l_border_edge(
            image,
            (w, h),
            quad,
            edge,
            insets[edge],
            &fractions,
            only_solid,
        )
    };
    let mut solid = [0; 4];
    if let Some(corner) = completed {
        for edge in [(corner + 1) % 4, (corner + 2) % 4] {
            solid[edge] = measure(edge, true);
            if solid[edge] < 18 {
                return None;
            }
        }
        return Some(solid);
    }
    solid[0] = measure(0, false);
    solid[2] = measure(2, solid[0] < 18);
    if solid[0] < 18 && solid[2] < 18 {
        return None;
    }
    solid[1] = measure(1, false);
    solid[3] = measure(3, false);
    (0..4)
        .any(|i| solid[i] >= 18 && solid[(i + 1) % 4] >= 18)
        .then_some(solid)
}
// Closed-form rectangle-to-quadrilateral mapping. Every size hypothesis has
// this rectangular source, so a general eight-equation elimination is wasteful.
pub(crate) fn rectangle_transform(cols: usize, rows: usize, q: [Point; 4]) -> Option<[f32; 8]> {
    let dx1 = q[1][0] - q[2][0];
    let dx2 = q[3][0] - q[2][0];
    let dy1 = q[1][1] - q[2][1];
    let dy2 = q[3][1] - q[2][1];
    let sx = q[0][0] - q[1][0] + q[2][0] - q[3][0];
    let sy = q[0][1] - q[1][1] + q[2][1] - q[3][1];
    let denominator = dx1 * dy2 - dx2 * dy1;
    if denominator.abs() < 1e-7 || cols == 0 || rows == 0 {
        return None;
    }
    let g = (sx * dy2 - dx2 * sy) / denominator;
    let h = (dx1 * sy - sx * dy1) / denominator;
    Some([
        (q[1][0] - q[0][0] + g * q[1][0]) / crate::numeric::usize_f32(cols),
        (q[3][0] - q[0][0] + h * q[3][0]) / crate::numeric::usize_f32(rows),
        q[0][0],
        (q[1][1] - q[0][1] + g * q[1][1]) / crate::numeric::usize_f32(cols),
        (q[3][1] - q[0][1] + h * q[3][1]) / crate::numeric::usize_f32(rows),
        q[0][1],
        g / crate::numeric::usize_f32(cols),
        h / crate::numeric::usize_f32(rows),
    ])
}
/// Most wrong samples among the first `seen` ones of a border that may have `limit` in
/// all. Half of the samples of a grid that does not fit are wrong, so most of these are given
/// up on the first clock track.
fn allowed_errors(seen: usize, limit: usize) -> usize {
    limit.min(4 + seen * 3 / 10)
}
#[inline]
fn border_sample(edge: usize, at: usize, cols: usize, rows: usize) -> (usize, usize, bool) {
    match edge {
        0 => (at, 0, at.is_multiple_of(2)),
        1 => (cols - 1, at, at % 2 == 1),
        2 => (at, rows - 1, true),
        _ => (0, at, true),
    }
}

/// Count the wrong samples among the first `length / 4 * 4` modules of one
/// border edge into `errors`. `None` when a sample leaves the image or the errors pass
/// [`allowed_errors`] after four modules; `seen` samples of other edges came before.
///
/// The coordinates repeat `map` operation for operation (multiply, add, divide,
/// floor, signed saturation with NaN as zero); only the product of the
/// coordinate that is fixed along the edge is computed once.
#[cfg(all(target_arch = "wasm32", target_feature = "simd128"))]
#[inline]
fn edge_errors_by_four(
    image: &[bool],
    [w, h]: [usize; 2],
    transform: &[f32; 8],
    (edge, length): (usize, usize),
    [cols, rows]: [usize; 2],
    errors: &mut usize,
    [seen, error_limit]: [usize; 2],
) -> Option<()> {
    use core::arch::wasm32::{
        f32x4, f32x4_add, f32x4_div, f32x4_floor, f32x4_mul, f32x4_splat, i32x4_add,
        i32x4_all_true, i32x4_mul, i32x4_splat, i32x4_trunc_sat_f32x4, u32x4_extract_lane,
        u32x4_lt, v128, v128_and,
    };
    let width = i32x4_splat(i32::try_from(w).ok()?);
    let height = i32x4_splat(i32::try_from(h).ok()?);
    let along_x = edge.is_multiple_of(2);
    let fixed = match edge {
        0 | 3 => 0.5,
        // Callers pass sizes of at least one module; an empty side samples nothing.
        1 => crate::numeric::usize_f32(cols.saturating_sub(1)) + 0.5,
        _ => crate::numeric::usize_f32(rows.saturating_sub(1)) + 0.5,
    };
    // Slope of the moving coordinate, product of the fixed one, offset.
    let terms = |a: f32, b: f32, c: f32| {
        let (slope, constant) = if along_x {
            (a, b * fixed)
        } else {
            (b, a * fixed)
        };
        [f32x4_splat(slope), f32x4_splat(constant), f32x4_splat(c)]
    };
    let denominator_terms = terms(transform[6], transform[7], 1.);
    let x_terms = terms(transform[0], transform[1], transform[2]);
    let y_terms = terms(transform[3], transform[4], transform[5]);
    // Bit `lane` is the expected value of sample `at + lane`, `at` a multiple of four.
    let expected: u32 = match edge {
        0 => 0b0101,
        1 => 0b1010,
        _ => 0b1111,
    };
    let mut moving = f32x4(0.5, 1.5, 2.5, 3.5);
    for group in 1..=length / 4 {
        let affine = |[slope, constant, offset]: [v128; 3]| {
            f32x4_add(f32x4_add(f32x4_mul(slope, moving), constant), offset)
        };
        let denominator = affine(denominator_terms);
        let coordinate =
            |terms| i32x4_trunc_sat_f32x4(f32x4_floor(f32x4_div(affine(terms), denominator)));
        let xx = coordinate(x_terms);
        let yy = coordinate(y_terms);
        // Unsigned, so a negative coordinate is outside as well.
        if !i32x4_all_true(v128_and(u32x4_lt(xx, width), u32x4_lt(yy, height))) {
            return None;
        }
        let index = i32x4_add(i32x4_mul(yy, width), xx);
        let bit =
            |lane: u32| u32::from(image[usize::try_from(lane).expect("WASM32 indexes fit usize")]);
        let bits = bit(u32x4_extract_lane::<0>(index))
            | bit(u32x4_extract_lane::<1>(index)) << 1
            | bit(u32x4_extract_lane::<2>(index)) << 2
            | bit(u32x4_extract_lane::<3>(index)) << 3;
        *errors += usize::try_from((bits ^ expected).count_ones()).expect("a count of four bits");
        if *errors > allowed_errors(seen + 4 * group, error_limit) {
            return None;
        }
        moving = f32x4_add(moving, f32x4_splat(4.));
    }
    Some(())
}

/// Border error fraction, at most `limit`.
fn border(
    image: &[bool],
    w: usize,
    h: usize,
    transform: &[f32; 8],
    [cols, rows]: [usize; 2],
    limit: f32,
) -> Option<f32> {
    let mut errors = 0;
    let mut seen = 0;
    let samples = crate::numeric::usize_f32((cols + rows) * 2);
    let error_limit = crate::numeric::f32_usize(samples * limit);
    // The two clock tracks reject solid rectangles sooner than the L.
    for (edge, length) in [(0, cols), (1, rows), (2, cols), (3, rows)] {
        #[cfg(all(target_arch = "wasm32", target_feature = "simd128"))]
        let first_scalar = {
            edge_errors_by_four(
                image,
                [w, h],
                transform,
                (edge, length),
                [cols, rows],
                &mut errors,
                [seen, error_limit],
            )?;
            length / 4 * 4
        };
        #[cfg(not(all(target_arch = "wasm32", target_feature = "simd128")))]
        let first_scalar = 0;
        for at in first_scalar..length {
            let (x, y, expected) = border_sample(edge, at, cols, rows);
            errors += usize::from(
                pixel(
                    image,
                    w,
                    h,
                    transform,
                    crate::numeric::usize_f32(x) + 0.5,
                    crate::numeric::usize_f32(y) + 0.5,
                )? != expected,
            );
            if at % 4 == 3 && errors > allowed_errors(seen + at + 1, error_limit) {
                return None;
            }
        }
        seen += length;
    }
    (errors <= error_limit).then(|| crate::numeric::usize_f32(errors) / samples)
}
/// A sampled grid: its border error, size, transform and outline.
type Hypothesis = (f32, datamatrix::Size, [f32; 8], [Point; 4]);
/// The values of the corner sets a coordinate descent evaluated last. After an
/// improvement, the rest of a round and the next round try many of the same
/// corner sets again; their values are reused instead of sampled again.
pub(crate) struct RecentQuads<T> {
    entries: Vec<([Point; 4], T)>,
    next: usize,
}

impl<T: Copy> RecentQuads<T> {
    /// One round of a corner descent: four corners, two axes, two signs.
    const CAPACITY: usize = 16;

    pub(crate) fn new() -> Self {
        Self {
            entries: Vec::with_capacity(Self::CAPACITY),
            next: 0,
        }
    }

    /// The value of `quad`, from `evaluate` unless the same corners (bit for
    /// bit) were evaluated recently.
    pub(crate) fn value(
        &mut self,
        quad: &[Point; 4],
        evaluate: impl FnOnce(&[Point; 4]) -> T,
    ) -> T {
        let same = |other: &[Point; 4]| {
            quad.iter()
                .flatten()
                .zip(other.iter().flatten())
                .all(|(a, b)| a.to_bits() == b.to_bits())
        };
        if let Some((_, value)) = self.entries.iter().find(|(other, _)| same(other)) {
            return *value;
        }
        let value = evaluate(quad);
        if self.entries.len() < Self::CAPACITY {
            self.entries.push((*quad, value));
        } else {
            self.entries[self.next] = (*quad, value);
            self.next = (self.next + 1) % Self::CAPACITY;
        }
        value
    }
}

/// Hypotheses whose border is fair but not clean usually come from a hull quad a
/// few pixels off a blurred or strongly tilted symbol. Coordinate descent on
/// the corners, scored on five samples per border module, tightens the grid;
/// the refined hypothesis competes next to the unrefined ones.
const REFINE_LIMIT: usize = 24;

fn fine_border_errors(
    image: &[bool],
    w: usize,
    h: usize,
    transform: &[f32; 8],
    cols: usize,
    rows: usize,
) -> Option<usize> {
    const OFFSETS: [[f32; 2]; 5] = [[0., 0.], [0.3, 0.], [-0.3, 0.], [0., 0.3], [0., -0.3]];
    let mut errors = 0;
    for (edge, length) in [(0, cols), (1, rows), (2, cols), (3, rows)] {
        for at in 0..length {
            let (x, y, expected) = match edge {
                0 => (at, 0, at % 2 == 0),
                1 => (cols - 1, at, at % 2 == 1),
                2 => (at, rows - 1, true),
                _ => (0, at, true),
            };
            for offset in OFFSETS {
                errors += usize::from(
                    pixel(
                        image,
                        w,
                        h,
                        transform,
                        crate::numeric::usize_f32(x) + 0.5 + offset[0],
                        crate::numeric::usize_f32(y) + 0.5 + offset[1],
                    )? != expected,
                );
            }
        }
    }
    Some(errors)
}

fn refine_hypotheses(
    image: &[bool],
    w: usize,
    h: usize,
    hypotheses: &mut Vec<Hypothesis>,
    refinements: &mut usize,
) {
    let mut refined = Vec::new();
    for &(score, size, _, polygon) in hypotheses.iter().take(2) {
        if score < 0.03 || *refinements >= REFINE_LIMIT {
            continue;
        }
        *refinements += 1;
        let evaluate = |q: &[Point; 4]| {
            rectangle_transform(size.w, size.h, *q)
                .and_then(|t| fine_border_errors(image, w, h, &t, size.w, size.h))
        };
        let mut recent = RecentQuads::new();
        let Some(mut best) = recent.value(&polygon, evaluate) else {
            continue;
        };
        let mut quad = polygon;
        let module = (quad[1][0] - quad[0][0]).hypot(quad[1][1] - quad[0][1])
            / crate::numeric::usize_f32(size.w);
        let mut step = (module * 0.5).max(1.);
        while step >= 0.2 {
            let mut improved = false;
            for corner in 0..4 {
                for axis in 0..2 {
                    for sign in [1., -1.] {
                        let mut candidate = quad;
                        candidate[corner][axis] += sign * step;
                        if let Some(errors) = recent.value(&candidate, evaluate)
                            && errors < best
                        {
                            best = errors;
                            quad = candidate;
                            improved = true;
                        }
                    }
                }
            }
            if !improved {
                step *= 0.5;
            }
        }
        let Some(t) = rectangle_transform(size.w, size.h, quad) else {
            continue;
        };
        if let Some(new_score) = border(image, w, h, &t, [size.w, size.h], BORDER_ERROR)
            && new_score < score
        {
            refined.push((new_score, size, t, quad));
        }
    }
    hypotheses.extend(refined);
    hypotheses.sort_by(|a, b| a.0.total_cmp(&b.0));
}

/// Whether a read already covers the center of this candidate.
fn near_result(results: &[Detection], quad: &[Point; 4]) -> bool {
    let center = |poly: &[Point]| {
        poly.iter()
            .fold([0., 0.], |s, p| [s[0] + p[0] / 4., s[1] + p[1] / 4.])
    };
    let c = center(quad);
    results.iter().any(|r| {
        let d = center(&r.polygon);
        (c[0] - d[0]).hypot(c[1] - d[1]) < 8.
    })
}
/// Detect with the retry limits of `mode`; `refine` also refines the corners of every
/// fair hypothesis.
pub fn detect(
    w: usize,
    h: usize,
    regions: &mut crate::regions::Regions,
    binary_images: &mut crate::binarization::Images<'_>,
    refine: bool,
    mode: DetectorMode,
) -> (Vec<Detection>, bool) {
    detect_with_retries(w, h, regions, binary_images, refine, mode_retries(mode))
}
/// Limits of the retries of one frame.
#[derive(Clone, Copy)]
struct Retries {
    /// Grayscale refinements.
    gray: usize,
    /// Whether the largest unread candidate box is retried on an area-averaged crop, and
    /// the largest small one on an enlarged crop.
    crops: bool,
    /// Threshold modes searched: all four, or only the dark-on-light 0 and 1.
    thresholds: usize,
    /// Largest border error of a sampled but undecoded dark-on-light hypothesis that
    /// records a region, which the facade crops and reads again with thresholds of its
    /// own. Each region costs a crop retry, also for texture that fits as fairly; Low
    /// keeps clean borders only, and the facade limits Medium's crops of fair ones.
    region_error: f32,
}
/// Best grids of the unread candidates, up to two of each, that the crops choose from.
const CROP_GRIDS: usize = 4;
/// Border error of a clean Data Matrix border.
const CLEAN_BORDER: f32 = 0.08;
/// Border error of a fair Data Matrix border.
const FAIR_BORDER: f32 = 0.125;
/// Lowest localization score of a Data Matrix region with a clean border; regions below
/// it have a fair border only.
pub const CLEAN_REGION_SCORE: f32 = 1. - CLEAN_BORDER;
/// The retry limits of `mode`.
fn mode_retries(mode: DetectorMode) -> Retries {
    let medium = Retries {
        gray: 3,
        crops: true,
        thresholds: 4,
        region_error: FAIR_BORDER,
    };
    match mode {
        DetectorMode::Scanner(0) => Retries {
            region_error: CLEAN_BORDER,
            ..medium
        },
        DetectorMode::Scanner(_) => medium,
        DetectorMode::FairDataMatrixCrop => Retries {
            thresholds: 2,
            ..medium
        },
        DetectorMode::AveragedDataMatrixCopy => Retries {
            gray: 6,
            crops: false,
            thresholds: 2,
            ..medium
        },
    }
}
/// The detection on a crop retries only a little itself and never crops again.
const CROP_PASS: Retries = Retries {
    gray: 3,
    crops: false,
    thresholds: 4,
    region_error: CLEAN_BORDER,
};
/// Largest border error of a grid that is sampled.
const BORDER_ERROR: f32 = 0.2;
/// Largest border error of a grid that is also refined on the gray levels, and that of a
/// grid of at most [`FEW_MODULES`] on a completed outline: chance reads of so few codewords
/// pass their check.
const GRAY_ERROR: f32 = 0.16;
const CHANCE_ERROR: f32 = 0.1;
const FEW_MODULES: usize = 144;
/// Width-to-height ratios of a module on the outlines tried for a symbol size, and those
/// of a camera's usual tilt; outside the latter, the outline is not widened, and three
/// quarters of the border error pass.
const ASPECT: std::ops::RangeInclusive<f32> = 0.5..=2.;
const USUAL_ASPECT: std::ops::RangeInclusive<f32> = 0.65..=1.55;
/// Shortest side of a module, in pixels.
const MIN_MODULE: f32 = 0.8;
/// Hypotheses of a candidate that are sampled and decoded.
const DECODE_LIMIT: usize = 12;

/// The outline of a square symbol on the grid of `quad` that is printed mirrored: its
/// border fits the same grid.
pub(crate) fn mirrored([a, b, c, d]: [Point; 4]) -> [Point; 4] {
    [c, b, a, d]
}

/// `quad` turned so that its left and bottom sides may be the solid L and its other two
/// sides, neither of them flat, the clock tracks. `solid` counts the dark samples along
/// each side.
fn orientations(
    image: &[bool],
    dimensions: (usize, usize),
    quad: [Point; 4],
    solid: [usize; 4],
) -> impl Iterator<Item = [Point; 4]> {
    let mut flat: [Option<bool>; 4] = [None; 4];
    (0..4).filter_map(move |top| {
        // A looser threshold than that of admission keeps damaged edges and uncertain
        // corner completions.
        if solid[(top + 3) % 4] < 15 || solid[(top + 2) % 4] < 15 {
            return None;
        }
        let blank = [top, (top + 1) % 4].into_iter().any(|side| {
            *flat[side].get_or_insert_with(|| {
                let (start, end) = (quad[side], quad[(side + 1) % 4]);
                let opposite = quad[(side + 2) % 4];
                let toward = [opposite[0] - start[0], opposite[1] - start[1]];
                clock_track_is_flat(image, dimensions, start, end, toward)
            })
        });
        (!blank).then(|| std::array::from_fn(|i| quad[(top + i) % 4]))
    })
}

/// The grids of every symbol size whose border fits the outline `q`, or `q` widened by a
/// fraction of a module on each side. A mirrored symbol that is not square is tried apart;
/// the border of a square one looks the same.
fn fitting_grids(
    image: &[bool],
    (w, h): (usize, usize),
    q: [Point; 4],
    hypotheses: &mut Vec<Hypothesis>,
) {
    for size in datamatrix::SIZES {
        let (cols, rows) = (
            crate::numeric::usize_f32(size.w),
            crate::numeric::usize_f32(size.h),
        );
        let kinds = if size.w == size.h { 1 } else { 2 };
        for q in [q, mirrored(q)].into_iter().take(kinds) {
            let dx = (q[1][0] - q[0][0]).hypot(q[1][1] - q[0][1]) / cols;
            let dy = (q[3][0] - q[0][0]).hypot(q[3][1] - q[0][1]) / rows;
            if dx.min(dy) < MIN_MODULE || !ASPECT.contains(&(dx / dy)) {
                continue;
            }
            let (margins, limit): (&[f32], _) = if USUAL_ASPECT.contains(&(dx / dy)) {
                (&[0., 0.25, 0.5, 1.], BORDER_ERROR)
            } else {
                (&[0.], 0.75 * BORDER_ERROR)
            };
            let half = |a: usize, b: usize, c: usize, d: usize| {
                [0, 1].map(|axis| (q[a][axis] - q[b][axis] + q[c][axis] - q[d][axis]) * 0.25)
            };
            let (ex, ey) = (half(1, 0, 2, 3), half(3, 0, 2, 1));
            for &margin in margins {
                let (wider, higher) = (margin * 2. / cols, margin * 2. / rows);
                let expanded: [Point; 4] = std::array::from_fn(|i| {
                    let sx = if i == 0 || i == 3 { -wider } else { wider };
                    let sy = if i < 2 { -higher } else { higher };
                    [0, 1].map(|axis| q[i][axis] + sx * ex[axis] + sy * ey[axis])
                });
                let fit = rectangle_transform(size.w, size.h, expanded).and_then(|t| {
                    let score = border(image, w, h, &t, [size.w, size.h], limit)?;
                    Some((score, *size, t, expanded))
                });
                // Beyond a quarter of a module, a margin follows only one that fits.
                if fit.is_none() && margin > 0. {
                    break;
                }
                hypotheses.extend(fit);
            }
        }
    }
}

fn detection(read: crate::qr::Payload, polygon: [Point; 4], error: f32) -> Detection {
    Detection {
        assembled_rows: false,
        bytes: Some(read.bytes),
        structured_append: read.structured_append,
        reader_initialization: read.reader_initialization,
        linked: false,
        addon: None,
        codabar_start_stop: None,
        format: "DataMatrix".into(),
        text: read.text,
        polygon,
        support: 1,
        error,
        gs1: read.gs1,
    }
}

fn detect_with_retries(
    w: usize,
    h: usize,
    regions: &mut crate::regions::Regions,
    binary_images: &mut crate::binarization::Images<'_>,
    refine: bool,
    retries: Retries,
) -> (Vec<Detection>, bool) {
    let mut results: Vec<Detection> = Vec::new();
    let mut matrix = Vec::new();
    let mut attempts = 0;
    let mut refinements = 0;
    let gray = binary_images.gray();
    // The best grids of the unread candidates, and whether they are light on dark.
    let mut unread: Vec<(f32, datamatrix::Size, [Point; 4], bool)> = Vec::new();
    // Modes 2 and 3 invert modes 0 and 1; their components come with those.
    let mut inverses: [Option<Components>; 2] = [None, None];
    for mode in 0..retries.thresholds {
        if binary_images.is_duplicate(mode) {
            continue;
        }
        let labelled = mode.checked_sub(2).and_then(|mode| inverses[mode].take());
        let components = if let Some(inverse) = labelled {
            inverse
        } else if mode + 2 < retries.thresholds {
            let [direct, inverse] = fast_component_pair(binary_images.get_with_runs(mode), w, h);
            inverses[mode] = Some(inverse);
            direct
        } else {
            fast_components(binary_images.get(mode), w, h)
        };
        let image = binary_images.get(mode);
        let (proposals, limited) = proposals_from_components(&components);
        regions.limited |= limited;
        // Light-on-dark candidates (threshold modes 2 and 3) keep the clean bar.
        let region_limit = if mode < 2 {
            retries.region_error
        } else {
            CLEAN_BORDER
        };
        for (original, completed) in proposals {
            let Some(solid) = l_border_admitted(image, w, h, (original, completed)) else {
                continue;
            };
            if near_result(&results, &original) {
                continue;
            }
            let mut hypotheses = Vec::new();
            for q in orientations(image, (w, h), original, solid) {
                fitting_grids(image, (w, h), q, &mut hypotheses);
            }
            hypotheses.sort_by(|a, b| a.0.total_cmp(&b.0));
            if refine {
                refine_hypotheses(image, w, h, &mut hypotheses, &mut refinements);
            }
            regions.limited |= hypotheses.len() > DECODE_LIMIT;
            let before = results.len();
            for &(score, size, t, polygon) in hypotheses.iter().take(DECODE_LIMIT) {
                attempts += 1;
                if attempts > ATTEMPTS {
                    return (results, true);
                }
                if sample_grid(image, [w, h], &t, [size.w, size.h], &mut matrix) {
                    if score <= region_limit {
                        regions.add("DataMatrix", polygon, 1. - score, 1);
                    }
                    if let Some((read, flipped)) = datamatrix::decode_grid(&matrix, size.w, size.h)
                    {
                        let polygon = if flipped { mirrored(polygon) } else { polygon };
                        results.push(detection(read, polygon, score));
                        break;
                    }
                }
            }
            if results.len() == before {
                // The best grid, and the best one of another size.
                let best = hypotheses.first().map(|h| (h.1.w, h.1.h));
                let other = hypotheses.iter().find(|h| Some((h.1.w, h.1.h)) != best);
                let kept = hypotheses.first().into_iter().chain(other).filter(|h| {
                    let chance = completed.is_some() && h.1.w * h.1.h <= FEW_MODULES;
                    h.0 <= if chance { CHANCE_ERROR } else { GRAY_ERROR }
                });
                unread.extend(kept.map(|h| (h.0, h.1, h.3, mode >= 2)));
            }
        }
    }
    unread.retain(|candidate| !near_result(&results, &candidate.2));
    unread.sort_by(|a, b| a.0.total_cmp(&b.0));
    refine_unread(gray, (w, h), &unread, retries.gray, &mut results);
    if retries.crops {
        let best = unread.iter().take(CROP_GRIDS);
        let quads: Vec<_> = best.map(|candidate| candidate.2).collect();
        results.extend(crop_retries_for(gray, (w, h), &quads, &results));
    }
    (results, false)
}

/// Refines the best grids of `unread` on the gray levels, skipping symbols already read, and
/// adds what they read to `results`: up to `attempts` with a border that stands out, among
/// four times as many.
fn refine_unread(
    gray: &[u8],
    dimensions: (usize, usize),
    unread: &[(f32, datamatrix::Size, [Point; 4], bool)],
    mut attempts: usize,
    results: &mut Vec<Detection>,
) {
    for &(score, size, quad, inverted) in unread.iter().take(4 * attempts) {
        if attempts == 0 {
            break;
        }
        if near_result(results, &quad) {
            continue;
        }
        let Some(refined) = crate::dm_gray::refine(gray, dimensions, quad, size, inverted) else {
            continue;
        };
        attempts -= 1;
        if let Some((read, polygon)) = refined.decode() {
            results.push(detection(read, polygon, score));
        }
    }
}

/// Bounding box of a quad padded by `pad` of its size, clamped to the frame.
fn padded_box(quad: &[Point; 4], pad: f32, (w, h): (usize, usize)) -> Option<[usize; 4]> {
    let low = |axis: usize| quad.iter().map(|p| p[axis]).fold(f32::INFINITY, f32::min);
    let high = |axis: usize| {
        quad.iter()
            .map(|p| p[axis])
            .fold(f32::NEG_INFINITY, f32::max)
    };
    let (x0, x1, y0, y1) = (low(0), high(0), low(1), high(1));
    let (px, py) = ((x1 - x0) * pad, (y1 - y0) * pad);
    let clamp = |v: f32, limit: usize| {
        crate::numeric::f32_usize(v.max(0.).min(crate::numeric::usize_f32(limit)))
    };
    let result = [
        clamp(x0 - px, w),
        clamp(y0 - py, h),
        clamp(x1 + px, w),
        clamp(y1 + py, h),
    ];
    (result[2] > result[0] + 8 && result[3] > result[1] + 8).then_some(result)
}

/// Longest side of an unread candidate box that is enlarged instead of reduced.
const SMALL_BOX: usize = 96;

/// Reads of a candidate box, detected on a copy enlarged `factor` times (1 is the source
/// scale) and mapped back to source coordinates.
fn enlarged_reads(
    gray: &[u8],
    (w, h): (usize, usize),
    [x0, y0, x1, y1]: [usize; 4],
    factor: usize,
) -> Vec<Detection> {
    let window = [x0, y0, x1 - x0, y1 - y0];
    let (large, out_w, out_h) = crate::resample::enlarge(gray, w, h, window, factor);
    let mut crop_regions = crate::regions::Regions::default();
    let mut images = crate::binarization::Images::new(&large, out_w, out_h);
    let (mut reads, _) = detect_with_retries(
        out_w,
        out_h,
        &mut crop_regions,
        &mut images,
        true,
        CROP_PASS,
    );
    let scale = crate::numeric::usize_f32(factor);
    for read in &mut reads {
        for point in &mut read.polygon {
            *point = [
                crate::numeric::usize_f32(x0) + point[0] / scale,
                crate::numeric::usize_f32(y0) + point[1] / scale,
            ];
        }
    }
    reads
}

/// Large symbols whose modules span tens of pixels leave candidates that do not
/// decode at full resolution, and tiny ones with two-pixel modules leave candidates the
/// binary pass cannot sample. Retry the most extensive unread candidate on an
/// area-averaged crop and the largest small one on an enlarged crop, which both removes
/// the module blur and keeps the cost proportional to the candidate, not the frame.
pub(crate) fn crop_retries_for(
    gray: &[u8],
    (w, h): (usize, usize),
    unread: &[[Point; 4]],
    results: &[Detection],
) -> Vec<Detection> {
    /// Long side of the averaged crop.
    const TARGET: usize = 192;
    let mut boxes: Vec<[usize; 4]> = Vec::new();
    let mut smalls: Vec<([usize; 4], usize)> = Vec::new();
    for quad in unread {
        if near_result(results, quad) {
            continue;
        }
        let Some(candidate) = padded_box(quad, 0.12, (w, h)) else {
            continue;
        };
        let (cw, ch) = (candidate[2] - candidate[0], candidate[3] - candidate[1]);
        if cw.max(ch) <= SMALL_BOX && cw.max(ch) >= 20 && cw.max(ch) <= 3 * cw.min(ch) {
            if let Some(wide) = padded_box(quad, 0.3, (w, h)) {
                let long = (wide[2] - wide[0]).max(wide[3] - wide[1]);
                smalls.push((wide, (160 / long).clamp(2, 8)));
            }
            continue;
        }
        if cw.max(ch) < TARGET * 3 / 2 || cw.max(ch) > 3 * cw.min(ch) {
            continue;
        }
        let covered = |outer: &[usize; 4]| {
            candidate[0] >= outer[0]
                && candidate[1] >= outer[1]
                && candidate[2] <= outer[2]
                && candidate[3] <= outer[3]
        };
        boxes.retain(|other| {
            !(other[0] >= candidate[0]
                && other[1] >= candidate[1]
                && other[2] <= candidate[2]
                && other[3] <= candidate[3])
        });
        if !boxes.iter().any(covered) {
            boxes.push(candidate);
        }
    }
    let area = |b: &[usize; 4]| (b[2] - b[0]) * (b[3] - b[1]);
    let mut found: Vec<Detection> = Vec::new();
    // `max_by_key` keeps the last of equal boxes, the reversed order the first.
    if let Some(candidate) = boxes.into_iter().rev().max_by_key(area) {
        let (cw, ch) = (candidate[2] - candidate[0], candidate[3] - candidate[1]);
        let long = cw.max(ch);
        let (out_w, out_h) = ((cw * TARGET / long).max(8), (ch * TARGET / long).max(8));
        let small = crate::resample::sampled_average(gray, w, candidate, (out_w, out_h));
        let mut crop_regions = crate::regions::Regions::default();
        let mut images = crate::binarization::Images::new(&small, out_w, out_h);
        let (reads, _) = detect_with_retries(
            out_w,
            out_h,
            &mut crop_regions,
            &mut images,
            true,
            CROP_PASS,
        );
        let scale = [
            crate::numeric::usize_f32(cw) / crate::numeric::usize_f32(out_w),
            crate::numeric::usize_f32(ch) / crate::numeric::usize_f32(out_h),
        ];
        let origin = [
            crate::numeric::usize_f32(candidate[0]),
            crate::numeric::usize_f32(candidate[1]),
        ];
        for mut read in reads {
            for point in &mut read.polygon {
                *point = [
                    origin[0] + point[0] * scale[0],
                    origin[1] + point[1] * scale[1],
                ];
            }
            if !near_result(&found, &read.polygon) && !near_result(results, &read.polygon) {
                found.push(read);
            }
        }
    }
    if let Some((candidate, factor)) = smalls.into_iter().rev().max_by_key(|(b, _)| area(b)) {
        for read in enlarged_reads(gray, (w, h), candidate, factor) {
            if !near_result(&found, &read.polygon) && !near_result(results, &read.polygon) {
                found.push(read);
            }
        }
    }
    found
}

#[cfg(test)]
mod geometry_tests {
    use super::*;
    #[test]
    fn rectangle_mapping_matches_general_projective_solution() {
        for q in [
            [[10., 20.], [170., 20.], [170., 90.], [10., 90.]],
            [[20., 12.], [154., 43.], [133., 121.], [6., 97.]],
            [[133., 121.], [154., 43.], [20., 12.], [6., 97.]],
        ] {
            let source = [[0., 0.], [32., 0.], [32., 12.], [0., 12.]];
            let general = crate::qr_detect::homography(source, q).unwrap();
            let fast = rectangle_transform(32, 12, q).unwrap();
            for y in 0..=12 {
                for x in 0..=32 {
                    let a = map(
                        &general,
                        crate::numeric::f64_f32(f64::from(x)),
                        crate::numeric::f64_f32(f64::from(y)),
                    );
                    let b = map(
                        &fast,
                        crate::numeric::f64_f32(f64::from(x)),
                        crate::numeric::f64_f32(f64::from(y)),
                    );
                    assert!((a[0] - b[0]).hypot(a[1] - b[1]) < 0.001);
                }
            }
        }
    }
    #[test]
    fn only_alternating_sides_are_clock_tracks() {
        let (w, h) = (64, 64);
        let side = ([8., 8.], [56., 8.], [0., 40.]);
        let mut image = vec![false; w * h];
        // A solid rule, then a blank area.
        for x in 8..56 {
            for y in 8..16 {
                image[y * w + x] = true;
            }
        }
        let flat = |image: &[bool]| clock_track_is_flat(image, (w, h), side.0, side.1, side.2);
        assert!(flat(&image));
        assert!(flat(&vec![false; w * h]));
        // Alternating modules of four pixels, the clock track of a 12-module symbol.
        for x in 8..56 {
            for y in 8..16 {
                image[y * w + x] = (x - 8) / 4 % 2 == 0;
            }
        }
        assert!(!flat(&image));
        // A side that leaves the frame is never called flat.
        assert!(!clock_track_is_flat(
            &image,
            (w, h),
            [8., 62.],
            [56., 62.],
            [0., 40.]
        ));
    }
    #[test]
    fn enclosing_edge_budget_reports_only_truncation() {
        for count in [12_u16, 13] {
            let points: Vec<_> = (0..count)
                .map(|i| {
                    let angle = f32::from(i) * std::f32::consts::TAU / f32::from(count);
                    [20. * angle.cos(), 20. * angle.sin()]
                })
                .collect();
            let mut limited = false;
            let _ = enclosing_quad(&points, 0., &mut limited);
            assert_eq!(limited, count > 12);
        }
    }
    #[test]
    fn the_sides_of_a_hull_place_its_lost_corner() {
        // A trapezoid whose corner at (90, 10) is cut off.
        let hull = [[10., 0.], [70., 7.5], [89., 30.], [80., 100.], [0., 100.]];
        let q = [[10., 0.], [89., 30.], [80., 100.], [0., 100.]];
        let [x, y] = tangent_corner(&hull, &q, 1).unwrap();
        assert!(
            (x - 91.55).abs() < 0.1 && (y - 10.19).abs() < 0.1,
            "{x} {y}"
        );
        // Without a side of the hull that runs along the outline.
        let cut = [[10., 0.], [50., 60.], [80., 100.], [0., 100.]];
        assert_eq!(tangent_corner(&cut, &cut, 1), None);
    }
    #[test]
    fn reconstructs_an_unprinted_corner_from_supporting_edges() {
        let q = enclosing_quad(
            &[[0., 0.], [8., 0.], [10., 2.], [10., 10.], [0., 10.]],
            0.,
            &mut false,
        )
        .unwrap();
        for expected in [[0., 0.], [10., 0.], [10., 10.], [0., 10.]] {
            assert!(q
                .iter()
                .any(|p| (p[0] - expected[0]).abs() < 1e-5 && (p[1] - expected[1]).abs() < 1e-5));
        }
    }
}

#[cfg(test)]
fn enclosing_quad_reference(poly: &[Point], pixel_margin: f32) -> Option<[Point; 4]> {
    if poly.len() < 4 {
        return None;
    }
    let mut edges: Vec<_> = (0..poly.len()).collect();
    edges.sort_by(|&a, &b| {
        let length = |i: usize| {
            let p = poly[i];
            let q = poly[(i + 1) % poly.len()];
            (p[0] - q[0]).hypot(p[1] - q[1])
        };
        length(b).total_cmp(&length(a))
    });
    edges.truncate(12);
    edges.sort_unstable();
    let lines: Vec<_> = edges
        .iter()
        .map(|&i| {
            let p = poly[i];
            let q = poly[(i + 1) % poly.len()];
            let a = p[1] - q[1];
            let b = q[0] - p[0];
            [
                a,
                b,
                a * p[0] + b * p[1] - pixel_margin * (a.abs() + b.abs()),
            ]
        })
        .collect();
    let mut best = None;
    let mut best_area = f32::INFINITY;
    for a in 0..lines.len() {
        for b in a + 1..lines.len() {
            for c in b + 1..lines.len() {
                for d in c + 1..lines.len() {
                    let selected = [lines[a], lines[b], lines[c], lines[d]];
                    let mut quad = [[0.; 2]; 4];
                    let mut valid = true;
                    for i in 0..4 {
                        let p = selected[i];
                        let q = selected[(i + 1) % 4];
                        let denominator = p[0] * q[1] - q[0] * p[1];
                        if denominator.abs() < 1e-5 {
                            valid = false;
                            break;
                        }
                        quad[i] = [
                            (p[2] * q[1] - q[2] * p[1]) / denominator,
                            (p[0] * q[2] - q[0] * p[2]) / denominator,
                        ];
                        if selected
                            .iter()
                            .any(|l| l[0] * quad[i][0] + l[1] * quad[i][1] < l[2] - 0.02)
                        {
                            valid = false;
                            break;
                        }
                    }
                    if !valid {
                        continue;
                    }
                    let area = (0..4)
                        .map(|i| {
                            let p = quad[i];
                            let q = quad[(i + 1) % 4];
                            p[0] * q[1] - p[1] * q[0]
                        })
                        .sum::<f32>()
                        * 0.5;
                    if area > 0. && area < best_area {
                        best_area = area;
                        best = Some(quad);
                    }
                }
            }
        }
    }
    best
}

#[cfg(test)]
mod intersection_cache_tests {
    use super::*;
    #[test]
    fn cached_intersections_preserve_exact_enclosing_quad() {
        let mut seed = 1341_u32;
        for _ in 0..100 {
            let points = (0..64)
                .map(|_| {
                    seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    let x = f32::from(u16::try_from(seed % 1200).unwrap());
                    seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    [x, f32::from(u16::try_from(seed % 1200).unwrap())]
                })
                .collect();
            let polygon = hull(points);
            for margin in [0., 0.25, 1.] {
                assert_eq!(
                    enclosing_quad(&polygon, margin, &mut false),
                    enclosing_quad_reference(&polygon, margin)
                );
            }
        }
    }
}

#[cfg(test)]
mod l_border_gate_tests {
    use super::*;
    #[expect(
        clippy::cast_precision_loss,
        clippy::cast_possible_truncation,
        clippy::cast_possible_wrap,
        clippy::cast_sign_loss,
        reason = "Test-only pixel sampling reference deliberately retains the exact prior arithmetic and checked image indices."
    )]
    fn l_border_edges_reference(
        image: &[bool],
        w: usize,
        h: usize,
        quad: [Point; 4],
    ) -> [usize; 4] {
        let center = quad
            .iter()
            .fold([0., 0.], |s, p| [s[0] + p[0] * 0.25, s[1] + p[1] * 0.25]);
        let mut solid = [0; 4];
        for edge in 0..4 {
            let edge_start = quad[edge];
            let edge_end = quad[(edge + 1) % 4];
            let inward = [
                center[0] - f32::midpoint(edge_start[0], edge_end[0]),
                center[1] - f32::midpoint(edge_start[1], edge_end[1]),
            ];
            let length = inward[0].hypot(inward[1]);
            if length < 1. {
                return [0; 4];
            }
            for offset in [0.25, 0.75, 1.5, length / 32., length / 12.] {
                let mut black = 0;
                for i in 0..24 {
                    let fraction = (i as f32 + 0.2 + (i as f32 * 0.381_966).fract() * 0.6) / 24.;
                    let x = (edge_start[0]
                        + fraction * (edge_end[0] - edge_start[0])
                        + inward[0] * offset / length)
                        .floor() as isize;
                    let y = (edge_start[1]
                        + fraction * (edge_end[1] - edge_start[1])
                        + inward[1] * offset / length)
                        .floor() as isize;
                    if x >= 0
                        && y >= 0
                        && x < w as isize
                        && y < h as isize
                        && image[y as usize * w + x as usize]
                    {
                        black += 1;
                    }
                }
                solid[edge] = solid[edge].max(black);
                if black >= 18 {
                    break;
                }
            }
        }
        solid
    }
    #[test]
    fn early_sampling_preserves_every_used_border_class() {
        let mut seed = 1487_u32;
        for case in 0..200 {
            let image: Vec<bool> = (0..96 * 96)
                .map(|i| {
                    seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    match case % 4 {
                        0 => seed % 7 < 4,
                        1 => (i % 96) % 13 < 9,
                        2 => (i / 96) % 13 < 9,
                        _ => !seed.is_multiple_of(31),
                    }
                })
                .collect();
            let shift = f32::from(u8::try_from(case % 17).unwrap());
            let quad = [[-2. + shift, 1.], [81., 3. + shift], [93., 91.], [4., 87.]];
            let actual = l_border_edges(&image, 96, 96, quad);
            let expected = l_border_edges_reference(&image, 96, 96, quad);
            for threshold in [15, 18] {
                assert_eq!(
                    actual.map(|n| n >= threshold),
                    expected.map(|n| n >= threshold)
                );
            }
        }
    }
}

#[cfg(test)]
mod region_error_tests {
    use super::*;

    /// A 12 x 12 module border with an empty interior, 8 pixels per module and a
    /// four-module quiet zone. Five light clock-track modules are dark, so the right
    /// grid scores a border error of 5 / 48 and never decodes.
    fn damaged_border() -> (Vec<u8>, usize) {
        let (modules, scale, quiet) = (12, 8, 4);
        let side = (modules + 2 * quiet) * scale;
        let dark = |column: usize, row: usize| {
            let flipped = (row == 0 && [1, 3, 5].contains(&column))
                || (column == modules - 1 && [2, 4].contains(&row));
            flipped
                || column == 0
                || row == modules - 1
                || (row == 0 && column.is_multiple_of(2))
                || (column == modules - 1 && row % 2 == 1)
        };
        let gray = (0..side * side)
            .map(|i| {
                let (x, y) = (i % side / scale, i / side / scale);
                let inside =
                    (quiet..quiet + modules).contains(&x) && (quiet..quiet + modules).contains(&y);
                if inside && dark(x - quiet, y - quiet) {
                    20
                } else {
                    235
                }
            })
            .collect();
        (gray, side)
    }

    fn recorded(retries: Retries, inverted: bool) -> usize {
        let (mut gray, side) = damaged_border();
        if inverted {
            for value in &mut gray {
                *value = 255 - *value;
            }
        }
        let mut regions = crate::regions::Regions::default();
        let mut images = crate::binarization::Images::new(&gray, side, side);
        let (reads, _) = detect_with_retries(side, side, &mut regions, &mut images, true, retries);
        assert!(reads.is_empty());
        let found: Vec<_> = regions
            .candidates
            .iter()
            .filter(|region| region.format == "DataMatrix")
            .collect();
        // The damaged border is only fair: a region it records scores below a clean one.
        assert!(
            found
                .iter()
                .all(|region| region.localization_score < CLEAN_REGION_SCORE)
        );
        found.len()
    }

    #[test]
    fn a_fair_border_records_a_region_from_medium() {
        // Low keeps clean borders only; Medium and up record the fair one, so the facade
        // retries it on a crop.
        assert_eq!(recorded(mode_retries(DetectorMode::Scanner(0)), false), 0);
        assert_eq!(recorded(mode_retries(DetectorMode::Scanner(1)), false), 1);
        assert_eq!(recorded(CROP_PASS, false), 0);
    }

    #[test]
    fn a_fair_light_on_dark_border_records_no_region() {
        assert_eq!(recorded(mode_retries(DetectorMode::Scanner(1)), true), 0);
    }

    /// `rows` with modules of `scale` pixels and a four-module quiet zone, light on dark
    /// when `inverted`.
    fn drawn(rows: &[String], scale: [usize; 2], inverted: bool) -> (Vec<u8>, usize, usize) {
        let (w, h) = ((rows[0].len() + 8) * scale[0], (rows.len() + 8) * scale[1]);
        let gray = (0..w * h)
            .map(|i| {
                let (x, y) = (
                    (i % w / scale[0]).wrapping_sub(4),
                    (i / w / scale[1]).wrapping_sub(4),
                );
                let module = rows.get(y).and_then(|row| row.as_bytes().get(x));
                if (module == Some(&b'1')) == inverted {
                    235
                } else {
                    20
                }
            })
            .collect();
        (gray, w, h)
    }

    /// The modules of "TAPIRSCAN-DM-42", 16 x 16.
    fn symbol() -> Vec<String> {
        crate::dm_gray::tests::ROWS.map(String::from).to_vec()
    }

    fn reads((gray, w, h): &(Vec<u8>, usize, usize), retries: Retries) -> Vec<Detection> {
        let mut regions = crate::regions::Regions::default();
        let mut images = crate::binarization::Images::new(gray, *w, *h);
        detect_with_retries(*w, *h, &mut regions, &mut images, false, retries).0
    }

    /// Texts read from [`symbol`], light on dark when `inverted`, with the retry limits
    /// `retries`.
    fn symbol_reads(retries: Retries, inverted: bool) -> Vec<String> {
        let reads = reads(&drawn(&symbol(), [4, 4], inverted), retries);
        reads.into_iter().map(|read| read.text).collect()
    }

    #[test]
    fn a_light_on_dark_symbol_is_read_beside_a_dark_on_light_one() {
        let (dark, w, h) = drawn(&symbol(), [6, 6], false);
        let (light, ..) = drawn(&symbol(), [6, 6], true);
        let rows = dark.chunks(w).zip(light.chunks(w));
        let pair = (rows.flat_map(|(a, b)| [a, b].concat()).collect(), 2 * w, h);
        for mode in [0, 1] {
            let found = reads(&pair, mode_retries(DetectorMode::Scanner(mode)));
            let mut right: Vec<_> = found
                .iter()
                .map(|r| r.polygon[0][0] > crate::numeric::usize_f32(w))
                .collect();
            right.sort_unstable();
            assert_eq!(right, [false, true], "mode {mode}");
        }
    }

    #[test]
    fn a_squashed_symbol_with_damaged_clock_tracks_is_read() {
        // Eight of the 64 border modules are wrong.
        let mut rows = symbol();
        rows[0].replace_range(4..12, "11111111");
        for row in &mut rows[4..12] {
            row.replace_range(15.., "1");
        }
        for mode in [0, 1] {
            let retries = mode_retries(DetectorMode::Scanner(mode));
            for scale in [[4, 7], [7, 4]] {
                let found = reads(&drawn(&rows, scale, false), retries);
                assert_eq!(found.len(), 1, "mode {mode}, {scale:?}");
                assert_eq!(found[0].text, "TAPIRSCAN-DM-42");
            }
        }
    }

    #[test]
    fn a_tilted_symbol_with_a_light_corner_is_read() {
        // The corner between the clock tracks of a symbol of an even size is light. Under
        // these views the other three do not make up a parallelogram with it.
        let rows = symbol();
        let side = 200;
        for quad in [
            [[40., 30.], [150., 52.], [168., 160.], [22., 172.]],
            [[30., 38.], [160., 24.], [152., 150.], [42., 165.]],
            [[60., 25.], [178., 70.], [130., 180.], [18., 130.]],
        ] {
            let modules = [[0., 0.], [16., 0.], [16., 16.], [0., 16.]];
            let to_modules = crate::qr_detect::homography(quad, modules).unwrap();
            let gray: Vec<u8> = (0..side * side)
                .map(|i| {
                    let [x, y] = [i % side, i / side].map(|v| crate::numeric::usize_f32(v) + 0.5);
                    let [x, y] = map(&to_modules, x, y);
                    let inside = [x, y].iter().all(|v| (0. ..16.).contains(v));
                    let module = |v: f32| crate::numeric::f32_usize(v);
                    let dark = inside && rows[module(y)].as_bytes()[module(x)] == b'1';
                    if dark { 40 } else { 210 }
                })
                .collect();
            for mode in [0, 1] {
                let retries = mode_retries(DetectorMode::Scanner(mode));
                let found = reads(&(gray.clone(), side, side), retries);
                assert_eq!(found.len(), 1, "mode {mode}, {quad:?}");
                assert_eq!(found[0].text, "TAPIRSCAN-DM-42");
            }
        }
    }

    #[test]
    fn a_fair_crop_searches_the_dark_on_light_thresholds_only() {
        let text = vec!["TAPIRSCAN-DM-42".to_string()];
        assert_eq!(
            symbol_reads(mode_retries(DetectorMode::Scanner(1)), false),
            text
        );
        assert_eq!(
            symbol_reads(mode_retries(DetectorMode::Scanner(1)), true),
            text
        );
        assert_eq!(
            symbol_reads(mode_retries(DetectorMode::FairDataMatrixCrop), false),
            text
        );
        assert_eq!(
            symbol_reads(mode_retries(DetectorMode::FairDataMatrixCrop), true),
            Vec::<String>::new()
        );
    }

    /// The bits of a border of `modules` per side with an empty interior, 4 pixels per
    /// module.
    fn clean_border(modules: usize) -> (Vec<bool>, usize) {
        let (side, last) = (4 * modules, modules - 1);
        let dark = |i: usize| {
            let (x, y) = (i % side / 4, i / side / 4);
            x == 0 || y == last || (y == 0 && x % 2 == 0) || (x == last && y % 2 == 1)
        };
        ((0..side * side).map(dark).collect(), side)
    }

    #[test]
    fn a_corner_without_ink_admits_only_the_l_away_from_it() {
        let (image, side) = clean_border(12);
        let quad = [[0., 0.], [48., 0.], [48., 48.], [0., 48.]];
        let admitted = |completed| l_border_admitted(&image, side, side, (quad, completed));
        // The L lies on the sides 2 and 3, which meet in corner 3, away from corner 1.
        assert!(admitted(None).is_some());
        assert!(admitted(Some(1)).is_some());
        for corner in [0, 2, 3] {
            assert_eq!(admitted(Some(corner)), None, "corner {corner}");
        }
    }

    #[test]
    fn a_border_fits_with_a_third_of_a_clock_track_blank_or_solid_but_not_with_two() {
        for modules in [12, 24, 48, 64] {
            let (image, side) = clean_border(modules);
            let end = crate::numeric::usize_f32(side);
            let quad = [[0., 0.], [end, 0.], [end, end], [0., end]];
            let t = rectangle_transform(modules, modules, quad).unwrap();
            let fit = |image: &[bool]| border(image, side, side, &t, [modules; 2], BORDER_ERROR);
            assert_eq!(fit(&image), Some(0.));
            for ink in [false, true] {
                let mut top = image.clone();
                for row in top.chunks_exact_mut(side).take(4) {
                    row[4..side / 3].fill(ink);
                }
                assert!(fit(&top).is_some(), "{modules} modules, ink {ink}");
            }
            assert_eq!(fit(&vec![true; side * side]), None);
        }
    }

    #[test]
    fn a_mirrored_square_symbol_is_read_with_its_own_outline() {
        let rows = crate::dm_gray::tests::ROWS;
        let bits: Vec<bool> = rows
            .iter()
            .flat_map(|r| r.bytes().map(|b| b == b'1'))
            .collect();
        let (read, flipped) = datamatrix::decode_grid(&bits, 16, 16).unwrap();
        assert_eq!((read.text.as_str(), flipped), ("TAPIRSCAN-DM-42", false));
        // The mirror image over the diagonal through the corner of the L.
        let mirror: Vec<bool> = (0..256)
            .map(|i| bits[(15 - i % 16) * 16 + 15 - i / 16])
            .collect();
        let (read, flipped) = datamatrix::decode_grid(&mirror, 16, 16).unwrap();
        assert_eq!((read.text.as_str(), flipped), ("TAPIRSCAN-DM-42", true));
        let corners = [[0., 0.], [1., 0.], [1., 1.], [0., 1.]];
        assert_eq!(mirrored(corners), [[1., 1.], [1., 0.], [0., 0.], [0., 1.]]);
    }

    #[test]
    fn an_averaged_copy_reads_no_crops_and_no_light_on_dark_symbols() {
        let copy = mode_retries(DetectorMode::AveragedDataMatrixCopy);
        assert!(!copy.crops);
        assert_eq!(copy.thresholds, 2);
        assert_eq!(copy.gray, 6);
        assert_eq!(symbol_reads(copy, false), ["TAPIRSCAN-DM-42"]);
        assert_eq!(symbol_reads(copy, true), Vec::<String>::new());
    }
}
