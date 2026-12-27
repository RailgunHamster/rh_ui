//! Map a displayed pointer to the contributing input samples of the presented UI.
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
mod color;
pub use color::{ColorAttachment, ColorBlend, ColorBounds, FragmentColors};

#[derive(Clone, Debug)]
pub enum CoverageOp {
    /// Final-color difference with one painted control removed from this submitted frame.
    TargetDifference {
        id: String,
        size: [u32; 2],
        visible: Arc<[bool]>,
    },
    PresentedDifference {
        size: [u32; 2],
        visible: Arc<[bool]>,
    },
    Overwrite {
        origin: [u32; 2],
        end: [u32; 2],
    },
    Blit {
        source: [u32; 2],
        destination: [u32; 2],
    },
    FragmentAlpha {
        size: [u32; 2],
        alpha: Arc<[u8]>,
    },
    Blend {
        colors: FragmentColors,
        mode: ColorBlend,
        attachment: ColorAttachment,
    },
    SourceColors {
        size: [u32; 2],
        before: Arc<[[f32; 3]]>,
        after: Arc<[[f32; 3]]>,
    },
}

#[derive(Clone, Default, Debug)]
pub struct PointerCoverage {
    pub size: [u32; 2],
    pub operations: Vec<CoverageOp>,
}

#[derive(Clone, Copy)]
struct Sample {
    bounds: ColorBounds,
    actual: Option<ColorBounds>,
    painted: bool,
    owns: bool,
    verified: Option<bool>,
}

impl Sample {
    fn survives(self) -> bool {
        if self.painted
            && let Some(v) = self.verified
        {
            return self.owns && v;
        }
        self.owns
            && self.bounds.has_signal()
            && (!self.painted || self.actual.is_none_or(|actual| actual.has_signal()))
    }
}

fn taps(pixel: [u32; 2], source: [u32; 2], destination: [u32; 2]) -> [([u32; 2], f64); 4] {
    let axis = |n: usize| {
        let pos = (pixel[n] as f64 + 0.5) * source[n] as f64 / destination[n] as f64 - 0.5;
        let lo = pos.floor();
        let frac = pos - lo;
        let clamp = |v: f64| v.clamp(0.0, source[n].saturating_sub(1) as f64) as u32;
        [(clamp(lo), 1.0 - frac), (clamp(lo + 1.0), frac)]
    };
    let x = axis(0);
    let y = axis(1);
    std::array::from_fn(|i| ([x[i & 1].0, y[i / 2].0], x[i & 1].1 * y[i / 2].1))
}

impl PointerCoverage {
    pub fn target_source_point<'a>(
        &self,
        point: [f32; 2],
        viewport: [f32; 2],
        target: impl Fn([f32; 2]) -> Option<(&'a str, bool)>,
    ) -> Option<[f32; 2]> {
        if !self
            .operations
            .iter()
            .any(|op| matches!(op, CoverageOp::TargetDifference { .. }))
        {
            return self.source_point_for_hit(point, viewport, |p| {
                target(p).is_some_and(|(_, region)| region)
            });
        }
        if (0..2).any(|axis| self.size[axis] == 0 || !(0.0..viewport[axis]).contains(&point[axis]))
        {
            return None;
        }
        let px = std::array::from_fn::<_, 2, _>(|i| {
            (point[i] as f64 * self.size[i] as f64 / viewport[i] as f64).floor() as u32
        });
        let at = (px[1] * self.size[0] + px[0]) as usize;
        let transmitted = self.map_point(point, viewport, false, false, None);
        let exact_layer = std::cell::OnceCell::new();
        let hardware_signal = self.operations.iter().any(|op| {
            matches!(op,
            CoverageOp::TargetDifference { visible, .. } if visible[at])
        });
        self.map_point(
            point,
            viewport,
            false,
            hardware_signal,
            Some(&|sample| {
                if let Some((id, region)) = target(sample) {
                    if region {
                        return transmitted.is_some();
                    }
                    for op in &self.operations {
                        if let CoverageOp::TargetDifference {
                            id: key,
                            size,
                            visible,
                        } = op
                            && key == id
                        {
                            debug_assert_eq!(self.size, *size);
                            return visible[at];
                        }
                    }
                }
                *exact_layer.get_or_init(|| self.source_point(point, viewport)) == Some(sample)
            }),
        )
    }
    fn sample(
        &self,
        stop: usize,
        p: [u32; 2],
        cache: &mut HashMap<(usize, [u32; 2]), Sample>,
        compare_ui_colors: bool,
    ) -> Sample {
        if let Some(&cached) = cache.get(&(stop, p)) {
            return cached;
        }
        let initial = Sample {
            bounds: ColorBounds::UNORM,
            actual: None,
            painted: false,
            owns: true,
            verified: None,
        };
        let value = if stop == 0 {
            initial
        } else {
            let i = stop - 1;
            match &self.operations[i] {
                CoverageOp::Blit {
                    source,
                    destination,
                } => {
                    let mut weighted = Sample {
                        bounds: ColorBounds {
                            low: [0.0; 3],
                            high: [0.0; 3],
                        },
                        actual: Some(ColorBounds {
                            low: [0.0; 3],
                            high: [0.0; 3],
                        }),
                        painted: false,
                        owns: false,
                        verified: None,
                    };
                    for (coord, w) in taps(p, *source, *destination) {
                        if w <= 0.0 {
                            continue;
                        }
                        let v = self.sample(i, coord, cache, compare_ui_colors);
                        let w = w as f32;
                        weighted.owns |= v.owns;
                        weighted.painted |= v.painted;
                        let mix = |dst: &mut ColorBounds, src: ColorBounds| {
                            for c in 0..3 {
                                dst.low[c] += src.low[c] * w;
                                dst.high[c] += src.high[c] * w;
                            }
                        };
                        mix(&mut weighted.bounds, v.bounds);
                        if let (Some(dst), Some(src)) = (&mut weighted.actual, v.actual) {
                            mix(dst, src);
                        } else {
                            weighted.actual = None;
                        }
                    }
                    weighted
                }
                CoverageOp::SourceColors { .. } if !compare_ui_colors => initial,
                CoverageOp::SourceColors {
                    size,
                    before,
                    after,
                } => {
                    let at = (p[1] * size[0] + p[0]) as usize;
                    let actual = ColorBounds {
                        low: before[at],
                        high: after[at],
                    };
                    Sample {
                        actual: Some(actual),
                        painted: actual.has_signal(),
                        ..initial
                    }
                }
                op => {
                    let mut s = self.sample(i, p, cache, compare_ui_colors);
                    match op {
                        CoverageOp::PresentedDifference { size, visible } => {
                            s.verified = Some(visible[(p[1] * size[0] + p[0]) as usize]);
                        }
                        CoverageOp::Overwrite { origin, end }
                            if (0..2).all(|n| (origin[n]..end[n]).contains(&p[n])) =>
                        {
                            s.owns = false;
                            s.actual = None;
                            s.painted = false;
                        }
                        CoverageOp::FragmentAlpha { size, alpha }
                            if alpha[(p[1] * size[0] + p[0]) as usize] == 255 =>
                        {
                            s.owns = false;
                            s.actual = None;
                            s.painted = false;
                        }
                        CoverageOp::Blend {
                            colors,
                            mode,
                            attachment,
                        } => {
                            if let Some(src) = colors.at(p) {
                                s.bounds = s.bounds.transfer(src, *mode, *attachment);
                                s.actual = s.actual.map(|a| a.transfer(src, *mode, *attachment));
                            }
                        }
                        _ => (),
                    }
                    s
                }
            }
        };
        cache.insert((stop, p), value);
        value
    }

    pub fn source_point(&self, point: [f32; 2], viewport: [f32; 2]) -> Option<[f32; 2]> {
        self.map_point(point, viewport, true, false, None)
    }

    /// A transparent interaction region has no color to compare with its backdrop.
    /// Check whether the submitted graph still transmits that region, then ask the
    /// submitted layout which target owns the resulting source coordinate.
    pub fn source_point_for_hit(
        &self,
        point: [f32; 2],
        viewport: [f32; 2],
        is_input_region: impl FnOnce([f32; 2]) -> bool,
    ) -> Option<[f32; 2]> {
        let exact = self.source_point(point, viewport);
        if self.operations.is_empty()
            || (exact.is_some()
                && !self
                    .operations
                    .iter()
                    .any(|op| matches!(op, CoverageOp::Blit { .. })))
            || !self
                .operations
                .iter()
                .any(|op| matches!(op, CoverageOp::SourceColors { .. }))
        {
            return exact;
        }
        // A filtered copy may have passed the optical comparison through a weaker
        // neighbouring texel while its dominant source belongs to a transparent target.
        self.map_point(point, viewport, false, false, None)
            .filter(|p| is_input_region(*p))
            .or(exact)
    }

    fn map_point(
        &self,
        point: [f32; 2],
        viewport: [f32; 2],
        compare_ui_colors: bool,
        verified_target: bool,
        eligible: Option<&dyn Fn([f32; 2]) -> bool>,
    ) -> Option<[f32; 2]> {
        if self.operations.is_empty() {
            return eligible.is_none_or(|f| f(point)).then_some(point);
        }
        if (0..2).any(|i| self.size[i] == 0 || !(0.0..viewport[i]).contains(&point[i])) {
            return None;
        }
        let pixel = std::array::from_fn(|i| {
            ((point[i] as f64 * self.size[i] as f64 / viewport[i] as f64).floor() as u32)
                .min(self.size[i] - 1)
        });
        let mut cache = HashMap::new();
        let final_sample = self.sample(self.operations.len(), pixel, &mut cache, compare_ui_colors);
        if !final_sample.owns || (!verified_target && !final_sample.survives()) {
            return None;
        }
        let mut samples = BTreeMap::from([(pixel, 1.0f64)]);
        let mut original = self.size;
        let mut scaled = false;
        for (i, op) in self.operations.iter().enumerate().rev() {
            match op {
                CoverageOp::Blit {
                    source,
                    destination,
                } => {
                    let mut sources = BTreeMap::new();
                    for (p, weight) in samples {
                        for (coord, w) in taps(p, *source, *destination) {
                            let v = self.sample(i, coord, &mut cache, compare_ui_colors);
                            if w > 0.0
                                && (if verified_target
                                    || (final_sample.verified == Some(true) && v.painted)
                                {
                                    v.owns
                                } else {
                                    v.survives()
                                })
                            {
                                *sources.entry(coord).or_default() += w * weight;
                            }
                        }
                    }
                    samples = sources;
                    original = *source;
                    scaled = true;
                }
                CoverageOp::FragmentAlpha { size, alpha } => samples.retain(|p, w| {
                    *w *= (255 - alpha[(p[1] * size[0] + p[0]) as usize]) as f64 / 255.0;
                    *w > 0.0
                }),
                CoverageOp::Blend { colors, mode, .. } => samples.retain(|p, w| {
                    if let Some(src) = colors.at(*p) {
                        *w *= match mode {
                            ColorBlend::Opaque => 0.0,
                            ColorBlend::Straight | ColorBlend::Premultiplied => {
                                (1.0 - src[3]).clamp(0.0, 1.0) as f64
                            }
                            _ => 1.0,
                        };
                    }
                    *w > 0.0
                }),
                CoverageOp::Overwrite { origin, end } => {
                    samples.retain(|p, _| !(0..2).all(|n| (origin[n]..end[n]).contains(&p[n])))
                }
                CoverageOp::PresentedDifference { .. }
                | CoverageOp::SourceColors { .. }
                | CoverageOp::TargetDifference { .. } => (),
            }
        }
        if samples.is_empty() {
            return None;
        }
        if !scaled {
            return eligible.is_none_or(|f| f(point)).then_some(point);
        }
        let logical = |p: [u32; 2]| {
            std::array::from_fn(|i| (p[i] as f32 + 0.5) * viewport[i] / original[i] as f32)
        };
        let (p, _) = samples
            .into_iter()
            .filter(|(p, _)| eligible.is_none_or(|f| f(logical(*p))))
            .max_by(|(a, wa), (b, wb)| {
                wa.total_cmp(wb)
                    .then_with(|| (b[1], b[0]).cmp(&(a[1], a[0])))
            })?;
        Some(logical(p))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn painted_target_uses_its_own_presented_difference_over_decorations() {
        let size = [2, 1];
        let coverage = PointerCoverage {
            size,
            operations: vec![
                CoverageOp::PresentedDifference {
                    size,
                    visible: vec![true, false].into(),
                },
                CoverageOp::TargetDifference {
                    id: "receiver".into(),
                    size,
                    visible: vec![false, true].into(),
                },
            ],
        };
        let target = |_| Some(("receiver", false));
        assert_eq!(
            coverage.target_source_point([0.25, 0.5], [2.0, 1.0], target),
            None
        );
        assert_eq!(
            coverage.target_source_point([1.25, 0.5], [2.0, 1.0], target),
            Some([1.25, 0.5])
        );
    }

    #[test]
    fn filtered_pointer_selects_a_contributing_target_among_source_taps() {
        let coverage = PointerCoverage {
            size: [1, 1],
            operations: vec![
                CoverageOp::Blit {
                    source: [2, 1],
                    destination: [1, 1],
                },
                CoverageOp::TargetDifference {
                    id: "left".into(),
                    size: [1, 1],
                    visible: vec![false].into(),
                },
                CoverageOp::TargetDifference {
                    id: "right".into(),
                    size: [1, 1],
                    visible: vec![true].into(),
                },
            ],
        };
        assert_eq!(
            coverage.target_source_point([1.0, 0.5], [2.0, 1.0], |p| Some((
                if p[0] < 1.0 { "left" } else { "right" },
                false
            ))),
            Some([1.5, 0.5])
        );
    }

    #[test]
    fn linear_copy_from_one_pixel_targets_only_its_original_sample() {
        let mut map = PointerCoverage {
            size: [640, 360],
            operations: vec![
                CoverageOp::Blit {
                    source: [640, 360],
                    destination: [1, 1],
                },
                CoverageOp::Blit {
                    source: [1, 1],
                    destination: [640, 360],
                },
            ],
        };
        let viewport = [320.0, 180.0];
        let center = map.source_point([32.0, 20.0], viewport).unwrap();
        assert_eq!(center, map.source_point([300.0, 160.0], viewport).unwrap());
        assert!((center[0] - 160.0).abs() < 0.5 && (center[1] - 90.0).abs() < 0.5);
        map.operations.insert(
            0,
            CoverageOp::Overwrite {
                origin: [310, 170],
                end: [330, 190],
            },
        );
        assert_eq!(None, map.source_point([32.0, 20.0], viewport));
    }

    #[test]
    fn cover_uses_half_open_physical_pixel_coordinates() {
        let map = PointerCoverage {
            size: [8, 6],
            operations: vec![
                CoverageOp::Overwrite {
                    origin: [2, 2],
                    end: [4, 4],
                },
                CoverageOp::FragmentAlpha {
                    size: [8, 6],
                    alpha: {
                        let mut a = vec![0; 48];
                        a[5] = 255;
                        a[6] = 254;
                        a.into()
                    },
                },
            ],
        };
        let viewport = [4.0, 3.0];
        assert!(map.source_point([1.0, 1.0], viewport).is_none());
        assert_eq!(map.source_point([2.0, 1.0], viewport), Some([2.0, 1.0]));
        assert!(map.source_point([2.5, 0.0], viewport).is_none());
        assert_eq!(map.source_point([3.0, 0.0], viewport), Some([3.0, 0.0]));
    }

    #[test]
    fn stored_color_decides_clicks_after_each_blend() {
        let gray = |alpha| CoverageOp::Blend {
            colors: FragmentColors::Constant([0.36, 0.36, 0.36, alpha]),
            mode: ColorBlend::Straight,
            attachment: ColorAttachment::Unorm8,
        };
        let mut map = PointerCoverage {
            size: [1, 1],
            operations: vec![gray(0.94); 4],
        };
        assert!(map.source_point([0.4, 0.5], [1.0, 1.0]).is_none());
        map.operations = vec![gray(0.982)];
        assert!(map.source_point([0.4, 0.5], [1.0, 1.0]).is_some());
        map.operations = vec![CoverageOp::Blend {
            colors: FragmentColors::Constant([1.0; 4]),
            mode: ColorBlend::Add,
            attachment: ColorAttachment::Unorm8,
        }];
        assert!(map.source_point([0.4, 0.5], [1.0, 1.0]).is_none());
    }

    #[test]
    fn a_representable_blend_factor_keeps_the_structural_one_code_range() {
        for (alpha, survives) in [(0.996, true), (0.997, true), (0.9996, false)] {
            let color = [0.36, 0.36, 0.36, alpha];
            assert_eq!(
                ColorBounds::UNORM
                    .transfer(color, ColorBlend::Straight, ColorAttachment::Unorm8)
                    .has_signal(),
                survives
            );
        }
    }

    #[test]
    fn exact_pair_keeps_an_intentional_transparent_hit_but_not_a_lost_visible_difference() {
        let mut map = PointerCoverage {
            size: [2, 1],
            operations: vec![
                CoverageOp::SourceColors {
                    size: [2, 1],
                    before: vec![[0.0; 3]; 2].into(),
                    after: vec![[0.0; 3], [0.1; 3]].into(),
                },
                CoverageOp::Blend {
                    colors: FragmentColors::Constant([0.4, 0.4, 0.4, 0.99]),
                    mode: ColorBlend::Straight,
                    attachment: ColorAttachment::Unorm8,
                },
            ],
        };
        assert!(map.source_point([0.5, 0.5], [2.0, 1.0]).is_some());
        assert!(map.source_point([1.5, 0.5], [2.0, 1.0]).is_none());
        map.operations.push(CoverageOp::Overwrite {
            origin: [0, 0],
            end: [1, 1],
        });
        assert!(map.source_point([0.5, 0.5], [2.0, 1.0]).is_none());
    }

    #[test]
    fn filtered_copy_preserves_the_dominant_transparent_target_next_to_visible_paint() {
        let coverage = PointerCoverage {
            size: [4, 1],
            operations: vec![
                CoverageOp::SourceColors {
                    size: [2, 1],
                    before: vec![[0.0; 3]; 2].into(),
                    after: vec![[0.25; 3], [1.0; 3]].into(),
                },
                CoverageOp::PresentedDifference {
                    size: [2, 1],
                    visible: vec![false, true].into(),
                },
                CoverageOp::Blit {
                    source: [2, 1],
                    destination: [4, 1],
                },
            ],
        };
        let point = [1.5, 0.5];
        assert_eq!(coverage.source_point(point, [4.0, 1.0]), Some([3.0, 0.5]));
        assert_eq!(
            coverage.source_point_for_hit(point, [4.0, 1.0], |a| a[0] < 2.0),
            Some([1.0, 0.5])
        );
    }
}
