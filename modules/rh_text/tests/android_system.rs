//! Device acceptance. Only count scripts for which an actual Android face is installed.
#![cfg(target_os = "android")]
use rh_text::TextShapingEngine;

#[test]
fn installed_android_faces_shape_and_rasterize() {
    let mut engine = TextShapingEngine::with_system_defaults();
    let dir = std::path::Path::new("/system/fonts");
    let mut failed = Vec::new();
    let mut exercised = 0;
    for (script, sample) in [
        ("Devanagari", "नमस्ते"),
        ("Bengali", "বাংলা"),
        ("Tamil", "தமிழ்"),
        ("Telugu", "తెలుగు"),
        ("Malayalam", "മലയാളം"),
        ("Kannada", "ಕನ್ನಡ"),
        ("Gurmukhi", "ਪੰਜਾਬੀ"),
        ("Gujarati", "ગુજરાતી"),
        ("Oriya", "ଓଡ଼ିଆ"),
        ("Sinhala", "සිංහල"),
        ("Khmer", "ខ្មែរ"),
        ("Thai", "ภาษาไทย"),
        ("Lao", "ລາວ"),
        ("Myanmar", "မြန်မာ"),
        ("Hebrew", "שלום"),
        ("Armenian", "Հայերեն"),
        ("Georgian", "ქართული"),
        ("Ethiopic", "አማርኛ"),
        ("Arabic", "العربية"),
    ] {
        let available = ["NotoSans", "NotoNaskh"].iter().any(|prefix| {
            ["-VF.ttf", "-Regular.ttf", "-Regular.otf"]
                .iter()
                .any(|suffix| dir.join(format!("{prefix}{script}{suffix}")).is_file())
        });
        if !available {
            println!("not_run {script}: system face absent");
            continue;
        }
        exercised += 1;
        let run = engine.shape_text(sample, 24.);
        let mut ink = true;
        for px in [12., 16., 24., 32., 48.] {
            ink &= run.glyphs.iter().any(|g| {
                engine
                    .rasterize_hinted_coverage_r8(g.font_index, g.glyph_id, px, 400)
                    .is_ok_and(|t| t.alpha_r8.iter().any(|a| *a > 60))
            });
        }
        let ok = ink
            && run.missing_glyph_count == 0
            && run.total_advance_x > 0.
            && run.glyphs.iter().all(|g| g.glyph_id != 0);
        println!(
            "{script}: ok={ok} missing={} font={:?}",
            run.missing_glyph_count,
            run.glyphs.first().map(|g| &g.font_name)
        );
        if !ok {
            failed.push(script);
        }
    }
    assert!(exercised > 0);
    println!("installed={exercised} failed={}", failed.len());
    assert!(failed.is_empty(), "{failed:?}");
}

#[test]
fn android_emoji_clusters_reach_real_color_tiles() {
    let engine = TextShapingEngine::with_system_defaults();
    assert!(std::path::Path::new("/system/fonts/NotoColorEmoji.ttf").is_file());
    for sample in ["😀", "😃", "👩🏽‍💻", "🇨🇳", "❤️", "✈️"] {
        let run = engine.shape_text(sample, 32.);
        assert_eq!(run.missing_glyph_count, 0, "{sample}");
        for px in [16., 24., 32., 48., 64.] {
            let count = run
                .glyphs
                .iter()
                .filter_map(|g| engine.rasterize_color_rgba(g.font_index, g.glyph_id, px, 400))
                .filter(|c| {
                    c.rgba
                        .chunks_exact(4)
                        .filter(|p| p[3] > 127 && p[0].abs_diff(p[2]) > 35)
                        .count()
                        >= 5
                })
                .count();
            assert_eq!(count, 1, "{sample} at {px}");
        }
        println!("{sample} 5/5");
    }
}
#[test]
fn android_collection_region_matches_shaped_face() {
    let bytes = std::fs::read("/system/fonts/NotoSansCJK-Regular.ttc")
        .expect("Android regional CJK fixture");
    let mut engine = TextShapingEngine::new_empty();
    engine.install_platform_fallbacks();
    for locale in ["zh-CN", "zh-Hant-TW", "ja", "ko", "zh-CN"] {
        let index = rh_text::preferred_cjk_face(&bytes, locale).expect("CJK face");
        let f = ttf_parser::Face::parse(&bytes, index).unwrap();
        engine.set_locale_font_priority(locale, &[]);
        for ch in ['文', '径', '骨', '直'] {
            let run = engine.shape_text(&ch.to_string(), 24.);
            assert_eq!(run.missing_glyph_count, 0, "{locale} {ch}");
            assert_eq!(
                run.glyphs[0].glyph_id,
                u32::from(f.glyph_index(ch).unwrap().0),
                "{locale} {ch}"
            );
        }
        println!("{locale} index={index}");
    }
    assert_eq!(rh_text::preferred_cjk_face(b"not a font", "zh"), None);
}
