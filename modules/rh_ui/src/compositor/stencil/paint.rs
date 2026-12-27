use super::{Coverage, Span};
use half::f16;
use std::collections::BTreeMap;

type Run = (i32, i32, f32);
type Rows = BTreeMap<i32, Vec<Run>>;

pub(super) enum FragmentAlpha {
    Uniform(f32),
    Varying(Rows),
}

pub(super) struct Fragments {
    pub area: Coverage,
    pub alpha: FragmentAlpha,
}

impl Fragments {
    pub fn uniform(area: Coverage, alpha: f32) -> Self {
        Self {
            area,
            alpha: FragmentAlpha::Uniform(alpha),
        }
    }
}

#[derive(Default)]
pub(in crate::compositor) struct RetainerPaint {
    rows: Rows,
    dpi: f32,
}

pub(super) fn append(row: &mut Vec<Run>, left: i32, right: i32, alpha: f32) {
    if left >= right || alpha <= 0.0 {
        return;
    }
    if let Some(last) = row.last_mut()
        && last.1 == left
        && last.2 == alpha
    {
        last.1 = right;
    } else {
        row.push((left, right, alpha));
    }
}

fn get_at(row: &[Run], i: &mut usize, x: i32) -> f32 {
    while row.get(*i).is_some_and(|r| r.1 <= x) {
        *i += 1;
    }
    row.get(*i).filter(|r| r.0 <= x).map_or(0.0, |r| r.2)
}

impl RetainerPaint {
    pub(super) fn paint(&mut self, fragments: &Fragments) {
        self.dpi = fragments.area.dpi;
        for (&y, segments) in &fragments.area.rows {
            let mut source = Vec::new();
            match &fragments.alpha {
                FragmentAlpha::Uniform(a) => {
                    for &(left, right) in segments {
                        append(&mut source, left, right, *a);
                    }
                }
                FragmentAlpha::Varying(rows) => {
                    let Some(row) = rows.get(&y) else {
                        continue;
                    };
                    for &(left, right) in segments {
                        for &(a, b, v) in &row[row.partition_point(|&(_, b, _)| b <= left)..] {
                            if a >= right {
                                break;
                            }
                            append(&mut source, a.max(left), b.min(right), v);
                        }
                    }
                }
            }
            if source.is_empty() {
                continue;
            }
            let dst = self.rows.entry(y).or_default();
            let mut edges: Vec<_> = source
                .iter()
                .chain(dst.iter())
                .flat_map(|&(l, r, _)| [l, r])
                .collect();
            edges.sort_unstable();
            edges.dedup();
            let (mut si, mut di) = (0, 0);
            let mut out = Vec::new();
            for interval in edges.windows(2) {
                let (a, b) = (interval[0], interval[1]);
                let src = get_at(&source, &mut si, a);
                let previous = get_at(dst, &mut di, a);
                let blended = f16::from_f32(src + previous * (1.0 - src)).to_f32();
                append(&mut out, a, b, blended);
            }
            *dst = out;
        }
    }

    pub(super) fn composite(mut self, opacity: f32) -> Fragments {
        let mut area = Coverage {
            dpi: self.dpi,
            ..Coverage::default()
        };
        for (&y, row) in &mut self.rows {
            let mut spans: Vec<Span> = Vec::new();
            row.retain_mut(|(l, r, a)| {
                *a *= opacity;
                if *a <= 0.002 {
                    return false;
                }
                if let Some(last) = spans.last_mut()
                    && last.1 == *l
                {
                    last.1 = *r;
                } else {
                    spans.push((*l, *r));
                }
                true
            });
            if !spans.is_empty() {
                area.rows.insert(y, spans);
            }
        }
        Fragments {
            area,
            alpha: FragmentAlpha::Varying(self.rows),
        }
    }
}
