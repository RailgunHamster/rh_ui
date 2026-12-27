use rh_ui_frame::{Draw, Frame, GLYPH_SIZE, PANEL_SIZE, WGSL};
use std::ops::Range;
use wgpu as w;

#[derive(Default, Debug, Copy, Clone)]
pub struct Stats {
    pub draws: u32,
    pub atlas_bytes: usize,
    pub instance_bytes: usize,
}

struct Buffer {
    gpu: w::Buffer,
}
impl Buffer {
    fn new(d: &w::Device, size: u64) -> Self {
        Self {
            gpu: d.create_buffer(&w::BufferDescriptor {
                label: Some("Universal UI stream"),
                size,
                usage: w::BufferUsages::STORAGE | w::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
        }
    }
    fn upload(&mut self, d: &w::Device, q: &w::Queue, data: &[u8], skip: usize) -> usize {
        let mut offset = skip;
        if self.gpu.size() < data.len() as u64 {
            let size = (data.len() as u64)
                .next_power_of_two()
                .min(d.limits().max_storage_buffer_binding_size as u64)
                .min(d.limits().max_buffer_size);
            *self = Self::new(d, size);
            offset = 0;
        }
        if offset < data.len() {
            q.write_buffer(&self.gpu, offset as u64, &data[offset..]);
        }
        data.len() - offset
    }
}

struct Prepared {
    panels: w::BindGroup,
    glyphs: w::BindGroup,
    draws: Vec<Draw>,
}
pub struct UniversalRenderer {
    prepared: Option<Prepared>,
    glyph_pipeline: w::RenderPipeline,
    panel_pipeline: w::RenderPipeline,
    view: w::Buffer,
    glyphs: Buffer,
    panels: Buffer,
    atlas: Buffer,
    atlas_state: Option<(u64, usize)>,
}
impl UniversalRenderer {
    /// Target is a non-sRGB attachment in perceptual space, like the native UI intermediate.
    /// GL-only devices should stay on the bitmap path.
    pub fn new(d: &w::Device, format: w::TextureFormat) -> Result<Self, String> {
        if d.limits().max_storage_buffers_per_shader_stage < 2 {
            return Err("vector UI needs two read-only storage buffers per shader stage".into());
        }
        if !matches!(
            format,
            w::TextureFormat::Rgba8Unorm
                | w::TextureFormat::Bgra8Unorm
                | w::TextureFormat::Rgba16Float
        ) {
            return Err("requires a non-sRGB RGBA8/BGRA8 or RGBA16F canvas".into());
        }
        let shader = d.create_shader_module(w::ShaderModuleDescriptor {
            label: Some("Universal UI"),
            source: w::ShaderSource::Wgsl(WGSL.into()),
        });
        let pipe = |vs, fs| {
            d.create_render_pipeline(&w::RenderPipelineDescriptor {
                label: Some("Universal UI"),
                layout: None,
                vertex: w::VertexState {
                    module: &shader,
                    entry_point: Some(vs),
                    buffers: &[],
                    compilation_options: Default::default(),
                },
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                fragment: Some(w::FragmentState {
                    module: &shader,
                    entry_point: Some(fs),
                    compilation_options: Default::default(),
                    targets: &[Some(w::ColorTargetState {
                        format,
                        blend: Some(w::BlendState::ALPHA_BLENDING),
                        write_mask: w::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        Ok(Self {
            prepared: None,
            glyph_pipeline: pipe("glyph_vertex", "glyph_fragment"),
            panel_pipeline: pipe("panel_vertex", "panel_fragment"),
            view: d.create_buffer(&w::BufferDescriptor {
                label: Some("UI logical viewport"),
                size: 16,
                usage: w::BufferUsages::UNIFORM | w::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            glyphs: Buffer::new(d, GLYPH_SIZE as u64),
            panels: Buffer::new(d, PANEL_SIZE as u64),
            atlas: Buffer::new(d, 4096),
            atlas_state: None,
        })
    }
    /// Upload once for a frame, then paint disjoint command ranges among other host draws.
    /// Submit all ranges before preparing another frame. An error invalidates the previous frame.
    pub fn prepare(
        &mut self,
        d: &w::Device,
        q: &w::Queue,
        frame: &Frame<'_>,
    ) -> Result<Stats, String> {
        self.prepared = None;
        frame.validate()?;
        let limit = u64::from(d.limits().max_storage_buffer_binding_size)
            .min(d.limits().max_buffer_size) as usize;
        let curves = bytemuck::cast_slice(frame.curves);
        if frame.panels.len().max(frame.glyphs.len()).max(curves.len()) > limit {
            return Err("UI packet exceeds device binding limit".into());
        }
        let mut stats = Stats::default();
        let [w, h] = frame.logical_size;
        q.write_buffer(&self.view, 0, bytemuck::cast_slice(&[w, h, 0., 0.]));
        let skip = self
            .atlas_state
            .filter(|&(id, n)| id == frame.generation && n <= curves.len())
            .map_or(0, |(_, n)| n);
        stats.atlas_bytes = self.atlas.upload(d, q, curves, skip);
        self.atlas_state = Some((frame.generation, curves.len()));
        stats.instance_bytes =
            self.glyphs.upload(d, q, frame.glyphs, 0) + self.panels.upload(d, q, frame.panels, 0);
        let group = |p: &w::RenderPipeline, entries: &[w::BindGroupEntry<'_>]| {
            d.create_bind_group(&w::BindGroupDescriptor {
                label: Some("Universal UI"),
                layout: &p.get_bind_group_layout(0),
                entries,
            })
        };
        let glyph_group = group(
            &self.glyph_pipeline,
            &[
                w::BindGroupEntry {
                    binding: 0,
                    resource: self.view.as_entire_binding(),
                },
                w::BindGroupEntry {
                    binding: 1,
                    resource: self.glyphs.gpu.as_entire_binding(),
                },
                w::BindGroupEntry {
                    binding: 2,
                    resource: self.atlas.gpu.as_entire_binding(),
                },
            ],
        );
        let panel_group = group(
            &self.panel_pipeline,
            &[
                w::BindGroupEntry {
                    binding: 0,
                    resource: self.view.as_entire_binding(),
                },
                w::BindGroupEntry {
                    binding: 3,
                    resource: self.panels.gpu.as_entire_binding(),
                },
            ],
        );

        self.prepared = Some(Prepared {
            glyphs: glyph_group,
            panels: panel_group,
            draws: frame.commands.to_vec(),
        });
        Ok(stats)
    }
    /// The caller sets a viewport matching the logical frame and an optional additional scissor.
    pub fn paint(
        &self,
        pass: &mut w::RenderPass<'_>,
        commands: Range<usize>,
    ) -> Result<u32, String> {
        let current = self
            .prepared
            .as_ref()
            .ok_or("Universal UI frame has not been prepared")?;
        let mut count = 0;
        for cmd in current
            .draws
            .get(commands)
            .ok_or("invalid Universal UI command range")?
        {
            let (pipeline, bind, range) = match cmd {
                Draw::Glyphs(r) => (&self.glyph_pipeline, &current.glyphs, r),
                Draw::Panels(r) => (&self.panel_pipeline, &current.panels, r),
            };
            if range.is_empty() {
                continue;
            }
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, bind, &[]);
            pass.draw(0..6, range.clone());
            count += 1;
        }
        Ok(count)
    }
    /// Submit the encoded commands before using this renderer for another frame.
    pub fn render(
        &mut self,
        d: &w::Device,
        q: &w::Queue,
        encoder: &mut w::CommandEncoder,
        view: &w::TextureView,
        frame: &Frame<'_>,
        load: w::LoadOp<w::Color>,
    ) -> Result<Stats, String> {
        let mut stats = self.prepare(d, q, frame)?;
        let mut pass = encoder.begin_render_pass(&w::RenderPassDescriptor {
            label: Some("Universal UI"),
            color_attachments: &[Some(w::RenderPassColorAttachment {
                depth_slice: None,
                view,
                resolve_target: None,
                ops: w::Operations {
                    load,
                    store: w::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        stats.draws = self.paint(&mut pass, 0..frame.commands.len())?;
        Ok(stats)
    }
}
