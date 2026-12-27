//! Componentized Runtime `UiDynamicAtlas` (`UI2-04`):
//! 2048×2048 shelf/skyline rect-packed GPU texture atlas with 1px extruded gutter padding
//! (zero bilinear bleed) and deterministic LRU eviction.
//! Allows 64–134+ dynamically loaded icons, badges, and thumbnails to collapse into **1 DrawCall**!

use crate::next_atlas_upload_version;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, hash_map::DefaultHasher};
use std::hash::{Hash, Hasher};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct AtlasRectEntry {
    /// Pixel origin `[x, y]` of the interior image inside the atlas (excluding 1px extruded gutter).
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
    /// Exact 0.5-texel-safe UVs `[u0, v0, u1, v1]` inside the atlas.
    pub uv: [f32; 4],
    pub last_used_frame: u64,
}

#[derive(Clone, Copy, Debug)]
struct ShelfRow {
    y: u32,
    height: u32,
    x_cursor: u32,
}

#[derive(Clone, Debug)]
struct StoredIconPixels {
    content_key: u64,
    width: u32,
    height: u32,
    rgba: Vec<u8>,
}

/// CPU-managed + GPU-synced 2048×2048 Dynamic Icon/Thumbnail Atlas with Shelf Rect-Packing & LRU Eviction.
pub struct UiDynamicAtlas {
    pub width: u32,
    pub height: u32,
    pub rgba_pixels: crate::AtlasPixels,
    pub dirty_version: u64,
    pub eviction_count: u64,
    shelves: Vec<ShelfRow>,
    next_shelf_y: u32,
    entries: HashMap<String, AtlasRectEntry>,
    /// Preserved icon pixel data for clean defragmenting repack on LRU eviction.
    backing_pixels: HashMap<String, StoredIconPixels>,
}

impl UiDynamicAtlas {
    pub fn new(dim: u32) -> Self {
        let d = dim.max(128);
        Self {
            width: d,
            height: d,
            rgba_pixels: crate::AtlasPixels::new((d as usize) * (d as usize) * 4),
            dirty_version: next_atlas_upload_version(),
            eviction_count: 0,
            shelves: Vec::new(),
            next_shelf_y: 0,
            entries: HashMap::new(),
            backing_pixels: HashMap::new(),
        }
    }

    pub fn resident_count(&self) -> usize {
        self.entries.len()
    }

    pub fn contains(&self, key: &str) -> bool {
        self.entries.contains_key(key)
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.backing_pixels.clear();
        self.shelves.clear();
        self.next_shelf_y = 0;
        self.rgba_pixels.reset();
        self.dirty_version = next_atlas_upload_version();
    }

    /// Touches LRU timestamp and returns the resident UV rect for `key`.
    pub fn get_and_touch(&mut self, key: &str, frame_index: u64) -> Option<AtlasRectEntry> {
        if let Some(e) = self.entries.get_mut(key) {
            e.last_used_frame = frame_index;
            return Some(*e);
        }
        None
    }

    pub fn get(&self, key: &str) -> Option<AtlasRectEntry> {
        self.entries.get(key).copied()
    }

    /// Identifies sampled pixels independently of atlas packing and LRU timestamps.
    pub(crate) fn content_key(&self, key: &str) -> Option<u64> {
        self.backing_pixels
            .get(key)
            .map(|pixels| pixels.content_key)
    }

    /// Packs an RGBA8 image into the dynamic atlas using best-fit shelf packing with 1px extruded gutter.
    /// Automatically evicts least-recently-used entries and repacks cleanly when the atlas fills up!
    pub fn insert_rgba(
        &mut self,
        key: impl Into<String>,
        w: u32,
        h: u32,
        rgba: &[u8],
        frame_index: u64,
    ) -> Result<AtlasRectEntry, String> {
        let key_s = key.into();
        let expected = (w as usize) * (h as usize) * 4;
        if w == 0 || h == 0 || rgba.len() < expected {
            return Err(format!(
                "invalid atlas image '{key_s}' {w}x{h} len={}",
                rgba.len()
            ));
        }
        let mut hasher = DefaultHasher::new();
        (w, h, &rgba[..expected]).hash(&mut hasher);
        let content_key = hasher.finish();
        let padded_w = w + 2;
        let padded_h = h + 2;
        if padded_w > self.width || padded_h > self.height {
            return Err(format!(
                "icon '{key_s}' ({w}x{h}) exceeds UiDynamicAtlas dim {}x{}",
                self.width, self.height
            ));
        }

        // Fast overwrite in-place when same key & dimensions already resident!
        if let Some(existing) = self.entries.get_mut(&key_s) {
            if existing.width == w && existing.height == h {
                let (ix, iy) = (existing.x, existing.y);
                existing.last_used_frame = frame_index;
                let entry_copy = *existing;
                self.blit_with_extruded_border(ix, iy, w, h, &rgba[..expected]);
                self.backing_pixels.insert(
                    key_s,
                    StoredIconPixels {
                        content_key,
                        width: w,
                        height: h,
                        rgba: rgba[..expected].to_vec(),
                    },
                );
                self.dirty_version = next_atlas_upload_version();
                return Ok(entry_copy);
            }
        }

        // Remove stale entry with different size if present
        self.entries.remove(&key_s);
        self.backing_pixels.remove(&key_s);

        let pos = match self.allocate_shelf_rect(padded_w, padded_h) {
            Some(p) => p,
            None => {
                // Atlas full: evict oldest LRU entries (at least 25% or enough area) and compact!
                self.evict_lru_and_repack(padded_w, padded_h, frame_index);
                self.allocate_shelf_rect(padded_w, padded_h)
                    .ok_or_else(|| {
                        format!(
                            "UiDynamicAtlas failed to fit '{key_s}' ({w}x{h}) after LRU eviction"
                        )
                    })?
            }
        };

        let ix = pos.0 + 1;
        let iy = pos.1 + 1;
        self.blit_with_extruded_border(ix, iy, w, h, &rgba[..expected]);

        let inv_w = 1.0 / self.width as f32;
        let inv_h = 1.0 / self.height as f32;
        let entry = AtlasRectEntry {
            x: ix,
            y: iy,
            width: w,
            height: h,
            uv: [
                (ix as f32 + 0.5) * inv_w,
                (iy as f32 + 0.5) * inv_h,
                ((ix + w) as f32 - 0.5) * inv_w,
                ((iy + h) as f32 - 0.5) * inv_h,
            ],
            last_used_frame: frame_index,
        };
        self.entries.insert(key_s.clone(), entry);
        self.backing_pixels.insert(
            key_s,
            StoredIconPixels {
                content_key,
                width: w,
                height: h,
                rgba: rgba[..expected].to_vec(),
            },
        );
        self.dirty_version = next_atlas_upload_version();
        Ok(entry)
    }

    pub fn occupancy_ratio(&self) -> f32 {
        let used: u64 = self
            .entries
            .values()
            .map(|e| (e.width as u64 + 2) * (e.height as u64 + 2))
            .sum();
        let total = (self.width as u64) * (self.height as u64);
        if total == 0 {
            0.0
        } else {
            used as f32 / total as f32
        }
    }

    fn allocate_shelf_rect(&mut self, padded_w: u32, padded_h: u32) -> Option<(u32, u32)> {
        // Best-height-fit shelf selection (minimizes wasted vertical slack)
        let mut best_idx: Option<usize> = None;
        let mut best_waste = u32::MAX;
        for (i, shelf) in self.shelves.iter().enumerate() {
            if shelf.height >= padded_h && shelf.x_cursor + padded_w <= self.width {
                let waste = shelf.height - padded_h;
                if waste < best_waste && waste <= 24 {
                    best_waste = waste;
                    best_idx = Some(i);
                }
            }
        }
        if let Some(i) = best_idx {
            let s = &mut self.shelves[i];
            let pos = (s.x_cursor, s.y);
            s.x_cursor += padded_w;
            return Some(pos);
        }
        // Open a new shelf row if vertical space permits
        if self.next_shelf_y + padded_h <= self.height {
            let y = self.next_shelf_y;
            self.shelves.push(ShelfRow {
                y,
                height: padded_h,
                x_cursor: padded_w,
            });
            self.next_shelf_y += padded_h;
            return Some((0, y));
        }
        // Last resort: any shelf that fits regardless of slack
        for shelf in &mut self.shelves {
            if shelf.height >= padded_h && shelf.x_cursor + padded_w <= self.width {
                let pos = (shelf.x_cursor, shelf.y);
                shelf.x_cursor += padded_w;
                return Some(pos);
            }
        }
        None
    }

    fn evict_lru_and_repack(&mut self, needed_w: u32, needed_h: u32, current_frame: u64) {
        if self.entries.is_empty() {
            return;
        }
        let mut ordered: Vec<(String, u64, u32)> = self
            .entries
            .iter()
            .map(|(k, e)| (k.clone(), e.last_used_frame, (e.width + 2) * (e.height + 2)))
            .collect();
        // Oldest LRU first!
        ordered.sort_by_key(|&(_, f, _)| f);

        let target_drop_count = (ordered.len() / 4).max(1);
        let needed_area = (needed_w * needed_h).max(1) * 2;
        let mut dropped_area = 0u32;
        let mut dropped_cnt = 0usize;
        for (k, last_f, area) in ordered {
            if dropped_cnt >= target_drop_count && dropped_area >= needed_area {
                break;
            }
            // Prefer evicting items not used on the exact current frame, unless atlas is completely saturated
            if last_f == current_frame && dropped_cnt > 0 && dropped_area >= needed_area / 2 {
                break;
            }
            self.entries.remove(&k);
            self.backing_pixels.remove(&k);
            dropped_area += area;
            dropped_cnt += 1;
            self.eviction_count += 1;
        }

        // Defragment & repack surviving live entries sorted by height descending (optimal shelf density!)
        let mut survivors: Vec<(String, u64, StoredIconPixels)> = self
            .entries
            .drain()
            .filter_map(|(k, e)| {
                self.backing_pixels
                    .remove(&k)
                    .map(|px| (k, e.last_used_frame, px))
            })
            .collect();
        survivors.sort_by(|a, b| b.2.height.cmp(&a.2.height));

        self.shelves.clear();
        self.next_shelf_y = 0;
        self.rgba_pixels.fill(0);

        let inv_w = 1.0 / self.width as f32;
        let inv_h = 1.0 / self.height as f32;
        for (k, last_f, px) in survivors {
            if let Some((gx, gy)) = self.allocate_shelf_rect(px.width + 2, px.height + 2) {
                let ix = gx + 1;
                let iy = gy + 1;
                self.blit_with_extruded_border(ix, iy, px.width, px.height, &px.rgba);
                self.entries.insert(
                    k.clone(),
                    AtlasRectEntry {
                        x: ix,
                        y: iy,
                        width: px.width,
                        height: px.height,
                        uv: [
                            (ix as f32 + 0.5) * inv_w,
                            (iy as f32 + 0.5) * inv_h,
                            ((ix + px.width) as f32 - 0.5) * inv_w,
                            ((iy + px.height) as f32 - 0.5) * inv_h,
                        ],
                        last_used_frame: last_f,
                    },
                );
                self.backing_pixels.insert(k, px);
            } else {
                self.eviction_count += 1;
            }
        }
        self.dirty_version = next_atlas_upload_version();
    }

    fn blit_with_extruded_border(&mut self, ix: u32, iy: u32, w: u32, h: u32, rgba: &[u8]) {
        let aw = self.width as usize;
        let row_bytes = (w as usize) * 4;
        for ty in 0..h {
            let src_row = (ty as usize) * row_bytes;
            let dst_row = (((iy + ty) as usize) * aw + ix as usize) * 4;
            self.rgba_pixels[dst_row..dst_row + row_bytes]
                .copy_from_slice(&rgba[src_row..src_row + row_bytes]);
            // Extrude 1px left & right borders
            let dst_l = dst_row - 4;
            self.rgba_pixels[dst_l..dst_l + 4].copy_from_slice(&rgba[src_row..src_row + 4]);
            let dst_r = dst_row + row_bytes;
            self.rgba_pixels[dst_r..dst_r + 4]
                .copy_from_slice(&rgba[src_row + row_bytes - 4..src_row + row_bytes]);
        }
        // Extrude 1px top & bottom rows (including corners)
        let copy_span = ((w + 2) as usize) * 4;
        let first_dst = ((iy as usize) * aw + (ix - 1) as usize) * 4;
        let top_dst = (((iy - 1) as usize) * aw + (ix - 1) as usize) * 4;
        let last_dst = (((iy + h - 1) as usize) * aw + (ix - 1) as usize) * 4;
        let bot_dst = (((iy + h) as usize) * aw + (ix - 1) as usize) * 4;
        let top_buf = self.rgba_pixels[first_dst..first_dst + copy_span].to_vec();
        self.rgba_pixels[top_dst..top_dst + copy_span].copy_from_slice(&top_buf);
        let bot_buf = self.rgba_pixels[last_dst..last_dst + copy_span].to_vec();
        self.rgba_pixels[bot_dst..bot_dst + copy_span].copy_from_slice(&bot_buf);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dynamic_atlas_packs_128_icons_and_evicts_lru_cleanly() {
        let mut atlas = UiDynamicAtlas::new(2048);
        let tile = vec![200u8; 64 * 64 * 4];
        for i in 0..128 {
            let e = atlas
                .insert_rgba(format!("icon_{i:03}"), 64, 64, &tile, 1)
                .unwrap();
            assert_eq!(e.width, 64);
            assert!(e.uv[2] > e.uv[0] && e.uv[3] > e.uv[1]);
        }
        assert_eq!(atlas.resident_count(), 128);
        assert_eq!(atlas.eviction_count, 0);

        // Small 256x256 atlas triggers deterministic LRU eviction on overflow
        let mut small = UiDynamicAtlas::new(256);
        let t64 = vec![128u8; 64 * 64 * 4];
        for i in 0..20u64 {
            small
                .insert_rgba(format!("k_{i}"), 64, 64, &t64, i + 1)
                .unwrap();
        }
        assert!(
            small.eviction_count > 0,
            "LRU eviction must reclaim space cleanly"
        );
        assert!(
            small.contains("k_19"),
            "most recently inserted icon must survive"
        );
        assert!(
            !small.contains("k_0"),
            "oldest LRU icon must be evicted first"
        );
    }
}
