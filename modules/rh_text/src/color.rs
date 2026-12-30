//! Platform fallbacks are shared across windows. Glyph colors are returned as straight sRGB.
use super::*;
use swash::scale::{StrikeWith, image::Content};

#[derive(Debug, Clone)]
pub struct ColorGlyph {
    pub width: u32,
    pub height: u32,
    pub left_px: i32,
    pub top_px: i32,
    pub rgba: Vec<u8>,
}

impl TextShapingEngine {
    /// Only the v0 paint model can be encoded as flat GPU vector layers.
    pub fn needs_color_tile(&self, index: usize) -> bool {
        self.fonts
            .get(index)
            .is_some_and(|f| f.has_svg || f.has_colr_v1 || !f.has_color_outlines)
    }
    pub fn has_color_glyph(&self, font_index: usize, glyph_id: u32) -> bool {
        let Some(f) = self.fonts.get(font_index) else {
            return false;
        };
        if !f.color || glyph_id == 0 || glyph_id > u16::MAX as u32 {
            return false;
        }
        let Ok(face) = ttf_parser::Face::parse(&f.data, f.face_index) else {
            return false;
        };
        let id = ttf_parser::GlyphId(glyph_id as u16);
        #[cfg(feature = "svg")]
        if f.has_svg && face.glyph_svg_image(id).is_some() {
            return true;
        }
        face.is_color_glyph(id) || face.glyph_raster_image(id, 64).is_some()
    }
    pub fn rasterize_color_rgba(
        &self,
        font_index: usize,
        glyph_id: u32,
        physical_px: f32,
        weight: u16,
    ) -> Option<ColorGlyph> {
        if !physical_px.is_finite()
            || !(0.0..=512.).contains(&physical_px)
            || physical_px == 0.
            || !self.has_color_glyph(font_index, glyph_id)
        {
            return None;
        }
        let f = self.fonts.get(font_index)?;
        #[cfg(feature = "svg")]
        if f.has_svg {
            let face = ttf_parser::Face::parse(&f.data, f.face_index).ok()?;
            if let Some(doc) = face.glyph_svg_image(ttf_parser::GlyphId(glyph_id as u16))
                && let Some(tile) = super::svg::render(
                    doc.data,
                    glyph_id,
                    face.units_per_em(),
                    physical_px,
                    doc.start_glyph_id == doc.end_glyph_id,
                )
            {
                return Some(tile);
            }
        }
        if f.has_colr_v1 {
            if let Some(image) = super::colr::render(f, glyph_id as u16, physical_px, weight) {
                return Some(image);
            }
        }
        let font = swash::FontRef {
            data: &f.data,
            offset: f.swash_offset,
            key: f.swash_key,
        };
        thread_local! {static SCALE:std::cell::RefCell<ScaleContext> = std::cell::RefCell::new(ScaleContext::new());}
        SCALE.with(|ctx| {
            let mut ctx = ctx.try_borrow_mut().ok()?;
            let mut scaler = ctx
                .builder(font)
                .size(physical_px)
                .variations(f.coordinates(weight))
                .build();
            let sources = [
                Source::ColorOutline(f.instance.palette),
                Source::ColorBitmap(StrikeWith::BestFit),
            ];
            let img = Render::new(&sources).render(&mut scaler, glyph_id as u16)?;
            let (w, h) = (img.placement.width, img.placement.height);
            let mut rgba = img.data;
            if img.content != Content::Color
                || w == 0
                || h == 0
                || w > 2048
                || h > 2048
                || rgba.len() != w as usize * h as usize * 4
                || !rgba.chunks_exact(4).any(|p| p[3] > 0)
            {
                return None;
            }
            // swash composites outline layers into a premultiplied buffer. PNG strikes
            // are already straight alpha, including when resized by the bitmap scaler.
            if matches!(img.source, Source::ColorOutline(_)) {
                for p in rgba.chunks_exact_mut(4) {
                    let a = p[3] as u32;
                    if a > 0 && a < 255 {
                        for c in &mut p[..3] {
                            *c = ((u32::from(*c) * 255 + a / 2) / a).min(255) as u8;
                        }
                    }
                }
            }
            Some(ColorGlyph {
                width: w,
                height: h,
                left_px: img.placement.left,
                top_px: img.placement.top,
                rgba,
            })
        })
    }

    // Android ships different file names across OS versions and vendors. Keep
    // at most one regular face per script and share the resulting sources
    // across windows. A failed decoder must not suppress the next candidate.
    #[cfg(target_os = "android")]
    fn install_android_script_fonts(&mut self) {
        for script in [
            "Arabic",
            "Hebrew",
            "Devanagari",
            "Bengali",
            "Tamil",
            "Telugu",
            "Malayalam",
            "Kannada",
            "Gurmukhi",
            "Gujarati",
            "Oriya",
            "Sinhala",
            "Thai",
            "Khmer",
            "Myanmar",
            "Lao",
            "Armenian",
            "Georgian",
            "Ethiopic",
            "Tibetan",
            "Syriac",
            "Thaana",
            "Mongolian",
        ] {
            let prefixes: &[&str] = match script {
                "Arabic" => &["NotoSans", "NotoNaskh"],
                "Tibetan" => &["NotoSans", "NotoSerif"],
                _ => &["NotoSans"],
            };
            'search: for prefix in prefixes {
                let name = format!("{prefix}{script}");
                for suffix in [
                    "-Regular.ttf",
                    "-VF.ttf",
                    "-Regular.otf",
                    "UI-Regular.ttf",
                    "UI-VF.ttf",
                ] {
                    let path = Path::new("/system/fonts").join(format!("{name}{suffix}"));
                    let Ok(bytes) = super::font_pack::bounded(&path, 16 * 1024 * 1024) else {
                        continue;
                    };
                    if self
                        .add_font_bytes_styled(&name, bytes, 0, FontFamilyKind::Ui, 400, true)
                        .is_ok()
                    {
                        break 'search;
                    }
                }
            }
        }
    }

    /// Use the platform collection only after the host has installed its preferred faces.
    /// A font pack can be used independently on sandboxed or web targets.
    pub fn install_platform_fallbacks(&mut self) -> usize {
        static PLATFORM: std::sync::OnceLock<Vec<Arc<FontSource>>> = std::sync::OnceLock::new();
        let fonts = PLATFORM.get_or_init(|| {
            let mut engine = Self::new_empty();
            let mut load = |root: &Path, entries: &[(&str, &str)]| {
                for &(name, path) in entries {
                    let file = root.join(path);
                    // The system sbix collection on macOS exceeds 180 MiB. Never
                    // apply this exception to caller-supplied font packs.
                    let limit = if name == "AppleColorEmoji" { 256 } else { 64 };
                    let Ok(bytes) = super::font_pack::bounded(&file, limit * 1024 * 1024) else {
                        continue;
                    };
                    if name == "SystemCJK" {
                        engine.add_system_cjk_faces(bytes);
                        continue;
                    }
                    let _ =
                        engine.add_font_bytes_styled(name, bytes, 0, FontFamilyKind::Ui, 400, true);
                }
            };
            #[cfg(target_os = "windows")]
            load(
                &PathBuf::from(std::env::var_os("WINDIR").unwrap_or_else(|| "C:/Windows".into()))
                    .join("Fonts"),
                &[
                    ("SegoeUIEmoji", "seguiemj.ttf"),
                    ("SegoeUISymbol", "seguisym.ttf"),
                    ("SegoeUI", "segoeui.ttf"),
                    ("Nirmala", "Nirmala.ttc"),
                    ("Leelawadee", "LeelawUI.ttf"),
                    ("Myanmar", "mmrtext.ttf"),
                    ("Ebrima", "ebrima.ttf"),
                    ("Himalaya", "himalaya.ttf"),
                    ("Mongolian", "monbaiti.ttf"),
                    ("NotoSansArabic", "NotoSansArabic-Regular.ttf"),
                    ("Tahoma", "tahoma.ttf"),
                    ("YaHei", "msyh.ttc"),
                    ("SimSun-ExtB", "simsunb.ttf"),
                    ("SimSun-ExtG", "SimsunExtG.ttf"),
                    ("MalgunGothic", "malgun.ttf"),
                    ("YuGothic", "YuGothR.ttc"),
                    ("JhengHei", "msjh.ttc"),
                ],
            );
            #[cfg(any(target_os = "macos", target_os = "ios"))]
            load(
                Path::new("/System/Library/Fonts"),
                &[
                    ("AppleColorEmoji", "Apple Color Emoji.ttc"),
                    ("AppleSymbols", "Apple Symbols.ttf"),
                    ("SystemCJK", "PingFang.ttc"),
                    ("Geeza", "GeezaPro.ttc"),
                    ("GeezaLegacy", "Geeza Pro.ttc"),
                    ("Kohinoor", "Kohinoor.ttc"),
                ],
            );
            #[cfg(target_os = "android")]
            {
                let root = Path::new("/system/fonts");
                load(
                    root,
                    &[
                        ("NotoColorEmoji", "NotoColorEmoji.ttf"),
                        ("SystemCJK", "NotoSansCJK-Regular.ttc"),
                    ],
                );
            }
            #[cfg(target_os = "linux")]
            for path in [
                "/usr/share/fonts/truetype/noto",
                "/usr/share/fonts/opentype/noto",
                "/usr/share/fonts/truetype/dejavu",
            ] {
                load(
                    Path::new(path),
                    &[
                        ("NotoColorEmoji", "NotoColorEmoji.ttf"),
                        ("NotoSansSymbols", "NotoSansSymbols2-Regular.ttf"),
                        ("NotoSansArabic", "NotoSansArabic-Regular.ttf"),
                        ("NotoNaskhArabic", "NotoNaskhArabic-Regular.ttf"),
                        ("NotoSansHebrew", "NotoSansHebrew-Regular.ttf"),
                        ("NotoSansDevanagari", "NotoSansDevanagari-Regular.ttf"),
                        ("NotoSansBengali", "NotoSansBengali-Regular.ttf"),
                        ("NotoSansTamil", "NotoSansTamil-Regular.ttf"),
                        ("NotoSansThai", "NotoSansThai-Regular.ttf"),
                        ("NotoSansKhmer", "NotoSansKhmer-Regular.ttf"),
                        ("DejaVuSans", "DejaVuSans.ttf"),
                        ("SystemCJK", "NotoSansCJK-Regular.ttc"),
                    ],
                );
            }
            let _ = &mut load;
            #[cfg(target_os = "android")]
            {
                super::android_fonts::install(&mut engine);
                engine.install_android_script_fonts();
            }
            // Segoe UI Emoji exposes regional indicators but lacks many flag ligatures.
            // Leave user and system faces first when they have a complete color sequence.
            let _ = engine.add_font_bytes_styled(
                "NotoColorEmojiFlags",
                include_bytes!("NotoColorEmoji-flagsonly.ttf").to_vec(),
                0,
                FontFamilyKind::Ui,
                400,
                true,
            );
            engine.fonts.into_iter().map(|f| f.source).collect()
        });
        let old = self.fonts.len();
        for font in fonts {
            if !self.fonts.iter().any(|f| {
                f.name == font.name || (f.face_index == font.face_index && f.data == font.data)
            }) {
                self.fonts.push(LoadedFont::from_source(font.clone()));
            }
        }
        if self.fonts.len() != old {
            self.font_revision = next_font_revision();
            self.resolve_cache
                .write()
                .unwrap_or_else(|e| e.into_inner())
                .clear();
            self.shape_cache
                .write()
                .unwrap_or_else(|e| e.into_inner())
                .clear();
        }
        self.fonts.len() - old
    }
}

/// Upstream license for the unmodified Google Noto Emoji flag font.
/// Font copyright and license metadata also remain embedded in the TTF.
pub const NOTO_FLAGS_LICENSE: &str = include_str!("NotoColorEmoji-LICENSE.txt");
