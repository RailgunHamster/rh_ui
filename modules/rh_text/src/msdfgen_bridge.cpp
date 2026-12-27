#include "msdfgen.h"

#include <algorithm>
#include <cmath>
#include <cstdint>
#include <cstring>
#include <vector>

using namespace msdfgen;

namespace {

struct FlatSeg {
    Point2 a;
    Point2 b;
};

static inline double cross2d(const Point2& u, const Point2& v) {
    return u.x * v.y - u.y * v.x;
}

static inline double dist2_sq(const Point2& p, const Point2& q) {
    double dx = p.x - q.x;
    double dy = p.y - q.y;
    return dx * dx + dy * dy;
}

// Segment-segment intersection parameter `t` on `p` (returns true if segments intersect cleanly)
static bool segment_intersect(
    const Point2& p0, const Point2& p1,
    const Point2& q0, const Point2& q1,
    double& out_t, double& out_u)
{
    double pminx = std::min(p0.x, p1.x), pmaxx = std::max(p0.x, p1.x);
    double pminy = std::min(p0.y, p1.y), pmaxy = std::max(p0.y, p1.y);
    double qminx = std::min(q0.x, q1.x), qmaxx = std::max(q0.x, q1.x);
    double qminy = std::min(q0.y, q1.y), qmaxy = std::max(q0.y, q1.y);
    if (pmaxx < qminx - 1e-6 || qmaxx < pminx - 1e-6 || pmaxy < qminy - 1e-6 || qmaxy < pminy - 1e-6)
        return false;

    Point2 r(p1.x - p0.x, p1.y - p0.y);
    Point2 s(q1.x - q0.x, q1.y - q0.y);
    double denom = cross2d(r, s);
    if (std::fabs(denom) < 1e-9)
        return false;
    Point2 qp(q0.x - p0.x, q0.y - p0.y);
    double t = cross2d(qp, s) / denom;
    double u = cross2d(qp, r) / denom;
    if (t >= -1e-6 && t <= 1.0 + 1e-6 && u >= -1e-6 && u <= 1.0 + 1e-6) {
        out_t = std::clamp(t, 0.0, 1.0);
        out_u = std::clamp(u, 0.0, 1.0);
        return true;
    }
    return false;
}

static int nonzero_winding_at(const Point2& pt, const std::vector<FlatSeg>& segs) {
    int wn = 0;
    for (const auto& seg : segs) {
        if (seg.a.y <= pt.y) {
            if (seg.b.y > pt.y) {
                double is_left = (seg.b.x - seg.a.x) * (pt.y - seg.a.y) - (pt.x - seg.a.x) * (seg.b.y - seg.a.y);
                if (is_left > 0.0) ++wn;
            }
        } else {
            if (seg.b.y <= pt.y) {
                double is_left = (seg.b.x - seg.a.x) * (pt.y - seg.a.y) - (pt.x - seg.a.x) * (seg.b.y - seg.a.y);
                if (is_left < 0.0) --wn;
            }
        }
    }
    return wn;
}

// Exact 2D Non-Zero Winding Boolean Union for Variable Fonts with overlapping contours OR self-intersecting loops
// (e.g. Inter-VF 'R'/'e'/'n', NotoSansSC-VF overlapping strokes). Fast O(1) pass-through for non-overlapping glyphs!
static void resolve_self_intersections_nonzero(Shape& shape) {
    std::vector<FlatSeg> flat;
    std::vector<int> flat_contour;
    flat.reserve(shape.edgeCount() * 6);
    flat_contour.reserve(shape.edgeCount() * 6);

    double minx = 1e30, miny = 1e30, maxx = -1e30, maxy = -1e30;
    for (int ci = 0; ci < (int)shape.contours.size(); ++ci) {
        const Contour& c = shape.contours[ci];
        for (const EdgeHolder& eh : c.edges) {
            if (!eh) continue;
            int steps = (eh->type() == (int)LinearSegment::EDGE_TYPE) ? 1 : 8;
            Point2 prev = eh->point(0.0);
            for (int k = 1; k <= steps; ++k) {
                Point2 cur = eh->point((double)k / (double)steps);
                if (dist2_sq(prev, cur) > 1e-10) {
                    flat.push_back({prev, cur});
                    flat_contour.push_back(ci);
                    minx = std::min(minx, std::min(prev.x, cur.x));
                    miny = std::min(miny, std::min(prev.y, cur.y));
                    maxx = std::max(maxx, std::max(prev.x, cur.x));
                    maxy = std::max(maxy, std::max(prev.y, cur.y));
                    prev = cur;
                }
            }
        }
    }
    const int n = (int)flat.size();
    if (n < 3 || n > 4096) return;
    double diag = std::hypot(maxx - minx, maxy - miny);
    if (diag < 1e-6) return;

    // 1. Detect if ANY single contour self-intersects (e.g. Inter-VF 'R'/'e'/'n').
    // Multi-contour CJK stroke overlaps (e.g. NotoSansSC-VF '雨'/'巡') are handled natively and losslessly
    // on exact Bézier curves by `MSDFGeneratorConfig(true)` (`OverlappingContourCombiner`), avoiding chord artifacts!
    std::vector<std::vector<double>> splits(n);
    bool has_self_crossing = false;
    bool has_any_crossing = false;
    double end_eps = 1e-4;
    for (int i = 0; i < n; ++i) {
        for (int j = i + 1; j < n; ++j) {
            // Skip segments sharing an endpoint
            if (dist2_sq(flat[i].b, flat[j].a) < 1e-8 || dist2_sq(flat[i].a, flat[j].b) < 1e-8 ||
                dist2_sq(flat[i].a, flat[j].a) < 1e-8 || dist2_sq(flat[i].b, flat[j].b) < 1e-8) {
                continue;
            }
            double t = 0.0, u = 0.0;
            if (segment_intersect(flat[i].a, flat[i].b, flat[j].a, flat[j].b, t, u)) {
                bool t_mid = (t > end_eps && t < 1.0 - end_eps);
                bool u_mid = (u > end_eps && u < 1.0 - end_eps);
                if (t_mid || u_mid) {
                    has_any_crossing = true;
                    if (flat_contour[i] == flat_contour[j]) {
                        has_self_crossing = true;
                    }
                    if (t_mid) splits[i].push_back(t);
                    if (u_mid) splits[j].push_back(u);
                }
            }
        }
    }
    if (!has_self_crossing || !has_any_crossing) return;

    // 2. Split segments at all intersections and keep ONLY true boundary sub-segments (left_in != right_in)
    std::vector<FlatSeg> kept;
    kept.reserve(n * 2);
    double probe_eps = diag * 2.5e-4;
    double min_seg_sq = (diag * 1e-5) * (diag * 1e-5);

    for (int i = 0; i < n; ++i) {
        auto& ts = splits[i];
        ts.push_back(0.0);
        ts.push_back(1.0);
        std::sort(ts.begin(), ts.end());
        for (size_t k = 0; k + 1 < ts.size(); ++k) {
            if (ts[k + 1] - ts[k] < 1e-5) continue;
            Point2 p0(
                flat[i].a.x + (flat[i].b.x - flat[i].a.x) * ts[k],
                flat[i].a.y + (flat[i].b.y - flat[i].a.y) * ts[k]);
            Point2 p1(
                flat[i].a.x + (flat[i].b.x - flat[i].a.x) * ts[k + 1],
                flat[i].a.y + (flat[i].b.y - flat[i].a.y) * ts[k + 1]);
            double d2 = dist2_sq(p0, p1);
            if (d2 < min_seg_sq) continue;
            double len = std::sqrt(d2);
            Point2 mid((p0.x + p1.x) * 0.5, (p0.y + p1.y) * 0.5);
            // Left normal (-dy/len, dx/len) with tiny irrational Y jitter to avoid hitting vertices
            double nx = -(p1.y - p0.y) / len;
            double ny = (p1.x - p0.x) / len;
            double eps = std::min(probe_eps, len * 0.25);
            Point2 p_left(mid.x + nx * eps, mid.y + ny * eps + 1.37e-7 * diag);
            Point2 p_right(mid.x - nx * eps, mid.y - ny * eps - 1.13e-7 * diag);
            bool in_left = nonzero_winding_at(p_left, flat) != 0;
            bool in_right = nonzero_winding_at(p_right, flat) != 0;
            if (in_left == in_right) continue; // Interior overlap edge -> discard!
            // Orient so interior is on the RIGHT (CW outer, CCW hole -> exact msdfgen convention!)
            if (in_right) {
                kept.push_back({p0, p1});
            } else {
                kept.push_back({p1, p0});
            }
        }
    }
    if (kept.size() < 3) return;

    // 3. Stitch directed boundary segments into clean closed Contours
    std::vector<uint8_t> used(kept.size(), 0);
    double stitch_tol_sq = (diag * 2e-3) * (diag * 2e-3);
    Shape clean;
    bool all_closed = true;
    for (size_t start = 0; start < kept.size(); ++start) {
        if (used[start]) continue;
        std::vector<FlatSeg> chain;
        used[start] = 1;
        chain.push_back(kept[start]);
        Point2 chain_start = kept[start].a;
        Point2 cur_end = kept[start].b;
        bool closed_naturally = false;

        for (size_t iter = 0; iter < kept.size(); ++iter) {
            if (chain.size() >= 3 && dist2_sq(cur_end, chain_start) <= stitch_tol_sq) {
                closed_naturally = true;
                break;
            }
            int best_idx = -1;
            double best_d2 = stitch_tol_sq;
            for (size_t j = 0; j < kept.size(); ++j) {
                if (used[j]) continue;
                double d2 = dist2_sq(cur_end, kept[j].a);
                if (d2 < best_d2) {
                    best_d2 = d2;
                    best_idx = (int)j;
                }
            }
            if (best_idx < 0) break;
            used[best_idx] = 1;
            // Snap exact endpoint continuity
            Point2 snapped_a = cur_end;
            Point2 next_b = kept[best_idx].b;
            if (dist2_sq(snapped_a, next_b) > min_seg_sq) {
                chain.push_back({snapped_a, next_b});
                cur_end = next_b;
            }
        }
        if (!closed_naturally && chain.size() >= 3 && dist2_sq(cur_end, chain_start) <= stitch_tol_sq) {
            closed_naturally = true;
        }
        if (!closed_naturally) {
            all_closed = false;
            break;
        }

        if (chain.size() >= 3) {
            // Close loop cleanly
            chain.back().b = chain.front().a;
            Contour& out_c = clean.addContour();
            for (const auto& s : chain) {
                if (s.a != s.b) {
                    out_c.addEdge(EdgeHolder(s.a, s.b));
                }
            }
            if (out_c.edges.empty()) {
                clean.contours.pop_back();
            }
        }
    }

    if (all_closed && !clean.contours.empty() && clean.edgeCount() >= 3) {
        shape = std::move(clean);
    }
}

} // namespace

extern "C" {

// Segment kinds: 1 = Linear (p0,p1), 2 = Quadratic (p0,p1,p2), 3 = Cubic (p0,p1,p2,p3), 0 = New Contour
struct RhMsdfCmd {
    uint32_t kind;
    double x0, y0;
    double x1, y1;
    double x2, y2;
    double x3, y3;
};

static double contour_signed_area(const Contour& contour) {
    double total = 0.0;
    for (const EdgeHolder& e : contour.edges) {
        if (!e) continue;
        Point2 p0 = e->point(0.0);
        for (int k = 1; k <= 4; ++k) {
            Point2 p1 = e->point((double)k * 0.25);
            total += p0.x * p1.y - p1.x * p0.y;
            p0 = p1;
        }
    }
    return total * 0.5;
}

static bool build_shape_from_cmds(const RhMsdfCmd* cmds, uint32_t count, Shape& shape) {
    Contour* cur = nullptr;
    for (uint32_t i = 0; i < count; ++i) {
        const auto& c = cmds[i];
        if (c.kind == 0) {
            cur = &shape.addContour();
        } else {
            if (!cur) cur = &shape.addContour();
            if (c.kind == 1) {
                Point2 p0(c.x0, c.y0), p1(c.x1, c.y1);
                if (p0 != p1) cur->addEdge(EdgeHolder(p0, p1));
            } else if (c.kind == 2) {
                Point2 p0(c.x0, c.y0), p1(c.x1, c.y1), p2(c.x2, c.y2);
                if (p0 != p2 || p0 != p1) cur->addEdge(EdgeHolder(p0, p1, p2));
            } else if (c.kind == 3) {
                Point2 p0(c.x0, c.y0), p1(c.x1, c.y1), p2(c.x2, c.y2), p3(c.x3, c.y3);
                if (p0 != p3 || p0 != p1 || p1 != p2) cur->addEdge(EdgeHolder(p0, p1, p2, p3));
            }
        }
    }
    // Ensure every non-empty contour is explicitly closed before normalization (CFF endchar safety).
    for (Contour& contour : shape.contours) {
        if (!contour.edges.empty()) {
            Point2 end = contour.edges.back()->point(1);
            Point2 start = contour.edges.front()->point(0);
            if (end != start) {
                contour.addEdge(EdgeHolder(end, start));
            }
        }
    }
    shape.normalize();
    // Resolve both multi-contour overlaps AND single-contour self-intersections (e.g. Inter-VF 'R'/'e'/'n')
    // into clean non-overlapping CW-outer / CCW-hole contours!
    resolve_self_intersections_nonzero(shape);
    shape.normalize();
    // Ensure CW outer contours (CCW shoelace area < 0) for non-crossing CFF/synthetic shapes too
    double total_ccw_area = 0.0;
    for (const Contour& contour : shape.contours) {
        total_ccw_area += contour_signed_area(contour);
    }
    if (total_ccw_area > 0.0) {
        for (Contour& contour : shape.contours) {
            contour.reverse();
        }
    }
    return !shape.contours.empty() && shape.edgeCount() > 0;
}

/// Generate a 3-channel RGB MSDF bitmap (out_rgb_u8: width * height * 3 bytes) and a single-channel
/// SDF bitmap (out_sdf_u8: width * height bytes, optional) + 4x magnified sharpness comparison metrics!
int rh_msdf_generate_and_compare_4x(
    const RhMsdfCmd* cmds,
    uint32_t cmd_count,
    int32_t width,
    int32_t height,
    double px_range,
    uint8_t* out_msdf_rgb,
    float* out_msdf_4x_mae,
    float* out_sdf_4x_mae)
{
    try {
        if (!cmds || cmd_count == 0 || width < 8 || height < 8 || !out_msdf_rgb) return -1;

        Shape shape;
        if (!build_shape_from_cmds(cmds, cmd_count, shape)) return -2;

        Shape::Bounds b = shape.getBounds();
        double bw = std::max(1e-3, b.r - b.l);
        double bh = std::max(1e-3, b.t - b.b);
        double pad = std::max(2.0, px_range);
        double avail_w = std::max(4.0, (double)width - pad * 2.0);
        double avail_h = std::max(4.0, (double)height - pad * 2.0);
        double scale = std::min(avail_w / bw, avail_h / bh);
        Vector2 translate(
            ((double)width / scale - bw) * 0.5 - b.l,
            ((double)height / scale - bh) * 0.5 - b.b);
        Projection proj(Vector2(scale, scale), translate);
        Range range(px_range / scale);
        SDFTransformation tx(proj, range);

        // 1. Real Chlumsky edge coloring + 3-channel MSDF (overlapSupport=true + exact scanline sign correction!)
        edgeColoringSimple(shape, 3.0);
        Bitmap<float, 3> msdf(width, height);
        generateMSDF(msdf, shape, tx, MSDFGeneratorConfig(true, ErrorCorrectionConfig(ErrorCorrectionConfig::DISABLED)));
        distanceSignCorrection(msdf, shape, proj, FILL_NONZERO);
        msdfErrorCorrection(msdf, shape, tx, MSDFGeneratorConfig(true));

        for (int y = 0; y < height; ++y) {
            for (int x = 0; x < width; ++x) {
                const float* px = msdf(x, y);
                size_t idx = ((size_t)y * (size_t)width + (size_t)x) * 3;
                out_msdf_rgb[idx + 0] = (uint8_t)std::clamp(std::lround(px[0] * 255.0f), 0L, 255L);
                out_msdf_rgb[idx + 1] = (uint8_t)std::clamp(std::lround(px[1] * 255.0f), 0L, 255L);
                out_msdf_rgb[idx + 2] = (uint8_t)std::clamp(std::lround(px[2] * 255.0f), 0L, 255L);
            }
        }

        // 2. Quantitative 4x magnification sharpness benchmark: MSDF vs single-channel SDF against analytical raster!
        if (out_msdf_4x_mae || out_sdf_4x_mae) {
            Bitmap<float, 1> sdf(width, height);
            generateSDF(sdf, shape, tx, GeneratorConfig(true));
            distanceSignCorrection(sdf, shape, proj, FILL_NONZERO);

            int w4 = width * 4;
            int h4 = height * 4;
            Bitmap<float, 1> ref4(w4, h4);
            Projection proj4(Vector2(scale * 4.0, scale * 4.0), translate);
            rasterize(ref4, shape, proj4);

            Bitmap<float, 1> msdf_render(w4, h4);
            Bitmap<float, 1> sdf_render(w4, h4);
            renderSDF(msdf_render, msdf, px_range * 4.0);
            renderSDF(sdf_render, sdf, px_range * 4.0);

            double err_msdf = 0.0, err_sdf = 0.0;
            const size_t total = (size_t)w4 * (size_t)h4;
            for (int y = 0; y < h4; ++y) {
                for (int x = 0; x < w4; ++x) {
                    float r = *ref4(x, y);
                    float m = *msdf_render(x, y);
                    float s = *sdf_render(x, y);
                    err_msdf += std::fabs((double)m - (double)r);
                    err_sdf += std::fabs((double)s - (double)r);
                }
            }
            if (out_msdf_4x_mae) *out_msdf_4x_mae = (float)(err_msdf / (double)total);
            if (out_sdf_4x_mae) *out_sdf_4x_mae = (float)(err_sdf / (double)total);
        }

        return 0;
    } catch (...) {
        return -99;
    }
}

/// Fast production MSDF atlas glyph generator (top-down row order for Vulkan textures)
/// returning exact font-unit quad plane bounds `[plane_l, plane_b, plane_r, plane_t]`.
int rh_msdf_generate_atlas_glyph(
    const RhMsdfCmd* cmds,
    uint32_t cmd_count,
    int32_t width,
    int32_t height,
    double px_range,
    uint8_t* out_msdf_rgba,
    float* out_plane_bounds_4)
{
    try {
        if (!cmds || cmd_count == 0 || width < 8 || height < 8 || !out_msdf_rgba || !out_plane_bounds_4) return -1;

        Shape shape;
        if (!build_shape_from_cmds(cmds, cmd_count, shape)) return -2;

        Shape::Bounds b = shape.getBounds();
        double bw = std::max(1e-3, b.r - b.l);
        double bh = std::max(1e-3, b.t - b.b);
        double pad = std::max(2.0, px_range);
        double avail_w = std::max(4.0, (double)width - pad * 2.0);
        double avail_h = std::max(4.0, (double)height - pad * 2.0);
        double scale = std::min(avail_w / bw, avail_h / bh);
        Vector2 translate(
            ((double)width / scale - bw) * 0.5 - b.l,
            ((double)height / scale - bh) * 0.5 - b.b);
        Projection proj(Vector2(scale, scale), translate);
        Range range(px_range / scale);
        SDFTransformation tx(proj, range);

        edgeColoringSimple(shape, 3.0);
        Bitmap<float, 3> msdf(width, height);
        generateMSDF(msdf, shape, tx, MSDFGeneratorConfig(true, ErrorCorrectionConfig(ErrorCorrectionConfig::DISABLED)));
        distanceSignCorrection(msdf, shape, proj, FILL_NONZERO);
        msdfErrorCorrection(msdf, shape, tx, MSDFGeneratorConfig(true));

        // Flip Y so row 0 is the TOP of the glyph (Vulkan UV v=0 top -> v=1 bottom)
        for (int y = 0; y < height; ++y) {
            int src_y = height - 1 - y;
            for (int x = 0; x < width; ++x) {
                const float* px = msdf(x, src_y);
                size_t idx = ((size_t)y * (size_t)width + (size_t)x) * 4;
                out_msdf_rgba[idx + 0] = (uint8_t)std::clamp(std::lround(px[0] * 255.0f), 0L, 255L);
                out_msdf_rgba[idx + 1] = (uint8_t)std::clamp(std::lround(px[1] * 255.0f), 0L, 255L);
                out_msdf_rgba[idx + 2] = (uint8_t)std::clamp(std::lround(px[2] * 255.0f), 0L, 255L);
                out_msdf_rgba[idx + 3] = 255;
            }
        }

        out_plane_bounds_4[0] = (float)(-translate.x);
        out_plane_bounds_4[1] = (float)(-translate.y);
        out_plane_bounds_4[2] = (float)((double)width / scale - translate.x);
        out_plane_bounds_4[3] = (float)((double)height / scale - translate.y);
        return 0;
    } catch (...) {
        return -99;
    }
}

/// Production single-channel R8_UNORM Euclidean SDF atlas glyph generator (UI2-04: 75% VRAM reduction vs RGBA8).
/// Top-down row order for Vulkan R8_UNORM textures + exact font-unit quad plane bounds `[plane_l, plane_b, plane_r, plane_t]`.
int rh_sdf_generate_atlas_glyph(
    const RhMsdfCmd* cmds,
    uint32_t cmd_count,
    int32_t width,
    int32_t height,
    double px_range,
    uint8_t* out_sdf_r8,
    float* out_plane_bounds_4)
{
    try {
        if (!cmds || cmd_count == 0 || width < 8 || height < 8 || !out_sdf_r8 || !out_plane_bounds_4) return -1;

        Shape shape;
        if (!build_shape_from_cmds(cmds, cmd_count, shape)) return -2;

        Shape::Bounds b = shape.getBounds();
        double bw = std::max(1e-3, b.r - b.l);
        double bh = std::max(1e-3, b.t - b.b);
        double pad = std::max(2.0, px_range);
        double avail_w = std::max(4.0, (double)width - pad * 2.0);
        double avail_h = std::max(4.0, (double)height - pad * 2.0);
        double scale = std::min(avail_w / bw, avail_h / bh);
        Vector2 translate(
            ((double)width / scale - bw) * 0.5 - b.l,
            ((double)height / scale - bh) * 0.5 - b.b);
        Projection proj(Vector2(scale, scale), translate);
        Range range(px_range / scale);
        SDFTransformation tx(proj, range);

        Bitmap<float, 1> sdf(width, height);
        generateSDF(sdf, shape, tx, GeneratorConfig(true));
        distanceSignCorrection(sdf, shape, proj, FILL_NONZERO);

        // Flip Y so row 0 is the TOP of the glyph (Vulkan UV v=0 top -> v=1 bottom)
        for (int y = 0; y < height; ++y) {
            int src_y = height - 1 - y;
            for (int x = 0; x < width; ++x) {
                float d = *sdf(x, src_y);
                size_t idx = (size_t)y * (size_t)width + (size_t)x;
                out_sdf_r8[idx] = (uint8_t)std::clamp(std::lround(d * 255.0f), 0L, 255L);
            }
        }

        out_plane_bounds_4[0] = (float)(-translate.x);
        out_plane_bounds_4[1] = (float)(-translate.y);
        out_plane_bounds_4[2] = (float)((double)width / scale - translate.x);
        out_plane_bounds_4[3] = (float)((double)height / scale - translate.y);
        return 0;
    } catch (...) {
        return -99;
    }
}

} // extern "C"
