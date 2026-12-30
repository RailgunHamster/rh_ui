//! Discover symbol faces without loading every font on the device. Android
//! vendors split the same family into several files with disjoint coverage.
use super::{FontFamilyKind, TextShapingEngine, font_pack::bounded};
use std::path::Path;

const MAX_FACES: usize = 12;
const MAX_BYTES: usize = 16 * 1024 * 1024;

fn symbol_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.contains("symbol") || lower.contains("dingbat")
}

fn add(list: &mut Vec<(String, u32)>, name: &str, index: u32) {
    let name = name.trim();
    let lower = name.to_ascii_lowercase();
    if list.len() >= 64
        || name.len() > 255
        || name.contains(['/', '\\', ':', '\0'])
        || ![".ttf", ".otf", ".ttc", ".otc"]
            .iter()
            .any(|ext| lower.ends_with(ext))
        || list
            .iter()
            .any(|(file, face)| file == name && *face == index)
    {
        return;
    }
    list.push((name.to_owned(), index));
}

fn from_xml(xml: &str, list: &mut Vec<(String, u32)>) {
    let options = roxmltree::ParsingOptions {
        nodes_limit: 32000,
        ..Default::default()
    };
    let Ok(doc) = roxmltree::Document::parse_with_options(xml, options) else {
        return;
    };
    for node in doc.descendants().filter(|n| n.has_tag_name("font")) {
        if node.attribute("style") == Some("italic")
            || node.attribute("weight").is_some_and(|w| w != "400")
        {
            continue;
        }
        // A font element may also have nested <axis> or <feature> children.
        let Some(name) = node.children().find_map(|n| {
            n.is_text()
                .then(|| n.text().unwrap_or("").trim())
                .filter(|s| !s.is_empty())
        }) else {
            continue;
        };
        if !symbol_name(name)
            && !node
                .parent_element()
                .and_then(|n| n.attribute("name"))
                .is_some_and(symbol_name)
            && !node.attribute("postScriptName").is_some_and(symbol_name)
        {
            continue;
        }
        if let Ok(index) = node.attribute("index").unwrap_or("0").parse() {
            add(list, name, index);
        }
    }
}

fn candidates(dir: &Path, xml_files: &[&Path]) -> Vec<(String, u32)> {
    let mut list = Vec::new();
    for file in xml_files {
        if let Ok(data) = bounded(file, 1024 * 1024)
            && let Ok(xml) = std::str::from_utf8(&data)
        {
            from_xml(xml, &mut list);
        }
    }
    // Also work with legacy ROMs and directories without a readable XML file.
    for name in [
        "NotoSansSymbols2-Regular.ttf",
        "NotoSansSymbols-Regular.ttf",
        "NotoSansSymbols-Regular-Subsetted.ttf",
        "NotoSansSymbols-Regular-Subsetted2.ttf",
    ] {
        add(&mut list, name, 0);
    }
    if let Ok(entries) = std::fs::read_dir(dir) {
        let mut others: Vec<_> = entries
            .flatten()
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|s| {
                let s = s.to_ascii_lowercase();
                s.starts_with("notosanssymbol") && !s.contains("bold") && !s.contains("italic")
            })
            .take(64)
            .collect();
        others.sort();
        for file in others {
            add(&mut list, &file, 0);
        }
    }
    list
}

fn load(
    engine: &mut TextShapingEngine,
    dir: &Path,
    configs: &[&Path],
    budget: &mut usize,
    count: &mut usize,
) {
    for (file, index) in candidates(dir, configs) {
        if *budget == 0 || *count >= MAX_FACES {
            break;
        }
        let Ok(bytes) = bounded(&dir.join(&file), *budget) else {
            continue;
        };
        if engine
            .fonts
            .iter()
            .any(|f| f.face_index == index && *f.data == bytes)
        {
            continue;
        }
        let size = bytes.len();
        if engine
            .add_font_bytes_styled(
                format!("AndroidSymbols/{file}#{index}"),
                bytes,
                index,
                FontFamilyKind::Ui,
                400,
                true,
            )
            .is_ok()
        {
            *count += 1;
            *budget -= size;
        }
    }
}

#[cfg(target_os = "android")]
pub(super) fn install(engine: &mut TextShapingEngine) {
    let (mut budget, mut count) = (MAX_BYTES, 0);
    load(
        engine,
        Path::new("/system/fonts"),
        &[
            Path::new("/system/etc/font_fallback.xml"),
            Path::new("/system/etc/fonts.xml"),
        ],
        &mut budget,
        &mut count,
    );
    load(
        engine,
        Path::new("/product/fonts"),
        &[Path::new("/product/etc/fonts_customization.xml")],
        &mut budget,
        &mut count,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn order_split_fonts_collections_and_non_font_paths() {
        let mut list = vec![];
        let xml = r#"<familyset><family>
            <font weight="400">NotoSansSymbols-Regular-Subsetted.ttf</font>
            <font> NotoSansSymbols-Regular-Subsetted2.ttf </font>
            <font style="italic">Symbol-Italic.otf</font><font weight="700">BoldSymbols.ttf</font>
            <font>Other.ttf</font><font>../Symbols.ttf</font><font>Symbol:bad.ttf</font>
            <font>AnythingSymbols.txt</font><font index="bad">Symbols.ttc</font>
        </family><family name="vendor-symbols">
            <font index="2">Package.ttc<axis tag="wght" stylevalue="400"/></font>
            <font index="4">Package.ttc</font></family></familyset>"#;
        from_xml(xml, &mut list);
        from_xml(xml, &mut list);
        from_xml("<broken>", &mut list);
        assert_eq!(
            list,
            vec![
                ("NotoSansSymbols-Regular-Subsetted.ttf".into(), 0),
                ("NotoSansSymbols-Regular-Subsetted2.ttf".into(), 0),
                ("Package.ttc".into(), 2),
                ("Package.ttc".into(), 4)
            ]
        );
    }
    #[test]
    fn unreadable_config_keeps_known_names() {
        let list = candidates(Path::new("missing-directory"), &[Path::new("missing.xml")]);
        assert!(
            list.iter()
                .any(|(name, _)| name == "NotoSansSymbols2-Regular.ttf")
        );
        assert!(
            list.iter()
                .any(|(name, _)| name == "NotoSansSymbols-Regular-Subsetted.ttf")
        );
    }

    #[test]
    fn invalid_candidate_does_not_block_a_valid_split_or_overrun_the_budget() {
        let dir = std::env::temp_dir().join(format!("rh-text-symbols-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let valid = include_bytes!("NotoColorEmoji-flagsonly.ttf");
        std::fs::write(dir.join("NotoSansSymbols2-Regular.ttf"), b"invalid").unwrap();
        std::fs::write(dir.join("NotoSansSymbols-Regular-Subsetted.ttf"), valid).unwrap();
        let mut engine = TextShapingEngine::new_empty();
        let (mut bytes, mut count) = (valid.len() - 1, 0);
        load(&mut engine, &dir, &[], &mut bytes, &mut count);
        assert_eq!(count, 0);
        bytes = valid.len();
        load(&mut engine, &dir, &[], &mut bytes, &mut count);
        assert_eq!((count, bytes), (1, 0));
        std::fs::remove_file(dir.join("NotoSansSymbols2-Regular.ttf")).unwrap();
        std::fs::remove_file(dir.join("NotoSansSymbols-Regular-Subsetted.ttf")).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }

    /// Point RH_TEXT_ANDROID_FIXTURE at a private directory with fonts.xml
    /// and the public symbol fonts from an Android image. Never ship the files.
    #[test]
    #[ignore = "requires an Android font fixture"]
    fn android_symbol_fixture() {
        let dir =
            std::path::PathBuf::from(std::env::var_os("RH_TEXT_ANDROID_FIXTURE").expect("fixture"));
        let mut e = TextShapingEngine::new_empty();
        let (mut bytes, mut count) = (MAX_BYTES, 0);
        let xml = dir.join("fonts.xml");
        load(&mut e, &dir, &[&xml], &mut bytes, &mut count);
        let before = e.font_names();
        assert!(!before.is_empty());
        load(&mut e, &dir, &[&xml], &mut bytes, &mut count);
        assert_eq!(before, e.font_names());
        let marks = e.inspect_coverage("▸▾✓", FontFamilyKind::Ui, 400);
        assert!(marks.iter().all(|m| m.face.is_some()));
        assert!(!e.has_glyph('\u{10FFFF}', FontFamilyKind::Ui, 400));
        let glyph = |s| e.shape_text(s, 15.).glyphs[0].glyph_id;
        assert_ne!(glyph("▸"), glyph("▾"));
        assert_ne!(glyph("▸"), 0);
        println!(
            "symbol faces {count}, {} bytes, marker IDs {} {} {}",
            MAX_BYTES - bytes,
            glyph("▸"),
            glyph("▾"),
            glyph("✓")
        );
    }
}
