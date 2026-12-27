#![cfg(not(target_family = "wasm"))]
use ash::{Entry, vk};
use rh_ui_vulkan::ScreenPass;

#[test]
#[ignore = "requires a Vulkan ICD"]
fn create_screen_pipelines_on_device() {
    unsafe {
        let entry = Entry::load().unwrap();
        let instance = entry
            .create_instance(&vk::InstanceCreateInfo::default(), None)
            .unwrap();
        let (physical, queue) = instance
            .enumerate_physical_devices()
            .unwrap()
            .into_iter()
            .find_map(|pd| {
                instance
                    .get_physical_device_queue_family_properties(pd)
                    .iter()
                    .position(|f| f.queue_flags.contains(vk::QueueFlags::GRAPHICS))
                    .map(|i| (pd, i as u32))
            })
            .expect("no Vulkan graphics queue");
        let queues = [vk::DeviceQueueCreateInfo::default()
            .queue_family_index(queue)
            .queue_priorities(&[1.])];
        let device = instance
            .create_device(
                physical,
                &vk::DeviceCreateInfo::default().queue_create_infos(&queues),
                None,
            )
            .unwrap();
        let colors = [vk::AttachmentDescription::default()
            .format(vk::Format::R8G8B8A8_UNORM)
            .samples(vk::SampleCountFlags::TYPE_1)
            .load_op(vk::AttachmentLoadOp::CLEAR)
            .stencil_load_op(vk::AttachmentLoadOp::DONT_CARE)
            .final_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)];
        let color_refs = [vk::AttachmentReference::default()
            .attachment(0)
            .layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)];
        let subpasses = [vk::SubpassDescription::default()
            .pipeline_bind_point(vk::PipelineBindPoint::GRAPHICS)
            .color_attachments(&color_refs)];
        let pass = device
            .create_render_pass(
                &vk::RenderPassCreateInfo::default()
                    .attachments(&colors)
                    .subpasses(&subpasses),
                None,
            )
            .unwrap();
        let ui = ScreenPass::new(&device, pass).unwrap();
        assert_ne!(ui.set_layout, vk::DescriptorSetLayout::null());
        drop(ui);
        device.destroy_render_pass(pass, None);
        device.destroy_device(None);
        instance.destroy_instance(None);
    }
}
