//! Vulkan 1.x screen pass. The host owns synchronization, render pass and buffer allocation.
//! Use one set per in-flight frame. Set 0 contains a 16-byte view uniform (width,
//! height, 0, 0), glyph instances, curve atlas and panel instances at bindings 0..3.
#![cfg(not(target_family = "wasm"))]
use ash::{Device, vk};
use rh_ui_frame::{Draw, Frame};
include!(concat!(env!("OUT_DIR"), "/shaders.rs"));

pub fn bindings() -> [vk::DescriptorSetLayoutBinding<'static>; 4] {
    use vk::{DescriptorType as T, ShaderStageFlags as S};
    [0, 1, 2, 3].map(|i| {
        vk::DescriptorSetLayoutBinding::default()
            .binding(i)
            .descriptor_count(1)
            .stage_flags(S::VERTEX | S::FRAGMENT)
            .descriptor_type(if i == 0 {
                T::UNIFORM_BUFFER
            } else {
                T::STORAGE_BUFFER
            })
    })
}

/// A non-sRGB color attachment, 1 sample, positive viewport, straight-alpha blending.
/// Drop only after all command buffers referring to these pipelines have completed.
pub struct ScreenPass {
    device: Device,
    pub set_layout: vk::DescriptorSetLayout,
    layout: vk::PipelineLayout,
    pipelines: Vec<vk::Pipeline>,
}
impl ScreenPass {
    /// # Safety
    /// The render pass must belong to this live device and have one color output
    /// in subpass zero. The device must outlive the returned object.
    pub unsafe fn new(device: &Device, pass: vk::RenderPass) -> Result<Self, vk::Result> {
        let mut result = Self {
            device: device.clone(),
            set_layout: vk::DescriptorSetLayout::null(),
            layout: vk::PipelineLayout::null(),
            pipelines: Vec::new(),
        };
        unsafe {
            result.set_layout = device.create_descriptor_set_layout(
                &vk::DescriptorSetLayoutCreateInfo::default().bindings(&bindings()),
                None,
            )?;
            result.layout = device.create_pipeline_layout(
                &vk::PipelineLayoutCreateInfo::default().set_layouts(&[result.set_layout]),
                None,
            )?;
        }
        for (vert, frag, vi, fi) in [
            (
                GLYPH_VERTEX,
                GLYPH_FRAGMENT,
                c"glyph_vertex",
                c"glyph_fragment",
            ),
            (
                PANEL_VERTEX,
                PANEL_FRAGMENT,
                c"panel_vertex",
                c"panel_fragment",
            ),
        ] {
            let vs = unsafe {
                device
                    .create_shader_module(&vk::ShaderModuleCreateInfo::default().code(vert), None)?
            };
            let fs = match unsafe {
                device.create_shader_module(&vk::ShaderModuleCreateInfo::default().code(frag), None)
            } {
                Ok(module) => module,
                Err(e) => {
                    unsafe { device.destroy_shader_module(vs, None) };
                    return Err(e);
                }
            };
            let stages = [
                vk::PipelineShaderStageCreateInfo::default()
                    .module(vs)
                    .name(vi)
                    .stage(vk::ShaderStageFlags::VERTEX),
                vk::PipelineShaderStageCreateInfo::default()
                    .module(fs)
                    .name(fi)
                    .stage(vk::ShaderStageFlags::FRAGMENT),
            ];
            let vertex = vk::PipelineVertexInputStateCreateInfo::default();
            let assembly = vk::PipelineInputAssemblyStateCreateInfo::default()
                .topology(vk::PrimitiveTopology::TRIANGLE_LIST);
            let view = vk::PipelineViewportStateCreateInfo::default()
                .viewport_count(1)
                .scissor_count(1);
            let raster = vk::PipelineRasterizationStateCreateInfo::default().line_width(1.0);
            let samples = vk::PipelineMultisampleStateCreateInfo::default()
                .rasterization_samples(vk::SampleCountFlags::TYPE_1);
            let depth = vk::PipelineDepthStencilStateCreateInfo::default();
            let color = [vk::PipelineColorBlendAttachmentState::default()
                .blend_enable(true)
                .src_color_blend_factor(vk::BlendFactor::SRC_ALPHA)
                .dst_color_blend_factor(vk::BlendFactor::ONE_MINUS_SRC_ALPHA)
                .src_alpha_blend_factor(vk::BlendFactor::ONE)
                .dst_alpha_blend_factor(vk::BlendFactor::ONE_MINUS_SRC_ALPHA)
                .color_write_mask(vk::ColorComponentFlags::RGBA)];
            let blend = vk::PipelineColorBlendStateCreateInfo::default().attachments(&color);
            let dynamic = vk::PipelineDynamicStateCreateInfo::default()
                .dynamic_states(&[vk::DynamicState::VIEWPORT, vk::DynamicState::SCISSOR]);
            let info = vk::GraphicsPipelineCreateInfo::default()
                .render_pass(pass)
                .layout(result.layout)
                .stages(&stages)
                .vertex_input_state(&vertex)
                .input_assembly_state(&assembly)
                .viewport_state(&view)
                .rasterization_state(&raster)
                .multisample_state(&samples)
                .depth_stencil_state(&depth)
                .color_blend_state(&blend)
                .dynamic_state(&dynamic);
            let created = unsafe {
                let p = device.create_graphics_pipelines(vk::PipelineCache::null(), &[info], None);
                device.destroy_shader_module(vs, None);
                device.destroy_shader_module(fs, None);
                p
            };
            match created {
                Ok(p) => result.pipelines.extend(p),
                Err((partial, e)) => {
                    result.pipelines.extend(partial);
                    return Err(e);
                }
            }
        }
        Ok(result)
    }

    /// # Safety
    /// Record inside the compatible pass. Provide a live descriptor set populated
    /// with the validated frame's buffers, and set viewport and scissor beforehand.
    pub unsafe fn record(
        &self,
        cmd: vk::CommandBuffer,
        set: vk::DescriptorSet,
        frame: &Frame<'_>,
    ) -> Result<(), String> {
        frame.validate()?;
        let graphics = vk::PipelineBindPoint::GRAPHICS;
        unsafe {
            self.device
                .cmd_bind_descriptor_sets(cmd, graphics, self.layout, 0, &[set], &[])
        };
        let mut previous = None;
        for draw in frame.commands {
            let (index, r) = match draw {
                Draw::Glyphs(r) => (0, r),
                Draw::Panels(r) => (1, r),
            };
            if r.is_empty() {
                continue;
            }
            if previous != Some(index) {
                unsafe {
                    self.device
                        .cmd_bind_pipeline(cmd, graphics, self.pipelines[index])
                }
                previous = Some(index);
            }
            unsafe { self.device.cmd_draw(cmd, 6, r.end - r.start, 0, r.start) }
        }
        Ok(())
    }
}
impl Drop for ScreenPass {
    fn drop(&mut self) {
        unsafe {
            for pipeline in self.pipelines.drain(..) {
                self.device.destroy_pipeline(pipeline, None)
            }
            self.device.destroy_pipeline_layout(self.layout, None);
            self.device
                .destroy_descriptor_set_layout(self.set_layout, None);
        }
    }
}
