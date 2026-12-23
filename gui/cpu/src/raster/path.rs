use alloc::vec::Vec;
use core::ops::{Add, Mul, Neg, Sub};

use blit::{LogicalRect, Paint, PhysicalRect, Scale2};
use blit_gui::{
    path::{self, Cap, FillRule, Join, Verb},
    style::Fill,
};

use crate::{
    DamageTracker, Pixel, PixelBuffer, PremultipliedRgbaColor, RenderContext, RenderStrategy, math,
    raster::fill::PreparedFill,
};

const TOLERANCE: f32 = 0.125;
// accumulation cells per band, 32kb stays within the l1 of small cores
const BAND_CELLS: usize = 1 << 13;

/// antialiased path fills and strokes with reusable analytic scanline rasterization
#[derive(Default)]
pub struct Renderer {
    edges: Vec<Edge>,
    cells: Vec<f32>,
    /// one bit per cell an edge wrote, so the sweep skips untouched runs a word at a time
    touched: Vec<u32>,
    spans: Vec<Span>,
    rows: Vec<u32>,
}

impl<B: PixelBuffer, S: RenderStrategy<B>, D: DamageTracker> Paint<path::FramePath, f32> for crate::Renderer<B, S, D> {
    fn paint(&mut self, bounds: LogicalRect, value: &path::FramePath) {
        self.record(bounds).push_render::<Renderer>(*value, None);
    }
}

pub struct Prepared {
    bounds: PhysicalRect,
    rows: usize,
    fill: PreparedFill,
}

struct Span {
    start: u32,
    end: u32,
    alpha: u8,
}

/// edge oriented downward with its original winding
#[derive(Clone, Copy)]
struct Edge {
    x: f32,
    top: f32,
    bottom: f32,
    slope: f32,
    sign: f32,
}

/// a flattened subpath starts, draws through runs of points, then ends
enum Flat {
    Start(Vec2),
    Points(Points),
    End { closed: bool },
}

impl<P: Pixel> crate::Render<P> for Renderer {
    type Input = path::FramePath;
    type Prepared = Option<Prepared>;

    fn prepare(&mut self, input: &path::FramePath, cx: &mut RenderContext<'_, P>) -> Option<Prepared> {
        let path = input.view(cx.list);
        let fill = path.fill.normalized();
        if let Fill::Solid(color) = fill
            && PremultipliedRgbaColor::with_opacity(color, path.opacity).alpha == 0
        {
            return None;
        }
        let gradient = !matches!(fill, Fill::Solid(_));
        let bounds = cx.visible()?.intersection(cx.damage_bounds)?;
        let scale = cx.scale;
        let origin = Vec2::new(bounds.x as f32, bounds.y as f32);
        let half = path.stroke.map_or(0.0, |stroke| stroke.width * scale * 0.5);
        if path.stroke.is_some() && !(half > 0.0 && half.is_finite()) {
            return None;
        }
        // arcs and offset curves turn at most this per chord so their sagitta stays within tolerance
        let step =
            math::sqrtf(8.0 * TOLERANCE / half).clamp(core::f32::consts::PI / 1024.0, core::f32::consts::FRAC_PI_2);

        let (width, height) = (bounds.width as usize, bounds.height as usize);
        let (width_f, height_f) = (width as f32, height as f32);
        let mut geo = [f32::INFINITY, f32::INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY];
        self.edges.clear();
        let edges = &mut self.edges;
        // a non finite edge would leak winding so its path draws nothing
        let mut finite = true;
        // edges left of the bounds still contribute winding so only the other sides cull
        let mut emit = |a: Vec2, b: Vec2| {
            finite &= (a.x + a.y + b.x + b.y).is_finite();
            if gradient {
                geo[0] = geo[0].min(a.x).min(b.x);
                geo[1] = geo[1].min(a.y).min(b.y);
                geo[2] = geo[2].max(a.x).max(b.x);
                geo[3] = geo[3].max(a.y).max(b.y);
            }
            let (top, bottom, sign) = if a.y < b.y { (a, b, 1.0) } else { (b, a, -1.0) };
            let (dx, dy) = (bottom.x - top.x, bottom.y - top.y);
            if dy >= 1e-6 && bottom.y > 0.0 && top.y < height_f && a.x.min(b.x) < width_f {
                edges.push(Edge {
                    x: top.x,
                    top: top.y,
                    bottom: bottom.y,
                    slope: dx / dy,
                    sign,
                });
            }
        };
        let flatten = Flatten {
            verbs: path.verbs.iter(),
            input: path.points,
            scale,
            origin,
            // drawing before the first move starts at the logical origin
            current: -origin,
            start: -origin,
            open: false,
            moved: false,
            pending: None,
            bend: if path.stroke.is_some() { 1.0 / step } else { 0.0 },
        };
        if let Some(stroke) = path.stroke {
            stroke_path(flatten, stroke, half, step, &mut emit);
        } else {
            let (mut start, mut previous) = (Vec2::new(0.0, 0.0), Vec2::new(0.0, 0.0));
            for event in flatten {
                match event {
                    Flat::Start(point) => (start, previous) = (point, point),
                    Flat::Points(points) => {
                        for point in points {
                            emit(previous, point);
                            previous = point;
                        }
                    }
                    Flat::End { .. } => emit(previous, start),
                }
            }
        }
        if !finite || self.edges.is_empty() {
            return None;
        }

        let rule = if path.stroke.is_some() {
            FillRule::NonZero
        } else {
            path.rule
        };
        // rasterize bands of rows so the accumulation cells stay cache resident at any size
        let (stride, words) = (width + 1, (width + 1).div_ceil(32));
        let band = (BAND_CELLS / stride).clamp(1, height);
        if self.cells.len() < band * stride {
            self.cells.resize(band * stride, 0.0);
        }
        if self.touched.len() < band * words {
            self.touched.resize(band * words, 0);
        }
        if band < height {
            self.edges.sort_unstable_by(|a, b| a.top.total_cmp(&b.top));
        }
        // edges live in place, edges[..active] cross into this band and edges[next..] start below it
        let (mut active, mut next) = (0, 0);
        let rows = self.rows.len();
        let first_span = self.spans.len();
        for top in (0..height).step_by(band) {
            let rows_here = band.min(height - top);
            let end = (top + rows_here) as f32;
            let enter = if band < height {
                next + self.edges[next..].partition_point(|edge| edge.top < end)
            } else {
                self.edges.len()
            };
            let cells = &mut self.cells[..rows_here * stride];
            let touched = &mut self.touched[..rows_here * words];
            // survivors compact down over edges that ended, which every index already passed
            let mut kept = 0;
            for index in (0..active).chain(next..enter) {
                let edge = self.edges[index];
                rasterize_edge(cells, touched, width, top, rows_here, &edge);
                if edge.bottom > end {
                    self.edges[kept] = edge;
                    kept += 1;
                }
            }
            (active, next) = (kept, enter);
            for (row_cells, row_touched) in cells.chunks_exact_mut(stride).zip(touched.chunks_exact_mut(words)) {
                self.rows.push(self.spans.len() as u32);
                let mut acc = 0.0_f32;
                let mut run_start = 0;
                let mut run_alpha = 0_u8;
                // coverage only changes at touched cells, which the sweep visits in order and clears
                for (word, base) in row_touched.iter_mut().zip((0..).step_by(32)) {
                    let mut bits = core::mem::take(word);
                    while bits != 0 {
                        let x = base + bits.trailing_zeros() as usize;
                        bits &= bits - 1;
                        acc += core::mem::take(&mut row_cells[x]);
                        if x == width {
                            break;
                        }
                        let coverage = match rule {
                            FillRule::NonZero => acc.abs().min(1.0),
                            // winding folds into a triangle wave of period two
                            FillRule::EvenOdd => {
                                let folded = acc.abs() - 2.0 * math::floorf(acc.abs() * 0.5);
                                1.0 - (folded - 1.0).abs()
                            }
                        };
                        let alpha = (coverage * 255.0 + 0.5) as u8;
                        if alpha != run_alpha {
                            if run_alpha != 0 {
                                self.spans.push(Span {
                                    start: run_start,
                                    end: x as u32,
                                    alpha: run_alpha,
                                });
                            }
                            run_start = x as u32;
                            run_alpha = alpha;
                        }
                    }
                }
                if run_alpha != 0 {
                    self.spans.push(Span {
                        start: run_start,
                        end: width as u32,
                        alpha: run_alpha,
                    });
                }
            }
        }
        if self.spans.len() == first_span {
            self.rows.truncate(rows);
            return None;
        }
        self.rows.push(self.spans.len() as u32);

        let fill_bounds = if gradient {
            LogicalRect::new(geo[0] + origin.x, geo[1] + origin.y, geo[2] - geo[0], geo[3] - geo[1])
                .to_physical(Scale2::IDENTITY)
        } else {
            cx.bounds
        };
        let fill = PreparedFill::new(
            fill,
            fill_bounds,
            path.opacity,
            PremultipliedRgbaColor::default(),
            cx.gradients,
        );
        Some(Prepared { bounds, rows, fill })
    }

    fn render(&mut self, prepared: &Option<Prepared>, cx: &mut RenderContext<'_, P>) {
        let Some(prepared) = prepared else {
            return;
        };
        cx.for_each_span_in(prepared.bounds, |span| {
            let row = (span.y - prepared.bounds.y) as usize;
            let range = self.rows[prepared.rows + row] as usize..self.rows[prepared.rows + row + 1] as usize;
            let left = span.x - prepared.bounds.x;
            let right = left + span.pixels.len() as i32;
            // runs sort by x so the first past the span ends the row
            for run in &self.spans[range] {
                if run.start as i32 >= right {
                    break;
                }
                let from = (run.start as i32).max(left);
                let to = (run.end as i32).min(right);
                if from < to {
                    let coverage = math::mul_255_round(run.alpha, span.coverage);
                    prepared.fill.draw_span(
                        span.gradients,
                        prepared.bounds.x + from,
                        span.y,
                        coverage,
                        &mut span.pixels[(from - left) as usize..(to - left) as usize],
                    );
                }
            }
        });
    }

    fn finish_frame(&mut self) {
        self.spans.clear();
        self.rows.clear();
    }
}

/// walks path verbs relative to the bounds origin as subpaths that only end once they drew
struct Flatten<'a> {
    verbs: core::slice::Iter<'a, Verb>,
    input: &'a [blit::Point<f32>],
    scale: f32,
    origin: Vec2,
    current: Vec2,
    start: Vec2,
    open: bool,
    /// a move awaits its first drawing verb so a bare close still marks a dot
    moved: bool,
    /// a verb can yield two events so the second waits here
    pending: Option<Flat>,
    /// pieces per radian a stroked curve turns so its offset stays within tolerance
    bend: f32,
}

impl Iterator for Flatten<'_> {
    type Item = Flat;

    fn next(&mut self) -> Option<Flat> {
        if let Some(event) = self.pending.take() {
            return Some(event);
        }
        loop {
            let Some(verb) = self.verbs.next() else {
                return core::mem::take(&mut self.open).then_some(Flat::End { closed: false });
            };
            let (args, rest) = self.input.split_at(verb.points());
            self.input = rest;
            let (scale, origin) = (self.scale, self.origin);
            let at = |i: usize| Vec2::new(args[i].x * scale, args[i].y * scale) - origin;
            let from = self.current;
            // the control polygon turns at least as far as its curve
            let turn = |legs: [Vec2; 2]| math::atan2f(legs[0].cross(legs[1]).abs(), legs[0].dot(legs[1])) * self.bend;
            let points = match verb {
                Verb::Move => {
                    (self.current, self.start, self.moved) = (at(0), at(0), true);
                    if core::mem::take(&mut self.open) {
                        return Some(Flat::End { closed: false });
                    }
                    continue;
                }
                Verb::Close => {
                    self.current = self.start;
                    if core::mem::take(&mut self.open) {
                        self.pending = Some(Flat::End { closed: true });
                        return Some(Flat::Points(Points::line(self.start)));
                    }
                    if core::mem::take(&mut self.moved) {
                        self.pending = Some(Flat::End { closed: true });
                        return Some(Flat::Start(self.start));
                    }
                    continue;
                }
                Verb::Line => Points::line(at(0)),
                Verb::Quad => {
                    let (control, end) = (at(0), at(1));
                    let d = from - control * 2.0 + end;
                    let mut n = math::sqrtf(d.length() * 0.25 / TOLERANCE);
                    if self.bend > 0.0 {
                        n = n.max(turn([control - from, end - control]));
                    }
                    Points::curve(Vec2::new(0.0, 0.0), d, (control - from) * 2.0, from, end, n)
                }
                Verb::Cubic => {
                    let (p1, p2, end) = (at(0), at(1), at(2));
                    let (d1, d2) = (from - p1 * 2.0 + p2, p1 - p2 * 2.0 + end);
                    let mut n = math::sqrtf(math::sqrtf(d1.dot(d1).max(d2.dot(d2))) * 0.75 / TOLERANCE);
                    if self.bend > 0.0 {
                        let legs = [p1 - from, p2 - p1, end - p2];
                        n = n.max(if legs[1] == Vec2::new(0.0, 0.0) {
                            turn([legs[0], legs[2]])
                        } else {
                            turn([legs[0], legs[1]]) + turn([legs[1], legs[2]])
                        });
                    }
                    let a = end - from + (p1 - p2) * 3.0;
                    Points::curve(a, d1 * 3.0, (p1 - from) * 3.0, from, end, n)
                }
            };
            self.current = points.end;
            // drawing after a close continues from the closed subpath's start
            if !self.open {
                (self.open, self.moved) = (true, false);
                self.pending = Some(Flat::Points(points));
                return Some(Flat::Start(from));
            }
            return Some(Flat::Points(points));
        }
    }
}

/// points along a line or curve evaluated from power basis coefficients with horner's rule
#[derive(Clone, Copy)]
struct Points {
    a: Vec2,
    b: Vec2,
    c: Vec2,
    d: Vec2,
    end: Vec2,
    i: u32,
    n: u32,
    inv: f32,
}

impl Points {
    /// direction of travel at the last point yielded, or at the start before any
    fn tangent(&self) -> Vec2 {
        let t = self.i as f32 * self.inv;
        (self.a * (3.0 * t) + self.b * 2.0) * t + self.c
    }

    fn line(end: Vec2) -> Self {
        let zero = Vec2::new(0.0, 0.0);
        Self {
            a: zero,
            b: zero,
            c: zero,
            d: zero,
            end,
            i: 0,
            n: 1,
            inv: 0.0,
        }
    }

    fn curve(a: Vec2, b: Vec2, c: Vec2, d: Vec2, end: Vec2, pieces: f32) -> Self {
        let n = math::ceilf(pieces).clamp(1.0, 1024.0);
        Self {
            a,
            b,
            c,
            d,
            end,
            i: 0,
            n: n as u32,
            inv: 1.0 / n,
        }
    }
}

impl Iterator for Points {
    type Item = Vec2;

    #[inline]
    fn next(&mut self) -> Option<Vec2> {
        if self.i >= self.n {
            return None;
        }
        self.i += 1;
        if self.i == self.n {
            return Some(self.end);
        }
        let t = self.i as f32 * self.inv;
        Some(((self.a * t + self.b) * t + self.c) * t + self.d)
    }
}

#[inline]
fn ceil_usize(v: f32) -> usize {
    let i = v as usize;
    i + usize::from(v > i as f32)
}

/// accumulates an edge that crosses the band of rows starting at row top
/// rows derive from the unclipped edge so output does not depend on banding
fn rasterize_edge(cells: &mut [f32], touched: &mut [u32], width: usize, top: usize, rows: usize, edge: &Edge) {
    let (x0, y0, slope, sign) = (edge.x, edge.top, edge.slope, edge.sign);
    let start = y0.max(top as f32);
    let end = edge.bottom.min((top + rows) as f32);
    let (stride, words, width_f) = (width + 1, (width + 1).div_ceil(32), width as f32);
    let mut sx0 = x0 + (start - y0) * slope;
    for row in start as usize..ceil_usize(end) {
        let row_top = row as f32;
        let seg_y1 = end.min(row_top + 1.0);
        let h = seg_y1 - start.max(row_top);
        let sx1 = x0 + (seg_y1 - y0) * slope;
        let (left, right) = if sx0 <= sx1 { (sx0, sx1) } else { (sx1, sx0) };
        sx0 = sx1;
        if left >= width_f {
            continue;
        }
        let row = row - top;
        let row_cells = &mut cells[row * stride..(row + 1) * stride];
        let row_touched = &mut touched[row * words..(row + 1) * words];
        let mut touch = |col: usize| row_touched[col / 32] |= 1 << (col % 32);
        if right <= 0.0 {
            row_cells[0] += sign * h;
            touch(0);
            continue;
        }
        let col_start = left.max(0.0) as usize;
        let dx = right - left;
        if dx < 1e-6 || (left >= 0.0 && right <= (col_start + 1) as f32) {
            let x_mid = (0.5 * (left + right) - col_start as f32).clamp(0.0, 1.0);
            row_cells[col_start] += sign * h * (1.0 - x_mid);
            row_cells[col_start + 1] += sign * h * x_mid;
            touch(col_start);
            touch(col_start + 1);
            continue;
        }
        let col_end = ceil_usize(right.min(width_f));
        let scale_h = sign * h / dx;
        if left < 0.0 {
            row_cells[0] += (-left) * scale_h;
        }
        for col in col_start..col_end {
            let c0 = left.max(col as f32);
            let c1 = right.min((col + 1) as f32);
            let sub_h = (c1 - c0) * scale_h;
            let x_mid = 0.5 * (c0 + c1) - col as f32;
            row_cells[col] += sub_h * (1.0 - x_mid);
            row_cells[col + 1] += sub_h * x_mid;
            touch(col);
        }
        touch(col_end);
    }
}

/// strokes each flattened subpath as rails offset along the curve's normals, joined and capped,
/// so the outline is a union of closed pieces that all wind the same way
fn stroke_path<F: FnMut(Vec2, Vec2)>(
    flatten: Flatten<'_>,
    stroke: path::Stroke<'_>,
    half: f32,
    step: f32,
    emit: &mut F,
) {
    // a miter longer than the limit times the width bevels instead
    let miter_denom = 2.0 / (stroke.miter_limit * stroke.miter_limit);
    // an odd dash pattern repeats once more so its dashes and gaps alternate,
    // and one finer than the tolerance draws solid
    let (dash, scale) = (stroke.dash, flatten.scale);
    let cycle = dash.iter().sum::<f32>() * if dash.len() % 2 == 1 { 2.0 } else { 1.0 };
    let dashed = cycle * scale > TOLERANCE && cycle.is_finite() && dash.iter().all(|&length| length >= 0.0);
    // each subpath starts the pattern at the offset as its entry, the length left in it, and whether it draws
    let initial = if dashed {
        let mut offset = stroke.dash_offset - cycle * math::floorf(stroke.dash_offset / cycle);
        let (mut index, mut on) = (0, true);
        while offset > 0.0 && offset >= dash[index] {
            offset -= dash[index];
            (index, on) = ((index + 1) % dash.len(), !on);
        }
        (index, (dash[index] - offset) * scale, on)
    } else {
        (0, 0.0, true)
    };

    // clockwise arcs of at most half a turn split into equal steps of at most step,
    // optionally mirrored through the center
    let emit_arc = |center: Vec2, from: Vec2, to: Vec2, mirror: bool, emit: &mut F| {
        let mut segment = |a: Vec2, b: Vec2| {
            emit(center + a * half, center + b * half);
            if mirror {
                emit(center - a * half, center - b * half);
            }
        };
        let angle = math::atan2f(from.cross(to).abs(), from.dot(to));
        let steps = math::ceilf(angle / step) as u32;
        let mut previous = from;
        if steps > 1 {
            let (sin, cos) = math::sincosf(-angle / steps as f32);
            for _ in 1..steps {
                let next = Vec2::new(previous.x * cos - previous.y * sin, previous.x * sin + previous.y * cos);
                segment(previous, next);
                previous = next;
            }
        }
        segment(previous, to);
    };

    // the outer side takes the join and the inner side closes through the center
    // a straight reversal has no inner side so the left one takes the join alone
    let emit_join = |p: Vec2, n0: Vec2, n1: Vec2, emit: &mut F| {
        let ((a, b), (c, d)) = if n0.cross(n1) <= 0.0 {
            ((n0, n1), (-n1, -n0))
        } else {
            ((-n1, -n0), (n0, n1))
        };
        emit(p + c * half, p);
        emit(p, p + d * half);
        let (p0, p1) = (p + a * half, p + b * half);
        let denom = 1.0 + a.dot(b);
        match stroke.join {
            Join::Miter if denom > 1e-6 && denom >= miter_denom => {
                let miter = p + (a + b) * (half / denom);
                emit(p0, miter);
                emit(miter, p1);
            }
            Join::Miter | Join::Bevel => emit(p0, p1),
            Join::Round => emit_arc(p, a, b, false, emit),
        }
    };

    // rails turning inside a curve sweep the normal through p, a round join plus the mirrored
    // sector on its inner side that a join between verbs leaves to the overlapping pieces
    // the sector closes through the same spokes as the join so they wind twice
    let emit_turn = |p: Vec2, n0: Vec2, n1: Vec2, emit: &mut F| {
        let ((a, b), (c, d)) = if n0.cross(n1) <= 0.0 {
            ((n0, n1), (-n1, -n0))
        } else {
            ((-n1, -n0), (n0, n1))
        };
        for _ in 0..2 {
            emit(p + c * half, p);
            emit(p, p + d * half);
        }
        emit_arc(p, a, b, true, emit);
    };

    // caps the end whose normal is n, extending along the tangent n turned back
    let emit_cap = |p: Vec2, n: Vec2, emit: &mut F| {
        let (p0, p1) = (p + n * half, p - n * half);
        match stroke.cap {
            Cap::Butt => emit(p0, p1),
            Cap::Square => {
                let t = Vec2::new(n.y, -n.x) * half;
                emit(p0, p0 + t);
                emit(p0 + t, p1 + t);
                emit(p1 + t, p1);
            }
            Cap::Round => emit_arc(p, n, -n, false, emit),
        }
    };

    // unit left normal of the curve, or of the step d where the tangent predicts under
    // a thousandth of it, which is rounding noise where the curve stalls
    let normal = |tangent: Vec2, inv: f32, d: Vec2| {
        let v = if tangent.dot(tangent) * (inv * inv) > 1e-6 * d.dot(d) {
            tangent
        } else {
            d
        };
        Vec2::new(-v.y, v.x) * (1.0 / v.length())
    };

    // a solid subpath's start with its normal, the last point, and the normal its rails end with while drawing
    let (mut first, mut p, mut last) = (None, Vec2::new(0.0, 0.0), None);
    let (mut index, mut remaining, mut on) = initial;
    for event in flatten {
        match event {
            Flat::Start(point) => {
                (first, p, last) = (None, point, None);
                (index, remaining, on) = initial;
            }
            Flat::Points(mut points) => {
                let head = points.tangent();
                // the curve's normal at p and the normal its rails end with, known once the first piece is
                let mut normals = None;
                while let Some(b) = points.next() {
                    let d = b - p;
                    if d.dot(d) == 0.0 {
                        continue;
                    }
                    let (n0, rail) = normals.unwrap_or_else(|| {
                        let n0 = normal(head, points.inv, d);
                        if on {
                            match last {
                                Some(last) => emit_join(p, last, n0, emit),
                                None if dashed => emit_cap(p, -n0, emit),
                                None => first = Some((p, n0)),
                            }
                        }
                        (n0, n0)
                    });
                    let n1 = normal(points.tangent(), points.inv, d);
                    // the piece offsets along the curve's normals while that keeps it a convex quad,
                    // otherwise the curve bends tighter than the stroke and the piece offsets along its chord
                    let limit = half * n0.cross(n1).abs();
                    let (from, to) = if d.cross(n0) > limit && d.cross(n1) > limit {
                        (n0, n1)
                    } else {
                        let chord = normal(d, 0.0, d);
                        (chord, chord)
                    };
                    if on && rail != from {
                        emit_turn(p, rail, from, emit);
                    }
                    // dashes end and start where the pattern falls along the piece, on its rails exactly
                    let (mut q, mut m) = (p, from);
                    if dashed {
                        let length = d.length();
                        let mut at = 0.0;
                        loop {
                            // dashes end on a piece's end but start within the next piece, along it
                            let next = at + remaining;
                            if next > length || next == length && !on {
                                break;
                            }
                            at = next;
                            let t = at / length;
                            let (q1, m1) = (p + d * t, from + (to - from) * t);
                            if on {
                                emit(q + m * half, q1 + m1 * half);
                                emit(q1 - m1 * half, q - m * half);
                                emit_cap(q1, m1, emit);
                            } else {
                                emit_cap(q1, -m1, emit);
                            }
                            (q, m, on) = (q1, m1, !on);
                            index = (index + 1) % dash.len();
                            remaining = dash[index] * scale;
                        }
                        remaining -= length - at;
                    }
                    if on {
                        emit(q + m * half, b + to * half);
                        emit(b - to * half, q - m * half);
                    }
                    (p, normals) = (b, Some((n1, to)));
                }
                if let Some((n, rail)) = normals {
                    if on && rail != n {
                        emit_turn(p, rail, n, emit);
                    }
                    last = on.then_some(n);
                }
            }
            Flat::End { closed } => match (first, last) {
                (Some((start, n1)), Some(n0)) if closed => emit_join(start, n0, n1, emit),
                // a subpath that never moves draws as a dot
                (None, None) if on && stroke.cap != Cap::Butt => {
                    emit_cap(p, Vec2::new(0.0, 1.0), emit);
                    emit_cap(p, Vec2::new(0.0, -1.0), emit);
                }
                (first, last) => {
                    if let Some(n0) = last {
                        emit_cap(p, n0, emit);
                    }
                    if let Some((start, n1)) = first {
                        emit_cap(start, -n1, emit);
                    }
                }
            },
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
struct Vec2 {
    x: f32,
    y: f32,
}

impl Vec2 {
    const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }

    fn dot(self, other: Self) -> f32 {
        self.x * other.x + self.y * other.y
    }

    fn cross(self, other: Self) -> f32 {
        self.x * other.y - self.y * other.x
    }

    fn length(self) -> f32 {
        math::sqrtf(self.dot(self))
    }
}

impl Add for Vec2 {
    type Output = Self;

    fn add(self, other: Self) -> Self {
        Self::new(self.x + other.x, self.y + other.y)
    }
}

impl Sub for Vec2 {
    type Output = Self;

    fn sub(self, other: Self) -> Self {
        Self::new(self.x - other.x, self.y - other.y)
    }
}

impl Mul<f32> for Vec2 {
    type Output = Self;

    fn mul(self, scale: f32) -> Self {
        Self::new(self.x * scale, self.y * scale)
    }
}

impl Neg for Vec2 {
    type Output = Self;

    fn neg(self) -> Self {
        Self::new(-self.x, -self.y)
    }
}
