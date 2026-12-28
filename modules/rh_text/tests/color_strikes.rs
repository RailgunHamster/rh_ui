use rh_text::{FontFamilyKind, FontInstance, TextShapingEngine};

#[test]
#[ignore = "set RH_TEXT_COLOR_STRIKE to a CBDT/CBLC Noto Color Emoji font"]
fn bitmap_strikes_preserve_color_and_scale() {
    let data = std::fs::read(std::env::var_os("RH_TEXT_COLOR_STRIKE").unwrap()).unwrap();
    let mut engine = TextShapingEngine::new_empty();
    let face = engine
        .register_font(
            "Noto",
            data,
            0,
            FontFamilyKind::Ui,
            400,
            FontInstance::default(),
        )
        .unwrap();
    assert!(!engine.has_color_outlines(face));
    for sample in ["😀", "👩🏽‍💻", "🇨🇳", "❤️"] {
        let mut width = 0;
        for px in [16., 24., 32., 48., 64.] {
            let run = engine.shape_text(sample, px);
            assert_eq!(run.missing_glyph_count, 0, "{sample}");
            assert_eq!(run.glyphs.len(), 1, "{sample}");
            let id = run.glyphs[0].glyph_id;
            let bitmap = engine
                .rasterize_color_rgba(face, id, px, 400)
                .expect("color strike");
            assert!(bitmap.width > width && bitmap.width < 3 * px as u32);
            assert!(
                bitmap
                    .rgba
                    .chunks_exact(4)
                    .filter(|p| p[3] > 128 && p[0].abs_diff(p[2]) > 50)
                    .count()
                    > 10
            );
            let mask = engine
                .rasterize_hinted_coverage_r8(face, id, px, 400)
                .unwrap();
            assert_eq!(
                (mask.width, mask.height, mask.left_px, mask.top_px),
                (bitmap.width, bitmap.height, bitmap.left_px, bitmap.top_px)
            );
            assert!(
                mask.alpha_r8
                    .iter()
                    .copied()
                    .eq(bitmap.rgba.chunks_exact(4).map(|p| p[3]))
            );
            width = bitmap.width;
        }
    }
}
