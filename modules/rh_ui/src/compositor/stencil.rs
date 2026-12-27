use super::{LayoutNodeContext, Mat4, UiStencilOp, UiStencilState, retainer};
use std::{collections::BTreeMap, sync::Arc};

use super::UiBlendMode;
use paint::{Fragments, RetainerPaint};
mod paint;
mod predicate;
use predicate::Scope;
mod sdf;
type Span = (i32, i32);
pub(super) type Mask = Option<Arc<Coverage>>;

/// Half-open runs of physical samples. Empty rows cost nothing; ordinary HUDs
/// never construct a coverage map unless a stencil writer or Retainer needs it.
#[derive(Default, Debug, Clone)]
pub(super) struct Coverage {
    pub(super) rows: BTreeMap<i32, Vec<Span>>,
    dpi: f32,
}

#[derive(Default)]
pub(super) struct StencilCoverage {
    values: BTreeMap<i32, Vec<(i32, i32, u8)>>,
    inherited: Mask,
    pub(super) scope: Scope,
    sample_origin: [i32; 2],
    painted: Option<RetainerPaint>,
}

#[derive(Clone, Copy)]
pub(super) struct Footprint<'a> {
    pub xf: &'a Mat4,
    pub rect: [f32; 4],
    pub clip: [f32; 4],
    pub parent: &'a [[f32; 2]],
    pub dpi: f32,
}

impl Footprint<'_> {
    fn samples(&self) -> Coverage {
        let polygon = retainer::clipped_quad(self.xf, self.rect, self.clip, self.parent);
        Coverage::polygon(&polygon, self.dpi)
    }
}

impl Coverage {
    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    pub fn hash_into(&self, state: &mut impl std::hash::Hasher) {
        use std::hash::Hash;
        self.dpi.to_bits().hash(state);
        self.rows.hash(state);
    }

    pub fn polygon(vertices: &[[f32; 2]], dpi: f32) -> Self {
        let dpi = dpi.clamp(0.5, 4.0);
        let index = |v: f32| (v * dpi - 0.5).ceil() as i32;
        let mut result = Self {
            dpi,
            ..Self::default()
        };
        let Some(y_min) = vertices.iter().map(|p| index(p[1])).min() else {
            return result;
        };
        let y_max = vertices.iter().map(|p| index(p[1])).max().unwrap();
        for row in y_min..y_max {
            let y = (row as f32 + 0.5) / dpi;
            let (mut left, mut right) = (f32::INFINITY, f32::NEG_INFINITY);
            for (a, b) in vertices.iter().zip(vertices.iter().cycle().skip(1)) {
                if (a[1] <= y) != (b[1] <= y) {
                    let x = a[0] + (b[0] - a[0]) * (y - a[1]) / (b[1] - a[1]);
                    left = left.min(x);
                    right = right.max(x);
                }
            }
            let run = (index(left), index(right));
            if run.0 < run.1 {
                result.rows.insert(row, vec![run]);
            }
        }
        result
    }

    fn intersect(&mut self, other: &Self) {
        self.rows.retain(|y, row| {
            let Some(mask) = other.rows.get(y) else {
                return false;
            };
            let mut output = Vec::new();
            for &(left, right) in row.iter() {
                for &(start, end) in &mask[mask.partition_point(|&(_, end)| end <= left)..] {
                    if start >= right {
                        break;
                    }
                    output.push((left.max(start), right.min(end)));
                }
            }
            *row = output;
            !row.is_empty()
        });
    }
}

impl Coverage {
    pub fn sample_at(&self, x: f32, y: f32) -> Option<[f32; 2]> {
        // Normalizing an integer OS pixel by the window size and converting back via
        // logical DPI can land one floating-point ULP below the original integer.
        let index = |v: f32| {
            let px = v * self.dpi;
            let nearest = px.round();
            if (px - nearest).abs() <= 2.0 * f32::EPSILON * px.abs().max(1.0) {
                nearest as i32
            } else {
                px.floor() as i32
            }
        };
        let col = index(x);
        let row = index(y);
        let runs = self.rows.get(&row)?;
        let &(start, _) = runs.get(runs.partition_point(|&(_, end)| end <= col))?;
        (start <= col).then_some([(col as f32 + 0.5) / self.dpi, (row as f32 + 0.5) / self.dpi])
    }
}

// Visit both nonzero stencil runs and the implicit cleared pixels between them.
fn visit(row: &[(i32, i32, u8)], start: i32, end: i32, mut emit: impl FnMut(i32, i32, u8)) {
    let mut cursor = start;
    for &(left, right, value) in &row[row.partition_point(|&(_, right, _)| right <= start)..] {
        if left >= end {
            break;
        }
        if cursor < left {
            emit(cursor, left, 0);
        }
        cursor = right.min(end);
        emit(left.max(start), cursor, value);
    }
    if cursor < end {
        emit(cursor, end, 0);
    }
}

fn mutates(state: UiStencilState) -> bool {
    matches!(
        state.op,
        UiStencilOp::Write | UiStencilOp::Inc | UiStencilOp::Dec
    )
}

impl StencilCoverage {
    pub fn attachment(
        &self,
        inherited: Mask,
        group: UiStencilState,
        footprint: &[[f32; 2]],
        dpi: f32,
    ) -> Self {
        // Fragment derivative quads are aligned to the active render target's own origin.
        let sample_origin = [0, 1].map(|axis| {
            footprint
                .iter()
                .map(|p| (p[axis] * dpi).floor() as i32)
                .min()
                .unwrap_or(0)
        });
        Self {
            inherited,
            scope: Scope::Any,
            sample_origin,
            values: BTreeMap::new(),
            painted: (mutates(group) || self.painted.is_some() && group.color_write)
                .then(RetainerPaint::default),
        }
    }

    pub fn take_paint(&mut self) -> Option<RetainerPaint> {
        self.painted.take()
    }

    fn record(&mut self, state: UiStencilState, fragments: &Fragments, blend: UiBlendMode) {
        if state.color_write
            && blend != UiBlendMode::Additive
            && let Some(painted) = &mut self.painted
        {
            painted.paint(fragments);
        }
        if !mutates(state) {
            return;
        }
        for (&y, spans) in &fragments.area.rows {
            let row = self.values.entry(y).or_default();
            for &(start, end) in spans {
                let first = row.partition_point(|&(_, r, _)| r <= start);
                let last = row.partition_point(|&(l, _, _)| l < end);
                let overlap = &row[first..last];
                let mut updated = Vec::new();
                if let Some(&(l, _, v)) = overlap.first()
                    && l < start
                {
                    updated.push((l, start, v));
                }
                visit(overlap, start, end, |l, r, old| {
                    let value = match state.op {
                        UiStencilOp::Write => state.ref_val,
                        UiStencilOp::Inc => old.saturating_add(1),
                        UiStencilOp::Dec => old.saturating_sub(1),
                        _ => unreachable!(),
                    };
                    if value != 0 {
                        updated.push((l, r, value));
                    }
                });
                if let Some(&(_, r, v)) = overlap.last()
                    && r > end
                {
                    updated.push((end, r, v));
                }
                row.splice(first..last, updated);
            }
        }
    }

    pub fn write(
        &mut self,
        stencil: UiStencilState,
        bounds: Footprint,
        ctx: &LayoutNodeContext,
        visible: &Mask,
        time_s: f32,
    ) -> Option<Coverage> {
        if (!mutates(stencil) && !(stencil.color_write && self.painted.is_some()))
            || ctx.style.opacity <= 0.002
        {
            return None;
        }
        let mut fragments = sdf::writer_samples(
            bounds,
            ctx,
            stencil,
            time_s,
            self.painted.is_some(),
            self.sample_origin,
        );
        let shared = mutates(stencil) && sdf::builtin_fragment(ctx);
        // The private Retainer attachment is painted before its inherited stencil is applied at blit.
        let unclipped = (shared && visible.is_some()).then(|| fragments.area.clone());
        if let Some(mask) = visible {
            fragments.area.intersect(mask);
        }
        self.record(stencil, &fragments, ctx.style.blend_mode);
        shared.then(|| unclipped.unwrap_or(fragments.area))
    }

    pub fn backdrop_visible(
        &self,
        bounds: Footprint,
        ctx: &LayoutNodeContext,
        mask: &Mask,
        time_s: f32,
    ) -> bool {
        sdf::backdrop_visible(bounds, ctx, mask.as_deref(), time_s, self.sample_origin)
    }

    pub fn blit(
        &mut self,
        group: UiStencilState,
        painted: Option<RetainerPaint>,
        opacity: f32,
        blend: UiBlendMode,
    ) {
        if opacity > 0.002
            && let Some(painted) = painted
        {
            self.record(group, &painted.composite(opacity), blend);
        }
    }

    pub fn mask(&self, stencil: UiStencilState, bounds: Footprint) -> Mask {
        let test = !matches!(self.scope, Scope::Any)
            || matches!(
                stencil.op,
                UiStencilOp::TestEq
                    | UiStencilOp::TestNeq
                    | UiStencilOp::TestLe
                    | UiStencilOp::TestGe
            );
        let accepts = |value| {
            self.scope.accepts(value) && predicate::accepts(stencil.op, stencil.ref_val, value)
        };
        if self.inherited.is_none() && (!test || self.values.is_empty() && accepts(0)) {
            return None;
        }
        if test && self.values.is_empty() && !accepts(0) {
            return Some(Arc::default());
        }
        let mut area = bounds.samples();
        if let Some(inherited) = &self.inherited {
            area.intersect(inherited);
        }
        if test {
            area.rows.retain(|y, runs| {
                let stencil = self.values.get(y).map(Vec::as_slice).unwrap_or(&[]);
                let mut accepted: Vec<Span> = Vec::new();
                for &(start, end) in runs.iter() {
                    visit(stencil, start, end, |l, r, value| {
                        if accepts(value) {
                            if let Some(last) = accepted.last_mut()
                                && last.1 == l
                            {
                                last.1 = r;
                            } else {
                                accepted.push((l, r));
                            }
                        }
                    });
                }
                *runs = accepted;
                !runs.is_empty()
            });
        }
        Some(Arc::new(area))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pixels(left: i32, right: i32, alpha: f32) -> Fragments {
        Fragments::uniform(
            Coverage {
                rows: BTreeMap::from([(0, vec![(left, right)])]),
                dpi: 1.0,
            },
            alpha,
        )
    }

    #[test]
    fn stencil_operations_preserve_both_sides_and_saturate() {
        let mut attachment = StencilCoverage::default();
        for (l, r, op, value) in [
            (0, 8, UiStencilOp::Write, 254),
            (2, 6, UiStencilOp::Inc, 0),
            (4, 7, UiStencilOp::Inc, 0),
            (5, 6, UiStencilOp::Dec, 0),
            (3, 4, UiStencilOp::Write, 0),
        ] {
            attachment.record(
                UiStencilState {
                    op,
                    ref_val: value,
                    color_write: false,
                },
                &pixels(l, r, 1.0),
                UiBlendMode::Normal,
            );
        }
        let mut values = Vec::new();
        visit(&attachment.values[&0], -1, 9, |l, r, val| {
            values.extend((l..r).map(|_| val))
        });
        assert_eq!(values, [0, 254, 254, 255, 0, 255, 254, 255, 254, 0]);
    }

    #[test]
    fn snapped_box_stencil_includes_only_covered_antialiased_corner_samples() {
        let mut ui = crate::UniversalUiRuntime::new(600.0, 390.0);
        let dpi = 2.25;
        ui.set_physical_viewport(600, 390, dpi);
        ui.hot_reload_rhui(
            r#"<Panel class="root"><Panel class="writer"/>
            <Button class="reader" @click="box.pick"/></Panel>"#,
        )
        .unwrap();
        ui.hot_reload_rhss(
            r#"
            .root {width:100%;height:100%;pointer-events:none}
            .writer {position:absolute;left:76px;top:45px;width:88px;height:64px;
                     background:#fff;stencil-op:write;stencil-ref:5}
            .reader {position:absolute;width:230px;height:150px;pointer-events:auto;
                     stencil-op:test-eq;stencil-ref:5}
        "#,
        );
        ui.build_frame(0.016);
        for (x, y, expected) in [
            (369, 244, true),
            (369, 101, true),
            (368, 245, true),
            (368, 100, true),
            (368, 244, true),
            (370, 244, false),
            (367, 245, false),
            (369, 245, false),
        ] {
            let hit = ui.hit_test_click(x as f32 / dpi, y as f32 / dpi);
            assert_eq!(
                hit.dispatched_command.as_deref() == Some("box.pick"),
                expected,
                "{x},{y}"
            );
        }
    }

    #[test]
    fn retainer_blends_child_alpha_before_applying_group_opacity() {
        let mut layer = RetainerPaint::default();
        layer.paint(&pixels(1, 4, 0.04));
        layer.paint(&pixels(3, 6, 0.04));
        // Each single layer is below the blit's actual fragment-discard threshold.
        // Only their overlap has enough accumulated alpha to write to the parent attachment.
        let result = layer.composite(0.03);
        assert_eq!(result.area.rows[&0], [(3, 4)]);
    }
}
