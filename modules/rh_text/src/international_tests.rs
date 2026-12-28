use super::*;
use unicode_segmentation::UnicodeSegmentation;

#[test]
fn direction_preserves_byte_ranges_and_isolates_digits() {
    for text in [
        "x אב 123 ג y",
        "a \u{2067}ع ١٢\u{2069} z",
        "אב (abc) 12",
        "abc\r\nעברית",
    ] {
        let runs = directional_runs(text, None);
        let mut bytes = vec![0; text.len()];
        for r in &runs {
            assert!(text.is_char_boundary(r.start) && text.is_char_boundary(r.end));
            for b in &mut bytes[r.start..r.end] {
                *b += 1
            }
        }
        assert!(bytes.iter().all(|v| *v == 1));
        assert!(runs.iter().any(|r| r.level % 2 == 1));
    }
    let mixed = "abc אב 123 ג xyz";
    let runs = directional_runs(mixed, None);
    assert_eq!(runs.first().unwrap().start, 0);
    assert_eq!(runs.last().unwrap().end, mixed.len());
    assert!(
        runs.iter()
            .any(|r| &mixed[r.start..r.end] == "123" && r.level % 2 == 0)
    );
}

#[test]
fn bad_collection_cannot_mutate_fonts() {
    let mut e = TextShapingEngine::new_empty();
    let revision = e.font_revision();
    assert!(
        e.register_font(
            "bad",
            vec![0; 32],
            1,
            FontFamilyKind::Ui,
            400,
            FontInstance::default()
        )
        .is_err()
    );
    assert_eq!(e.font_revision(), revision);
    assert!(e.font_names().is_empty());
    assert!(e.rasterize_color_rgba(0, 1, 32., 400).is_none());
}

#[cfg(windows)]
#[test]
fn windows_multiscript_visual_order_fallback_and_colors() {
    let mut e = TextShapingEngine::new_empty();
    assert!(e.install_platform_fallbacks() > 0);
    assert_eq!(e.install_platform_fallbacks(), 0);
    for text in [
        "café",
        "cafe\u{301}",
        "日本語 한국어 中文",
        "𠮷",
        "العَرَبِيَّة",
        "क्षि",
        "ภาษาไทย",
        "עברית",
        "বাংলা",
        "தமிழ்",
        "Русский",
        "Ελληνικά",
    ] {
        let shaped = e.shape_text(text, 24.);
        assert!(
            shaped.total_advance_x > 0. && !shaped.glyphs.is_empty(),
            "{text}"
        );
        assert_eq!(shaped.missing_glyph_count, 0, "{text}");
        for g in &shaped.glyphs {
            assert_ne!(g.glyph_id, 0, "{text}");
            assert!(text.is_char_boundary(g.cluster as usize));
        }
        assert!(
            shaped.glyphs.iter().any(|g| e
                .rasterize_hinted_coverage_r8(g.font_index, g.glyph_id, 24., 400)
                .is_ok_and(|b| b.alpha_r8.iter().any(|&a| a != 0))),
            "{text}"
        );
    }
    let mixed = "ABC אבג 123 X";
    let shaped = e.shape_text(mixed, 20.);
    let logical: Vec<_> = shaped
        .glyphs
        .iter()
        .map(|g| mixed[g.cluster as usize..].chars().next().unwrap())
        .collect();
    assert_eq!(logical.iter().collect::<String>(), "ABC 123 גבא X");
    for emoji in ["😀", "✈️", "👩🏽‍💻", "❤️", "🇨🇳"] {
        let run = e.shape_text(emoji, 32.);
        assert_eq!(run.missing_glyph_count, 0);
        assert_eq!(run.glyphs.len(), 1, "{emoji}: {:?}", run.glyphs);
        let g = &run.glyphs[0];
        assert_eq!(g.cluster, 0);
        for size in [12., 15., 18., 24., 32., 48., 64.] {
            let image = e
                .rasterize_color_rgba(g.font_index, g.glyph_id, size, 400)
                .expect("missing color image");
            assert!(
                image
                    .rgba
                    .chunks_exact(4)
                    .any(|p| p[3] > 64 && p[0].abs_diff(p[2]) > 20),
                "{emoji} {size}"
            );
        }
    }
    let sample = "a\u{2067}שלום\u{2069}\u{10ffff}文";
    let run = e.shape_text(sample, 20.);
    assert_eq!(run.text, sample);
    assert_eq!(run.missing_glyph_count, 1);
    assert_eq!(
        run.glyphs.last().unwrap().cluster as usize,
        sample.find('文').unwrap()
    );
    assert_eq!("👩🏽‍💻".graphemes(true).count(), 1);
}

#[cfg(windows)]
#[test]
fn custom_instances_are_scoped_and_caches_follow_revision() {
    let bytes =
        std::fs::read(Path::new(&std::env::var_os("WINDIR").unwrap()).join("Fonts/SegUIVar.ttf"))
            .unwrap();
    let mut e = TextShapingEngine::new_empty();
    e.install_platform_fallbacks();
    let before = e.shape_text("Ax", 24.);
    let mut instance = FontInstance {
        preferred: true,
        ranges: vec![[65, 65]],
        ..Default::default()
    };
    instance.axes.insert("wght".into(), 700.);
    instance.features.insert("kern".into(), 0);
    let id = e
        .register_font(
            "custom",
            bytes.clone(),
            0,
            FontFamilyKind::Ui,
            400,
            instance.clone(),
        )
        .unwrap();
    let after = e.shape_text("Ax", 24.);
    assert_eq!(after.glyphs[0].font_index, id);
    assert_eq!(after.glyphs[1].font_name, before.glyphs[1].font_name);
    let glyph = after.glyphs[0].glyph_id;
    assert!(
        !e.rasterize_hinted_coverage_r8(id, glyph, 24., 400)
            .unwrap()
            .alpha_r8
            .is_empty()
    );
    assert!(e.encode_gpu_vector_glyph(id, glyph, 400).is_ok());
    let fork = e.fork();
    let rev = e.font_revision();
    instance.axes.insert("oops".into(), 1.);
    assert!(
        e.register_font("reject", bytes, 0, FontFamilyKind::Ui, 400, instance)
            .is_err()
    );
    assert_eq!(e.font_revision(), rev);
    assert!(e.remove_font("custom"));
    assert_ne!(e.font_revision(), rev);
    assert_eq!(
        e.shape_text("Ax", 24.).glyphs[0].font_name,
        before.glyphs[0].font_name
    );
    assert_eq!(fork.shape_text("Ax", 24.).glyphs[0].font_name, "custom");
}

#[cfg(windows)]
#[test]
fn pack_install_rejects_traversal_and_keeps_original_revision() {
    use std::fs;
    let root = std::env::temp_dir().join(format!(
        "rh-text-{}-{}",
        std::process::id(),
        next_font_revision()
    ));
    let dir = root.join("fonts");
    fs::create_dir_all(&dir).unwrap();
    let bytes = fs::read(
        std::path::PathBuf::from(std::env::var_os("WINDIR").unwrap()).join("Fonts/segoeui.ttf"),
    )
    .unwrap();
    fs::write(dir.join("regular.ttf"), &bytes).unwrap();
    fs::write(root.join("outside.ttf"), &bytes).unwrap();
    let file = dir.join("pack.json");
    let mut e = TextShapingEngine::new_empty();
    fs::write(&file,r#"{"locale":"ja-JP","fonts":[{"name":"custom","path":"regular.ttf","instance":{"ranges":[[65,90]],"features":{"liga":0},"preferred":true}}]}"#).unwrap();
    assert_eq!(e.load_font_pack(&file).unwrap(), 1);
    assert_eq!(e.active_locale(), "ja-JP");
    assert_eq!(e.shape_text("A", 20.).glyphs[0].font_name, "custom");
    let revision = e.font_revision();
    fs::write(&file,r#"{"fonts":[{"name":"second","path":"regular.ttf"},{"name":"escape","path":"../outside.ttf"}]}"#).unwrap();
    assert!(e.load_font_pack(&file).is_err());
    assert_eq!(e.font_revision(), revision);
    assert_eq!(e.font_names(), vec!["custom"]);
    let trace = e.inspect_coverage("A文\u{2066}", FontFamilyKind::Ui, 400);
    assert_eq!(trace.len(), 3);
    assert_eq!(trace[0].face, Some(0));
    assert_eq!(trace[1].coverage, [Coverage::OutOfRange]);
    assert_eq!(trace[2].coverage, [Coverage::Ignorable]);
    fs::remove_dir_all(root).unwrap();
}
