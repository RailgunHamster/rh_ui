use super::{UiStencilOp, UiStencilState};
use crate::style::UiStencilMutation;

/// Tests in the current attachment. An offscreen Retainer starts with its own cleared stencil.
#[derive(Clone, Copy, Default)]
pub(in super::super) enum Scope {
    #[default]
    Any,
    Test(UiStencilOp, u8),
    Intersection([u64; 4]),
}

fn is_test(op: UiStencilOp) -> bool {
    matches!(
        op,
        UiStencilOp::TestEq | UiStencilOp::TestNeq | UiStencilOp::TestGe | UiStencilOp::TestLe
    )
}

pub(super) fn accepts(op: UiStencilOp, reference: u8, value: u8) -> bool {
    match op {
        UiStencilOp::TestEq => value == reference,
        UiStencilOp::TestNeq => value != reference,
        UiStencilOp::TestGe => value >= reference,
        UiStencilOp::TestLe => value <= reference,
        _ => true,
    }
}

impl Scope {
    pub(super) fn accepts(self, value: u8) -> bool {
        match self {
            Self::Any => true,
            Self::Test(op, r) => accepts(op, r, value),
            Self::Intersection(words) => words[value as usize / 64] & (1 << (value % 64)) != 0,
        }
    }

    pub(in super::super) fn including(self, state: UiStencilState) -> Self {
        if !is_test(state.op) {
            return self;
        }
        match self {
            Self::Any => Self::Test(state.op, state.ref_val),
            Self::Test(op, r) if op == state.op && r == state.ref_val => self,
            _ => {
                let mut words = [0; 4];
                for v in 0..=u8::MAX {
                    if self.accepts(v) && accepts(state.op, state.ref_val, v) {
                        words[v as usize / 64] |= 1 << (v % 64);
                    }
                }
                Self::Intersection(words)
            }
        }
    }

    pub(in super::super) fn draw_state(
        self,
        local: UiStencilState,
        programs: &mut Vec<Vec<UiStencilState>>,
    ) -> UiStencilState {
        use UiStencilOp::*;
        if matches!(self, Self::Any) {
            return local;
        }
        let allowed = self.including(local);
        let mut steps = Vec::new();
        let mut add = |op, ref_val| {
            steps.push(UiStencilState {
                op,
                ref_val,
                color_write: local.color_write,
            })
        };
        match local.op {
            Write | Inc | Dec => {
                // Each covered pixel is mutated once. Process the replacement value first,
                // increments in descending order and decrements in ascending order.
                let mut step = |v: u8| {
                    if !allowed.accepts(v) {
                        return;
                    }
                    let change = match local.op {
                        Write => UiStencilMutation::Invert(v ^ local.ref_val),
                        Inc => UiStencilMutation::Increment,
                        _ => UiStencilMutation::Decrement,
                    };
                    add(MaskedEqual { mask: 255, change }, v);
                };
                if local.op == Write {
                    step(local.ref_val);
                }
                for n in 0..=u8::MAX {
                    let v = if local.op == Inc { 255 - n } else { n };
                    if local.op != Write || v != local.ref_val {
                        step(v);
                    }
                }
            }
            _ => {
                if let Self::Test(op, r) = allowed {
                    return UiStencilState {
                        op,
                        ref_val: r,
                        ..local
                    };
                }
                // Represent each interval with disjoint aligned power-of-two masks. No
                // accepted value is blended twice, and the normal single test costs one draw.
                let mut v = 0usize;
                while v < 256 {
                    if !allowed.accepts(v as u8) {
                        v += 1;
                        continue;
                    }
                    let mut width = 1;
                    while v % (width * 2) == 0
                        && v + width * 2 <= 256
                        && (v + width..v + width * 2).all(|n| allowed.accepts(n as u8))
                    {
                        width *= 2;
                    }
                    if width == 1 {
                        add(TestEq, v as u8);
                    } else if width == 256 {
                        add(None, 0);
                    } else {
                        add(
                            MaskedEqual {
                                mask: !(width as u8 - 1),
                                change: UiStencilMutation::Keep,
                            },
                            v as u8,
                        );
                    }
                    v += width;
                }
            }
        }
        if steps.len() == 1 {
            return steps[0];
        }
        let index = programs
            .iter()
            .position(|p| p == &steps)
            .unwrap_or_else(|| {
                programs.push(steps);
                programs.len() - 1
            });
        UiStencilState {
            op: Program(index as u32),
            ..local
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    fn state(op: UiStencilOp, reference: u8) -> UiStencilState {
        UiStencilState {
            op,
            ref_val: reference,
            color_write: true,
        }
    }

    // Apply the same compare/write masks the GPU receives, independently of Scope::accepts.
    fn simulate(steps: &[UiStencilState], initial: u8) -> (usize, u8) {
        use UiStencilMutation::*;
        use UiStencilOp::*;
        let mut draws = 0;
        let mut byte = initial;
        for step in steps {
            let change = match step.op {
                None => Keep,
                TestEq if byte == step.ref_val => Keep,
                MaskedEqual { mask, change } if (byte & mask) == (step.ref_val & mask) => change,
                _ => continue,
            };
            draws += 1;
            byte = match change {
                Keep => byte,
                Invert(bits) => byte ^ bits,
                Increment => byte.saturating_add(1),
                Decrement => byte.saturating_sub(1),
            };
        }
        (draws, byte)
    }

    #[test]
    fn nested_tests_and_writers_touch_each_allowed_value_once() {
        use UiStencilOp::*;
        let scope = Scope::Any
            .including(state(TestGe, 2))
            .including(state(TestLe, 248))
            .including(state(TestNeq, 8));
        for op in [None, Write, Inc, Dec] {
            let mut programs = Vec::new();
            let resolved = scope.draw_state(state(op, 4), &mut programs);
            let Program(index) = resolved.op else {
                panic!("compound scope expected")
            };
            for initial in 0..=255 {
                let accepted = (2..=248).contains(&initial) && initial != 8;
                let expected = if accepted {
                    match op {
                        Write => 4,
                        Inc => initial + 1,
                        Dec => initial - 1,
                        _ => initial,
                    }
                } else {
                    initial
                };
                assert_eq!(
                    simulate(&programs[index as usize], initial),
                    (usize::from(accepted), expected)
                );
            }
        }
    }
}
