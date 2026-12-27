use super::*;
use wgpu as w;
const WIDTH: u32 = 640;
const HEIGHT: u32 = 240;
fn capture(
    renderer: &mut UniversalRenderer,
    d: &w::Device,
    q: &w::Queue,
    ui: &UniversalUiRuntime,
) -> (Vec<u8>, Stats) {
    let size = w::Extent3d {
        width: WIDTH,
        height: HEIGHT,
        depth_or_array_layers: 1,
    };
    let tex = d.create_texture(&w::TextureDescriptor {
        label: Some("UI audit"),
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: w::TextureDimension::D2,
        format: w::TextureFormat::Rgba8Unorm,
        usage: w::TextureUsages::RENDER_ATTACHMENT | w::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let view = tex.create_view(&Default::default());
    let buf = d.create_buffer(&w::BufferDescriptor {
        label: None,
        size: (WIDTH * HEIGHT * 4) as u64,
        usage: w::BufferUsages::COPY_DST | w::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut enc = d.create_command_encoder(&Default::default());
    let stats = render_runtime(
        renderer,
        d,
        q,
        &mut enc,
        &view,
        ui,
        w::LoadOp::Clear(w::Color::BLACK),
    )
    .unwrap();
    enc.copy_texture_to_buffer(
        tex.as_image_copy(),
        w::TexelCopyBufferInfo {
            buffer: &buf,
            layout: w::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(4 * WIDTH),
                rows_per_image: Some(HEIGHT),
            },
        },
        size,
    );
    let sub = q.submit([enc.finish()]);
    let (tx, rx) = std::sync::mpsc::channel();
    buf.slice(..)
        .map_async(w::MapMode::Read, move |v| tx.send(v).unwrap());
    d.poll(w::PollType::Wait {
        submission_index: Some(sub),
        timeout: Some(std::time::Duration::from_secs(30)),
    })
    .unwrap();
    rx.recv_timeout(std::time::Duration::from_secs(5))
        .unwrap()
        .unwrap();
    let pixels = buf.slice(..).get_mapped_range().unwrap().to_vec();
    buf.unmap();
    (pixels, stats)
}

#[test]
#[ignore = "requires a Vulkan device and system fonts"]
fn draw_and_reuse_atlas() {
    let mut ui = UniversalUiRuntime::new(WIDTH as f32, HEIGHT as f32);
    ui.set_prefer_gpu_vector(true);
    ui.hot_reload_rhss(
        r#"
 .root { width: 100%; height: 100%; background: #1E1F22; padding: 16px; gap: 10px; }
 .dark { font-size: 14px; color: #E6E8EC; }
 .box { width: 420px; height: 56px; background: #FFFFFF; padding: 10px; border-radius: 6px; }
 .light { font-size: 14px; color: #181A1F; }
 "#,
    );
    ui.view_model
        .set_string("Vm.Sample", "黄金现货  XAUUSD   2658.72");
    ui.hot_reload_rhui(
        r#"<Panel class="root">
       <Text id="quote" class="dark">{{Vm.Sample}}</Text>
       <Panel class="box"><Text class="light">中金黄金  600489   17.60</Text></Panel>
 </Panel>"#,
    )
    .unwrap();
    let instance = w::Instance::new(w::InstanceDescriptor {
        backends: w::Backends::VULKAN,
        ..w::InstanceDescriptor::new_without_display_handle()
    });
    let adapter = pollster::block_on(instance.request_adapter(&Default::default())).unwrap();
    let (d, q) =
        pollster::block_on(adapter.request_device(&w::DeviceDescriptor::default())).unwrap();
    let mut renderer = UniversalRenderer::new(&d, w::TextureFormat::Rgba8Unorm).unwrap();
    for i in 0..2 {
        if i == 1 {
            ui.view_model
                .set_string("Vm.Sample", "白银现货  XAGUSD   32.88");
        }
        ui.build_frame(0.016);
        assert!(ui.last_packet().vector_glyphs.len() > 20);
        let (px, a) = capture(&mut renderer, &d, &q, &ui);
        assert!(a.atlas_bytes > 0);

        let (copy, b) = capture(&mut renderer, &d, &q, &ui);
        assert_eq!(b.atlas_bytes, 0);
        assert_eq!(px, copy);
        // Verify text ink against both background colors, not just a non-empty texture.
        for (y0, y1, light) in [(16, 34, true), (57, 76, false)] {
            let ink = (y0..y1)
                .flat_map(|y| (32..220).map(move |x| (y * WIDTH as usize + x) * 4))
                .filter(|&p| {
                    if light {
                        px[p] > 130 && px[p + 1] > 130
                    } else {
                        px[p] < 180 && px[p + 1] < 180
                    }
                })
                .count();
            assert!(ink > 55, "row {y0} has only {ink} ink pixels");
        }
    }
}
