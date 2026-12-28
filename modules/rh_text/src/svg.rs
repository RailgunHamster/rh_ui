//! OpenType SVG tiles. Keep the accepted document profile intentionally resource-free.
use super::ColorGlyph;
use resvg::{tiny_skia, usvg};
use std::io::Read;

const MAX_XML: usize = 512 * 1024;

fn document(data: &[u8], id: u32, single: bool) -> Option<String> {
    if data.len() > MAX_XML {
        return None;
    }
    let mut xml = String::new();
    if data.starts_with(&[31, 139]) {
        flate2::read::GzDecoder::new(data)
            .take(MAX_XML as u64 + 1)
            .read_to_string(&mut xml)
            .ok()?;
        if xml.len() > MAX_XML {
            return None;
        }
    } else {
        xml.push_str(std::str::from_utf8(data).ok()?);
    }
    let doc = roxmltree::Document::parse_with_options(
        &xml,
        roxmltree::ParsingOptions {
            allow_dtd: false,
            nodes_limit: 4096,
            ..Default::default()
        },
    )
    .ok()?;
    let root = doc.root_element();
    if !root.has_tag_name("svg") {
        return None;
    }
    let mut targets = std::collections::HashMap::new();
    for node in doc.descendants().filter(|n| n.is_element()) {
        if node.ancestors().take(34).count() > 32
            || !matches!(
                node.tag_name().name(),
                "svg"
                    | "defs"
                    | "g"
                    | "path"
                    | "circle"
                    | "ellipse"
                    | "rect"
                    | "line"
                    | "polyline"
                    | "polygon"
                    | "linearGradient"
                    | "radialGradient"
                    | "stop"
                    | "use"
                    | "title"
                    | "desc"
            )
        {
            return None;
        }
        if let Some(name) = node.attribute("id")
            && targets.insert(name, node).is_some()
        {
            return None;
        }
        for attr in node.attributes() {
            if attr.name().starts_with("on") || attr.name() == "base" {
                return None;
            }
            if attr.name() == "href"
                && (!node.has_tag_name("use") || !attr.value().starts_with('#'))
            {
                return None;
            }
        }
    }
    let mut bytes = xml.len();
    for node in doc.descendants().filter(|n| n.has_tag_name("use")) {
        for attr in node.attributes().filter(|a| a.name() == "href") {
            let dest = targets.get(attr.value().strip_prefix('#')?)?;
            if !matches!(
                dest.tag_name().name(),
                "path" | "circle" | "ellipse" | "rect" | "line" | "polyline" | "polygon"
            ) || dest.children().any(|n| n.is_element())
            {
                return None;
            }
            bytes += dest.range().len();
            if bytes > 2 * MAX_XML {
                return None;
            }
        }
    }
    // Preserve the root transform and the shared defs but never paint neighboring glyphs.
    let name = format!("glyph{id}");
    if let Some(&target) = targets.get(name.as_str()) {
        let mut remove = Vec::new();
        for parent in target.ancestors().skip(1).filter(|n| n.is_element()) {
            for sibling in parent.children().filter(|n| n.is_element()) {
                if !sibling.has_tag_name("defs") && !target.ancestors().any(|a| a == sibling) {
                    remove.push(sibling.range());
                }
            }
        }
        remove.sort_unstable_by_key(|r| r.start);
        let mut filtered = String::new();
        let mut pos = 0;
        for range in remove {
            filtered.push_str(xml.get(pos..range.start)?);
            pos = range.end;
        }
        filtered.push_str(xml.get(pos..)?);
        Some(filtered)
    } else if single
        && !targets.keys().any(|s| {
            s.strip_prefix("glyph")
                .is_some_and(|n| n.parse::<u32>().is_ok())
        })
    {
        Some(xml)
    } else {
        None
    }
}

pub(super) fn render(data: &[u8], id: u32, em: u16, px: f32, single: bool) -> Option<ColorGlyph> {
    let xml = document(data, id, single)?;
    let mut options = usvg::Options::default();
    options.default_size = usvg::Size::from_wh(em as f32, em as f32)?;
    options.image_href_resolver.resolve_data = Box::new(|_, _, _| None);
    options.image_href_resolver.resolve_string = Box::new(|_, _| None);
    let tree = usvg::Tree::from_str(&xml, &options).ok()?;
    let b = tree.root().abs_layer_bounding_box();
    let scale = px / f32::from(em);
    let (left, top) = ((b.x() * scale).floor(), (b.y() * scale).floor());
    if left.abs() > 4096.0 || top.abs() > 4096.0 {
        return None;
    }
    let (width, height) = (
        ((b.right() * scale).ceil() - left) as u32,
        ((b.bottom() * scale).ceil() - top) as u32,
    );
    if width > 2048 || height > 2048 || width.saturating_mul(height) > 1_048_576 {
        return None;
    }
    let mut image = tiny_skia::Pixmap::new(width, height)?;
    let tx = tiny_skia::Transform::from_row(scale, 0., 0., scale, -left, -top);
    resvg::render(&tree, tx, &mut image.as_mut());
    if !image.pixels().iter().any(|p| p.alpha() != 0) {
        return None;
    }
    let mut rgba = Vec::with_capacity(image.data().len());
    for p in image.pixels() {
        let c = p.demultiply();
        rgba.extend_from_slice(&[c.red(), c.green(), c.blue(), c.alpha()]);
    }
    Some(ColorGlyph {
        width,
        height,
        left_px: left as i32,
        top_px: -top as i32,
        rgba,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    const DOC: &[u8]=br##"<svg xmlns="http://www.w3.org/2000/svg">
      <defs><path id="cell" d="M0 -800h500v500h-500z"/></defs>
      <g id="glyph7" transform="translate(100 0)"><use href="#cell" fill="#ff0000" opacity=".5"/></g>
      <rect id="glyph8" y="-1000" width="1000" height="1000" fill="#0000ff"/>
      </svg>"##;
    #[test]
    fn shared_document_offsets_straight_alpha_and_gzip() {
        use std::io::Write;
        let mut z = flate2::write::GzEncoder::new(Vec::new(), Default::default());
        z.write_all(DOC).unwrap();
        let z = z.finish().unwrap();
        for data in [DOC, z.as_slice()] {
            let a = render(data, 7, 1000, 40., false).unwrap();
            assert_eq!((a.left_px, a.top_px, a.width, a.height), (4, 32, 20, 20));
            assert_eq!(&a.rgba[..3], &[255, 0, 0]);
            assert!((127..=128).contains(&a.rgba[3]));
            let b = render(data, 8, 1000, 80., false).unwrap();
            assert_eq!((b.width, b.height), (80, 80));
            assert_eq!(&b.rgba[..4], &[0, 0, 255, 255]);
            assert!(render(data, 9, 1000, 40., false).is_none());
        }
    }
    #[test]
    fn rejects_unbounded_or_external_documents() {
        for bad in [
            "<script/>",
            "<image href='x'/>",
            "<use href='file:///x'/>",
            "<use id='a' href='#a'/>",
            "<rect width='100000000' height='1000000'/>",
            "<filter/>",
            "<text>x</text>",
        ] {
            let xml = format!("<svg xmlns='http://www.w3.org/2000/svg'>{bad}</svg>");
            assert!(
                render(xml.as_bytes(), 1, 1000, 40., true).is_none(),
                "{bad}"
            );
        }
        assert!(document(&vec![0; MAX_XML + 1], 1, true).is_none());
        assert!(document(&[31, 139, 1], 1, true).is_none());
    }
}
#[test]
fn sfnt_svg_table_drives_the_real_color_path() {
    use super::{FontFamilyKind, FontInstance, TextShapingEngine};
    // Rebuild the test face's directory in memory. Keep the cmap and metrics, replacing
    // any existing color tables so a bitmap cannot accidentally satisfy the assertion.
    let original = include_bytes!("NotoColorEmoji-flagsonly.ttf");
    let mut tabs = std::collections::BTreeMap::<[u8; 4], Vec<u8>>::new();
    let n = u16::from_be_bytes(original[4..6].try_into().unwrap()) as usize;
    for entry in original[12..12 + 16 * n].chunks_exact(16) {
        let tag = entry[..4].try_into().unwrap();
        if [*b"CBDT", *b"CBLC", *b"COLR", *b"CPAL", *b"sbix"].contains(&tag) {
            continue;
        }
        let u = |i| u32::from_be_bytes(entry[i..i + 4].try_into().unwrap()) as usize;
        tabs.insert(tag, original[u(8)..u(8) + u(12)].to_vec());
    }
    let xml=br##"<svg xmlns="http://www.w3.org/2000/svg"><rect id="glyph1" x="0" y="-800" width="500" height="600" fill="#1583de"/></svg>"##;
    let mut svg = vec![0, 0, 0, 0, 0, 10, 0, 0, 0, 0, 0, 1, 0, 1, 0, 1, 0, 0, 0, 14];
    svg.extend_from_slice(&(xml.len() as u32).to_be_bytes());
    svg.extend_from_slice(xml);
    tabs.insert(*b"SVG ", svg);
    let mut data = original[..12].to_vec();
    data[4..6].copy_from_slice(&(tabs.len() as u16).to_be_bytes());
    data.resize(12 + tabs.len() * 16, 0);
    for (i, (tag, bytes)) in tabs.into_iter().enumerate() {
        let off = 12 + 16 * i;
        let start = data.len() as u32;
        data[off..off + 4].copy_from_slice(&tag);
        data[off + 8..off + 12].copy_from_slice(&start.to_be_bytes());
        data[off + 12..off + 16].copy_from_slice(&(bytes.len() as u32).to_be_bytes());
        data.extend_from_slice(&bytes);
        data.resize(data.len().next_multiple_of(4), 0);
    }
    let mut e = TextShapingEngine::new_empty();
    e.register_font(
        "test-svg",
        data,
        0,
        FontFamilyKind::Ui,
        400,
        FontInstance::default(),
    )
    .unwrap();
    assert!(e.has_color_glyph(0, 1));
    assert!(e.needs_color_tile(0));
    let tile = e.rasterize_color_rgba(0, 1, 32., 400).unwrap();
    assert!(tile.rgba.chunks_exact(4).any(|p| p == [21, 131, 222, 255]));
    assert!(!e.has_color_glyph(0, 2));
}
