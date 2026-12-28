use rh_text::{FontFamilyKind, TextShapingEngine};
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};
#[test]
#[ignore = "requires the complete pinned Noto pack"]
fn pinned_world_fonts_and_cache_limits() {
    let mut engine = TextShapingEngine::new_empty();
    let path = PathBuf::from(std::env::var_os("RH_TEXT_WORLD").expect("pack.json"));
    let before = Instant::now();
    let count = engine.load_font_pack(&path).unwrap();
    assert_eq!(count, 162);
    let load = before.elapsed();
    let samples = [
        "Latin e\u{301}",
        "汉字繁體",
        "日本語かな",
        "한글",
        "العربية",
        "שָׁלוֹם",
        "नमस्ते",
        "বাংলা",
        "ไทย",
        "မြန်မာ",
        "ខ្មែរ",
        "አማርኛ",
        "ქართული",
        "தமிழ்",
        "ᚠᚢ",
        "𐐀",
        "𓀀",
        "𝄞",
        "😀",
        "👨‍👩‍👧‍👦",
        "👩🏽‍🚀",
        "🇨🇳",
        "देवनागरी 12 العربية 中文",
    ];
    let mut failures = Vec::new();
    let started = Instant::now();
    for s in samples {
        let run = engine.shape_text_styled(s, 18., FontFamilyKind::Ui, 400);
        if run.missing_glyph_count != 0
            || run.glyphs.is_empty()
            || run.glyphs.iter().any(|g| g.glyph_id == 0)
            || !run.total_advance_x.is_finite()
            || run.total_advance_x <= 0.
        {
            failures.push((s, run.missing_glyph_count));
        }
        if ["😀", "👨‍👩‍👧‍👦", "👩🏽‍🚀", "🇨🇳"].contains(&s) {
            assert_eq!(run.glyphs.len(), 1, "{s}");
            let g = &run.glyphs[0];
            for px in [14., 21., 28., 42.] {
                let tile = engine
                    .rasterize_color_rgba(g.font_index, g.glyph_id, px, 400)
                    .expect("emoji pixels");
                let rgb = tile
                    .rgba
                    .chunks_exact(4)
                    .filter(|p| p[3] > 64)
                    .map(|p| *p[..3].iter().max().unwrap() - *p[..3].iter().min().unwrap())
                    .max();
                eprintln!(
                    "{s} {px} {:?} {}x{} max chroma {rgb:?}",
                    g.font_name, tile.width, tile.height
                );
                if s == "👨‍👩‍👧‍👦" {
                    assert_eq!(rgb, Some(0), "neutral family silhouette in pinned Noto");
                    assert!(tile.rgba.chunks_exact(4).any(|p| p[3] > 180));
                    let mut low = 255;
                    let mut high = 0;
                    for p in tile.rgba.chunks_exact(4).filter(|p| p[3] > 64) {
                        low = low.min(p[0]);
                        high = high.max(p[0]);
                    }
                    assert!(high - low > 40, "flat silhouette: {low}..{high}");
                    if px == 14. {
                        verify_neutral_palette(&path, g.glyph_id);
                    }
                    continue;
                }
                assert!(
                    tile.rgba
                        .chunks_exact(4)
                        .any(|p| p[3] > 64 && p[0].abs_diff(p[2]) > 20)
                );
            }
        }
    }
    assert!(failures.is_empty(), "{failures:?}");
    let cold = started.elapsed();
    let mut us = Vec::new();
    for _ in 0..100 {
        let start = Instant::now();
        for s in samples {
            std::hint::black_box(engine.shape_text_styled(s, 18., FontFamilyKind::Ui, 400));
        }
        us.push(start.elapsed());
    }
    us.sort_unstable();
    let stats = engine.memory_stats();
    println!(
        "rh-ui-benchmark {}",
        serde_json::json!({"count":samples.len(),"load_ms":load.as_millis(),"cold_us":cold.as_micros(),"warm_batch_p50_us":us[50].as_micros(),"warm_batch_p95_us":us[94].as_micros(),"memory":stats})
    );
    assert!(us[94] < Duration::from_millis(16));
    assert!(
        stats.font_bytes <= 150 * 1024 * 1024
            && stats.shape_entries >= samples.len()
            && stats.shape_bytes <= stats.shape_budget
    );
    let label = "e\u{301}👩🏽‍🚀🇨🇳中文";
    for width in 0..110 {
        let clipped = engine.shape_ellipsized(label, 18., FontFamilyKind::Ui, 400, width as f32);
        assert!(clipped.total_advance_x <= width as f32);
        assert!(
            matches!(
                clipped.text.as_str(),
                "" | "…" | "e\u{301}…" | "e\u{301}👩🏽‍🚀…" | "e\u{301}👩🏽‍🚀🇨🇳…" | "e\u{301}👩🏽‍🚀🇨🇳中…"
            ) || clipped.text == label
        );
    }
    let id = engine.font_revision();
    engine.set_shape_cache_budget(2048);
    for i in 0..64 {
        engine.shape_text_styled(&format!("A{i}"), 16., FontFamilyKind::Ui, 400);
        assert!(engine.memory_stats().shape_bytes <= 2048);
    }
    assert!(engine.memory_stats().evicted_shapes > 0);
    engine.trim_text_caches();
    assert_eq!(engine.memory_stats().shape_bytes, 0);
    assert_eq!(engine.memory_stats().resolve_entries, 0);
    assert_eq!(engine.font_revision(), id);
    let mut fork = engine.fork();
    assert_eq!(fork.memory_stats().shape_budget, 2048);
    fork.set_shape_cache_budget(0);
    let m = fork.shape_text_styled("a\u{10fffd}z", 18., FontFamilyKind::Ui, 400);
    assert_eq!(m.missing_glyph_count, 1);
    assert_eq!(fork.memory_stats().shape_entries, 0);
}
fn verify_neutral_palette(path: &std::path::Path, id: u32) {
    use ttf_parser::{GlyphId, RgbaColor, Transform, colr::*};
    #[derive(Default)]
    struct Palette(Vec<u8>);
    impl<'a> Painter<'a> for Palette {
        fn outline_glyph(&mut self, _: GlyphId) {}
        fn paint(&mut self, paint: Paint<'a>) {
            let Paint::Solid(c) = paint else {
                panic!("unexpected gradient")
            };
            assert_eq!((c.red, c.green), (c.green, c.blue));
            self.0.push(c.red);
        }
        fn push_clip(&mut self) {}
        fn push_clip_box(&mut self, _: ClipBox) {}
        fn pop_clip(&mut self) {}
        fn push_layer(&mut self, _: CompositeMode) {}
        fn pop_layer(&mut self) {}
        fn push_transform(&mut self, _: Transform) {}
        fn pop_transform(&mut self) {}
    }
    let bytes = std::fs::read(
        path.parent()
            .unwrap()
            .join("ofl/notocoloremoji/NotoColorEmoji-Regular.ttf"),
    )
    .unwrap();
    let face = ttf_parser::Face::parse(&bytes, 0).unwrap();
    let mut p = Palette::default();
    face.paint_color_glyph(
        GlyphId(id as u16),
        0,
        RgbaColor::new(255, 0, 0, 255),
        &mut p,
    )
    .unwrap();
    p.0.sort();
    p.0.dedup();
    eprintln!("source grayscale paints: {:?}", p.0);
    assert!(p.0.len() >= 2);
}
