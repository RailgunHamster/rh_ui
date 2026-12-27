//! Validated screen draw list shared by GPU backends and binary hosts.
use crate::style::UiBlendMode;
use crate::{
    UiPassCommand, UiRenderPacket, UiSdfInstance, UiVectorGlyphInstance, UniversalUiRuntime,
};
use rh_ui_frame::{Draw, Frame};

const _: () = assert!(size_of::<UiSdfInstance>() == rh_ui_frame::PANEL_SIZE);
const _: () = assert!(size_of::<UiVectorGlyphInstance>() == rh_ui_frame::GLYPH_SIZE);

fn translate(packet: &UiRenderPacket, draws: &mut Vec<Draw>) -> Result<(), String> {
    if !packet.world_panels.is_empty() || !packet.pointer_paints.is_empty() {
        return Err("world/pointer overlays need the native compositor".into());
    }
    draws.clear();
    draws.reserve(packet.commands.len());
    let range = |first: u32, count: u32| {
        first
            .checked_add(count)
            .map(|end| first..end)
            .ok_or("draw range overflow")
    };
    for cmd in &packet.commands {
        let draw = match cmd {
            UiPassCommand::DrawSdfRange {
                first,
                count,
                blend_mode: UiBlendMode::Normal,
                stencil,
            } if !stencil.is_active() => {
                let r = range(*first, *count)?;
                let instances = packet
                    .sdf_instances
                    .get(r.start as usize..r.end as usize)
                    .ok_or("invalid panel range")?;
                for p in instances {
                    if [
                        p.shape_params[2],
                        p.shape_params[3],
                        p.mat_ctrl[0],
                        p.comp_ctrl[0],
                        p.comp_ctrl[2],
                        p.comp_ctrl[3],
                        p.optical_fx[2],
                        p.optical_fx[3],
                        p.shadow_color[3],
                        p.border_color1[3],
                        p.extra_fx[0],
                    ]
                    .iter()
                    .any(|v| *v != 0.)
                    {
                        return Err("panel uses effects that need the native compositor".into());
                    }
                }
                Draw::Panels(r)
            }
            UiPassCommand::DrawVectorGlyphRange {
                first,
                count,
                stencil,
            } if !stencil.is_active() => Draw::Glyphs(range(*first, *count)?),
            _ => return Err(format!("unsupported Universal UI command: {cmd:?}")),
        };
        draws.push(draw);
    }
    Ok(())
}

pub fn screen_frame<'a>(
    runtime: &'a UniversalUiRuntime,
    commands: &'a mut Vec<Draw>,
) -> Result<Frame<'a>, String> {
    let packet = runtime.last_packet();
    let atlas = &runtime.atlas.vector_atlas;
    if !packet.vector_glyphs.is_empty() && packet.vector_atlas_version != atlas.dirty_version {
        return Err("stale packet after vector atlas change".into());
    }
    translate(packet, commands)?;
    let frame = Frame {
        logical_size: packet.logical_viewport,
        glyphs: bytemuck::cast_slice(&packet.vector_glyphs),
        panels: bytemuck::cast_slice(&packet.sdf_instances),
        curves: &atlas.texels,
        generation: atlas.reset_generation,
        commands,
    };
    Ok(frame)
}
