//! WebGPU backend for the existing Universal UI packet. Never shape or lay out text here.
mod backend;
#[cfg(feature = "runtime")]
pub mod canvas;

pub use backend::{Stats, UniversalRenderer};
#[cfg(feature = "runtime")]
use rh_ui::UniversalUiRuntime;
pub use rh_ui_frame::{Draw, Frame, WGSL};

#[cfg(feature = "runtime")]
/// Keep one renderer per output. On Err the host can use the native backend for the whole frame.
pub fn render_runtime(
    renderer: &mut UniversalRenderer,
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    encoder: &mut wgpu::CommandEncoder,
    target: &wgpu::TextureView,
    runtime: &UniversalUiRuntime,
    load: wgpu::LoadOp<wgpu::Color>,
) -> Result<Stats, String> {
    let mut commands = Vec::new();
    let frame = rh_ui::screen::screen_frame(runtime, &mut commands)?;
    renderer.render(device, queue, encoder, target, &frame, load)
}

#[cfg(all(test, feature = "runtime"))]
mod tests;
