//! Fixed-function RGB transfer at an attachment sample. Endpoints propagate independently
//! through component-wise Vulkan blends. If both map to the same stored value, no underlying
//! color can affect that channel. All arithmetic is in linear-light space.
use std::sync::Arc;

#[derive(Clone, Copy, Debug)]
pub enum ColorAttachment {
    Unorm8,
    Srgb8,
    Float,
}

impl ColorAttachment {
    fn store(self, value: f32) -> f32 {
        let quantize = |v: f32| (255.0 * v.clamp(0.0, 1.0)).round_ties_even() / 255.0;
        match self {
            Self::Unorm8 => quantize(value),
            Self::Srgb8 => {
                let v = value.clamp(0.0, 1.0);
                let srgb = if v <= 0.0031308 {
                    12.92 * v
                } else {
                    1.055 * v.powf(1.0 / 2.4) - 0.055
                };
                let q = quantize(srgb);
                if q <= 0.04045 {
                    q / 12.92
                } else {
                    ((q + 0.055) / 1.055).powf(2.4)
                }
            }
            Self::Float => value,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ColorBlend {
    Opaque,
    Straight,
    Premultiplied,
    Add,
    Multiply,
}

#[derive(Clone, Debug)]
pub enum FragmentColors {
    Constant([f32; 4]),
    Image {
        size: [u32; 2],
        rgba: Arc<[[f32; 4]]>,
    },
}

impl FragmentColors {
    pub(super) fn at(&self, pixel: [u32; 2]) -> Option<[f32; 4]> {
        match self {
            Self::Constant(c) => Some(*c),
            Self::Image { size, rgba } => {
                if pixel[0] >= size[0] || pixel[1] >= size[1] {
                    return None;
                }
                let c = rgba[(pixel[1] * size[0] + pixel[0]) as usize];
                // A NaN clear in auxiliary R32G32B32A32 distinguishes shader discard
                // from a surviving fragment with alpha zero.
                c[3].is_finite().then_some(c)
            }
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct ColorBounds {
    pub low: [f32; 3],
    pub high: [f32; 3],
}
impl ColorBounds {
    pub const UNORM: Self = Self {
        low: [0.0; 3],
        high: [1.0; 3],
    };
    pub fn has_signal(&self) -> bool {
        self.low != self.high
    }

    pub fn transfer(self, src: [f32; 4], mode: ColorBlend, attachment: ColorAttachment) -> Self {
        let fixed = !matches!(attachment, ColorAttachment::Float);
        let normalize = |v: f32| if fixed { v.clamp(0.0, 1.0) } else { v };
        // The normalized attachment representation includes its source color and alpha.
        // Quantizing only the final result can erase a representable one-code contribution.
        let alpha = if fixed {
            ColorAttachment::Unorm8.store(src[3])
        } else {
            src[3]
        };
        let blend = |dst: [f32; 3]| {
            std::array::from_fn(|i| {
                let c = if matches!(attachment, ColorAttachment::Unorm8) {
                    attachment.store(src[i])
                } else {
                    normalize(src[i])
                };
                attachment.store(match mode {
                    ColorBlend::Opaque => c,
                    ColorBlend::Straight => c * alpha + dst[i] * (1.0 - alpha),
                    ColorBlend::Premultiplied => c + dst[i] * (1.0 - alpha),
                    ColorBlend::Add => c + dst[i],
                    ColorBlend::Multiply => c * dst[i],
                })
            })
        };
        Self {
            low: blend(self.low),
            high: blend(self.high),
        }
    }
}
