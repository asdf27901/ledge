use crate::chibi_engine::{pixmap_to_slint_image, rgba_to_premul_pixmap};
use image::{imageops::FilterType, ImageFormat, RgbaImage};
use slint::Image;
use std::io::Cursor;
use tiny_skia::{
    Color, FillRule, LineCap, LineJoin, Paint, PathBuilder, Pixmap, PremultipliedColorU8, Stroke,
    Transform,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnnotTool {
    Rect,
    Arrow,
    Mosaic,
    Step,
}

impl AnnotTool {
    pub fn from_i32(v: i32) -> Self {
        match v {
            1 => Self::Arrow,
            2 => Self::Mosaic,
            3 => Self::Step,
            _ => Self::Rect,
        }
    }

    pub fn as_i32(self) -> i32 {
        match self {
            Self::Rect => 0,
            Self::Arrow => 1,
            Self::Mosaic => 2,
            Self::Step => 3,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Annotation {
    pub tool: AnnotTool,
    /// 0 = red (#ef4444), 1 = amber (#f59e0b), 2 = emerald (#10b981)
    pub color_idx: u8,
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
    pub step_num: u32,
}

pub fn color_for_idx(idx: u8) -> Color {
    match idx % 3 {
        1 => Color::from_rgba8(245, 158, 11, 255),
        2 => Color::from_rgba8(16, 185, 129, 255),
        _ => Color::from_rgba8(239, 68, 68, 255),
    }
}

/// Maps logical pointer coordinates inside an `image-fit: contain` canvas box
/// into normalized image coordinates `(0.0..=1.0, 0.0..=1.0)`.
pub fn canvas_to_norm(
    mx: f32,
    my: f32,
    canvas_w: f32,
    canvas_h: f32,
    img_w: u32,
    img_h: u32,
    reject_far_outside: bool,
) -> Option<(f32, f32)> {
    if canvas_w <= 1.0 || canvas_h <= 1.0 || img_w == 0 || img_h == 0 {
        return None;
    }
    let iw = img_w as f32;
    let ih = img_h as f32;
    let scale = (canvas_w / iw).min(canvas_h / ih);
    let dw = iw * scale;
    let dh = ih * scale;
    if dw <= 1.0 || dh <= 1.0 {
        return None;
    }
    let ox = (canvas_w - dw) * 0.5;
    let oy = (canvas_h - dh) * 0.5;

    if reject_far_outside {
        let margin = 10.0;
        if mx < ox - margin || mx > ox + dw + margin || my < oy - margin || my > oy + dh + margin {
            return None;
        }
    }
    let nx = ((mx - ox) / dw).clamp(0.0, 1.0);
    let ny = ((my - oy) / dh).clamp(0.0, 1.0);
    Some((nx, ny))
}

/// Builds a working premultiplied `Pixmap` for smooth 60fps interactive annotation preview,
/// downscaling ultra-high-res screenshots cleanly to `max_side` while preserving aspect ratio.
pub fn build_preview_pixmap(rgba: &[u8], w: u32, h: u32, max_side: u32) -> Option<Pixmap> {
    if w == 0 || h == 0 || rgba.len() < (w as usize * h as usize * 4) {
        return None;
    }
    let longest = w.max(h);
    if longest <= max_side {
        return rgba_to_premul_pixmap(w, h, rgba);
    }
    let scale = max_side as f32 / longest as f32;
    let nw = ((w as f32 * scale).round() as u32).max(1);
    let nh = ((h as f32 * scale).round() as u32).max(1);
    let img = RgbaImage::from_raw(w, h, rgba.to_vec())?;
    let resized = image::imageops::resize(&img, nw, nh, FilterType::Triangle);
    rgba_to_premul_pixmap(nw, nh, resized.as_raw())
}

/// Renders committed annotations plus an optional live draft onto a reused working `Pixmap`
/// and converts it to a `slint::Image`.
pub fn render_preview_image(
    base: &Pixmap,
    work_slot: &mut Option<Pixmap>,
    items: &[Annotation],
    draft: Option<&Annotation>,
) -> Image {
    let w = base.width();
    let h = base.height();
    let work = match work_slot {
        Some(pm) if pm.width() == w && pm.height() == h => pm,
        slot => {
            let Some(pm) = Pixmap::new(w, h) else {
                return pixmap_to_slint_image(base);
            };
            *slot = Some(pm);
            slot.as_mut().unwrap()
        }
    };
    work.data_mut().copy_from_slice(base.data());
    render_annotations_onto(work, items, draft);
    pixmap_to_slint_image(work)
}

/// Composites all annotations onto a premultiplied `Pixmap` in-place.
/// Applies pixel-level mosaics first, then crisp anti-aliased vector shapes on top.
pub fn render_annotations_onto(
    pixmap: &mut Pixmap,
    items: &[Annotation],
    draft: Option<&Annotation>,
) {
    let w = pixmap.width() as f32;
    let h = pixmap.height() as f32;
    if w <= 1.0 || h <= 1.0 {
        return;
    }
    let unit = (w.min(h) / 360.0).clamp(0.85, 3.6);
    let block_px = (10.0 * unit).round().clamp(8.0, 30.0) as u32;

    // Pass 1: Mosaic pixelation (always underneath vector callouts)
    for a in items.iter().chain(draft.into_iter()) {
        if a.tool == AnnotTool::Mosaic {
            apply_mosaic(pixmap, a.x0 * w, a.y0 * h, a.x1 * w, a.y1 * h, block_px);
        }
    }

    // Pass 2: Vector Rect / Arrow / Step badges
    for a in items.iter().chain(draft.into_iter()) {
        let col = color_for_idx(a.color_idx);
        match a.tool {
            AnnotTool::Rect => {
                draw_rect_annot(pixmap, a.x0 * w, a.y0 * h, a.x1 * w, a.y1 * h, unit, col);
            }
            AnnotTool::Arrow => {
                draw_arrow_annot(pixmap, a.x0 * w, a.y0 * h, a.x1 * w, a.y1 * h, unit, col);
            }
            AnnotTool::Step => {
                draw_step_badge(pixmap, a.x0 * w, a.y0 * h, a.step_num, unit, col);
            }
            AnnotTool::Mosaic => {
                // While dragging a mosaic draft, draw a crisp subtle dashed/thin guide outline
                if draft.is_some_and(|d| std::ptr::eq(d, a)) {
                    draw_rect_annot(
                        pixmap,
                        a.x0 * w,
                        a.y0 * h,
                        a.x1 * w,
                        a.y1 * h,
                        unit * 0.55,
                        Color::from_rgba8(56, 189, 248, 220),
                    );
                }
            }
        }
    }
}

/// Composites annotations onto the full-resolution straight RGBA image and encodes as PNG bytes.
pub fn export_annotated_png(
    rgba: &[u8],
    w: u32,
    h: u32,
    items: &[Annotation],
) -> Option<Vec<u8>> {
    let mut pm = rgba_to_premul_pixmap(w, h, rgba)?;
    render_annotations_onto(&mut pm, items, None);

    let mut straight = vec![0u8; (w as usize) * (h as usize) * 4];
    for (src, dst) in pm.data().chunks_exact(4).zip(straight.chunks_exact_mut(4)) {
        let a = src[3];
        if a == 0 {
            dst.copy_from_slice(&[0, 0, 0, 0]);
        } else if a == 255 {
            dst.copy_from_slice(src);
        } else {
            let af = 255.0 / a as f32;
            dst[0] = (src[0] as f32 * af).min(255.0) as u8;
            dst[1] = (src[1] as f32 * af).min(255.0) as u8;
            dst[2] = (src[2] as f32 * af).min(255.0) as u8;
            dst[3] = a;
        }
    }

    let img = RgbaImage::from_raw(w, h, straight)?;
    let mut out = Cursor::new(Vec::with_capacity((w as usize * h as usize) / 4));
    img.write_to(&mut out, ImageFormat::Png).ok()?;
    Some(out.into_inner())
}

fn apply_mosaic(pixmap: &mut Pixmap, x0: f32, y0: f32, x1: f32, y1: f32, block: u32) {
    let pw = pixmap.width();
    let ph = pixmap.height();
    let min_x = (x0.min(x1).floor().max(0.0) as u32).min(pw);
    let max_x = (x0.max(x1).ceil().max(0.0) as u32).min(pw);
    let min_y = (y0.min(y1).floor().max(0.0) as u32).min(ph);
    let max_y = (y0.max(y1).ceil().max(0.0) as u32).min(ph);
    if max_x <= min_x + 1 || max_y <= min_y + 1 {
        return;
    }
    let step = block.max(4);
    let pixels = pixmap.pixels_mut();

    let mut by = min_y;
    while by < max_y {
        let y_end = (by + step).min(max_y);
        let mut bx = min_x;
        while bx < max_x {
            let x_end = (bx + step).min(max_x);
            let mut sr: u64 = 0;
            let mut sg: u64 = 0;
            let mut sb: u64 = 0;
            let mut sa: u64 = 0;
            let mut cnt: u64 = 0;
            for py in by..y_end {
                let row = (py * pw) as usize;
                for px in bx..x_end {
                    let p = pixels[row + px as usize];
                    sr += p.red() as u64;
                    sg += p.green() as u64;
                    sb += p.blue() as u64;
                    sa += p.alpha() as u64;
                    cnt += 1;
                }
            }
            if cnt > 0 {
                let a = (sa / cnt) as u8;
                let r = ((sr / cnt) as u8).min(a);
                let g = ((sg / cnt) as u8).min(a);
                let b = ((sb / cnt) as u8).min(a);
                if let Some(avg) = PremultipliedColorU8::from_rgba(r, g, b, a) {
                    for py in by..y_end {
                        let row = (py * pw) as usize;
                        for px in bx..x_end {
                            pixels[row + px as usize] = avg;
                        }
                    }
                }
            }
            bx = x_end;
        }
        by = y_end;
    }
}

fn build_rounded_rect_path(x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<tiny_skia::Path> {
    let r = r.min(w * 0.45).min(h * 0.45).max(0.0);
    let k = r * 0.552_284_8;
    let mut pb = PathBuilder::new();
    pb.move_to(x + r, y);
    pb.line_to(x + w - r, y);
    if r > 0.0 {
        pb.cubic_to(x + w - r + k, y, x + w, y + r - k, x + w, y + r);
    }
    pb.line_to(x + w, y + h - r);
    if r > 0.0 {
        pb.cubic_to(x + w, y + h - r + k, x + w - r + k, y + h, x + w - r, y + h);
    }
    pb.line_to(x + r, y + h);
    if r > 0.0 {
        pb.cubic_to(x + r - k, y + h, x, y + h - r + k, x, y + h - r);
    }
    pb.line_to(x, y + r);
    if r > 0.0 {
        pb.cubic_to(x, y + r - k, x + r - k, y, x + r, y);
    }
    pb.close();
    pb.finish()
}

fn draw_rect_annot(
    pixmap: &mut Pixmap,
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    unit: f32,
    col: Color,
) {
    let rx = x0.min(x1);
    let ry = y0.min(y1);
    let rw = (x1 - x0).abs();
    let rh = (y1 - y0).abs();
    if rw < 3.0 || rh < 3.0 {
        return;
    }
    let sw = (2.8 * unit).max(2.0);
    let Some(path) = build_rounded_rect_path(rx, ry, rw, rh, 4.5 * unit) else {
        return;
    };

    // Soft dark halo for contrast on white pages
    let mut shadow_paint = Paint::default();
    shadow_paint.set_color(Color::from_rgba8(0, 0, 0, 92));
    shadow_paint.anti_alias = true;
    let mut stroke = Stroke {
        width: sw + 2.0 * unit.min(1.5),
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..Default::default()
    };
    pixmap.stroke_path(&path, &shadow_paint, &stroke, Transform::identity(), None);

    let mut paint = Paint::default();
    paint.set_color(col);
    paint.anti_alias = true;
    stroke.width = sw;
    pixmap.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
}

fn draw_arrow_annot(
    pixmap: &mut Pixmap,
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    unit: f32,
    col: Color,
) {
    let dx = x1 - x0;
    let dy = y1 - y0;
    let len = (dx * dx + dy * dy).sqrt();
    if len < 5.0 {
        return;
    }
    let ux = dx / len;
    let uy = dy / len;
    let px = -uy;
    let py = ux;

    let hl = (15.0 * unit).min(len * 0.65);
    let hw = hl * 0.44;
    let sw = (3.0 * unit).max(2.2);

    let shaft_end_x = x1 - ux * hl * 0.72;
    let shaft_end_y = y1 - uy * hl * 0.72;

    let mut shaft_pb = PathBuilder::new();
    shaft_pb.move_to(x0, y0);
    shaft_pb.line_to(shaft_end_x, shaft_end_y);
    let shaft_path = shaft_pb.finish();

    let mut head_pb = PathBuilder::new();
    head_pb.move_to(x1, y1);
    head_pb.line_to(x1 - ux * hl + px * hw, y1 - uy * hl + py * hw);
    head_pb.line_to(x1 - ux * hl * 0.78, y1 - uy * hl * 0.78);
    head_pb.line_to(x1 - ux * hl - px * hw, y1 - uy * hl - py * hw);
    head_pb.close();
    let head_path = head_pb.finish();

    // Subtle dark halo underneath
    let mut halo = Paint::default();
    halo.set_color(Color::from_rgba8(0, 0, 0, 96));
    halo.anti_alias = true;
    let mut stroke = Stroke {
        width: sw + 2.0 * unit.min(1.5),
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..Default::default()
    };
    if let Some(p) = &shaft_path {
        pixmap.stroke_path(p, &halo, &stroke, Transform::identity(), None);
    }
    if let Some(p) = &head_path {
        let h_stroke = Stroke {
            width: 2.0 * unit.min(1.5),
            line_join: LineJoin::Round,
            ..Default::default()
        };
        pixmap.stroke_path(p, &halo, &h_stroke, Transform::identity(), None);
    }

    // Crisp colored shaft & arrowhead
    let mut paint = Paint::default();
    paint.set_color(col);
    paint.anti_alias = true;
    stroke.width = sw;
    if let Some(p) = &shaft_path {
        pixmap.stroke_path(p, &paint, &stroke, Transform::identity(), None);
    }
    if let Some(p) = &head_path {
        pixmap.fill_path(p, &paint, FillRule::Winding, Transform::identity(), None);
    }
}

fn draw_step_badge(
    pixmap: &mut Pixmap,
    cx: f32,
    cy: f32,
    num: u32,
    unit: f32,
    col: Color,
) {
    let n = num.clamp(1, 99);
    let r = if n >= 10 { 13.0 * unit } else { 11.5 * unit };

    // Drop shadow
    fill_circle(pixmap, cx, cy + 1.5 * unit, r + 1.6 * unit, Color::from_rgba8(0, 0, 0, 88));
    // White crisp outer rim
    fill_circle(pixmap, cx, cy, r + 1.5 * unit, Color::WHITE);
    // Vivid inner fill
    fill_circle(pixmap, cx, cy, r, col);

    // Crisp geometric vector digits in white
    let digit_h = 10.6 * unit;
    let digit_w = 5.8 * unit;
    let stroke_w = (2.1 * unit).max(1.6);
    if n < 10 {
        draw_vector_digit(pixmap, n, cx, cy, digit_w, digit_h, stroke_w, Color::WHITE);
    } else {
        let d1 = n / 10;
        let d2 = n % 10;
        let dw = 4.9 * unit;
        let dh = 9.4 * unit;
        let gap = 1.6 * unit;
        draw_vector_digit(
            pixmap,
            d1,
            cx - (dw * 0.5 + gap * 0.5),
            cy,
            dw,
            dh,
            stroke_w * 0.9,
            Color::WHITE,
        );
        draw_vector_digit(
            pixmap,
            d2,
            cx + (dw * 0.5 + gap * 0.5),
            cy,
            dw,
            dh,
            stroke_w * 0.9,
            Color::WHITE,
        );
    }
}

fn fill_circle(pixmap: &mut Pixmap, cx: f32, cy: f32, r: f32, col: Color) {
    let Some(path) = PathBuilder::from_circle(cx, cy, r) else {
        return;
    };
    let mut paint = Paint::default();
    paint.set_color(col);
    paint.anti_alias = true;
    pixmap.fill_path(&path, &paint, FillRule::Winding, Transform::identity(), None);
}

#[allow(clippy::too_many_arguments)]
fn draw_vector_digit(
    pixmap: &mut Pixmap,
    digit: u32,
    cx: f32,
    cy: f32,
    w: f32,
    h: f32,
    sw: f32,
    col: Color,
) {
    let l = cx - w * 0.5;
    let r = cx + w * 0.5;
    let t = cy - h * 0.5;
    let m = cy;
    let b = cy + h * 0.5;
    let mut pb = PathBuilder::new();
    match digit {
        0 => {
            pb.move_to(cx, t);
            pb.cubic_to(r, t, r, b, cx, b);
            pb.cubic_to(l, b, l, t, cx, t);
        }
        1 => {
            pb.move_to(cx - w * 0.28, t + h * 0.22);
            pb.line_to(cx + w * 0.05, t);
            pb.line_to(cx + w * 0.05, b);
            pb.move_to(cx - w * 0.30, b);
            pb.line_to(cx + w * 0.36, b);
        }
        2 => {
            pb.move_to(l + w * 0.05, t + h * 0.22);
            pb.cubic_to(l + w * 0.05, t - h * 0.04, r, t - h * 0.04, r, t + h * 0.25);
            pb.cubic_to(r, m + h * 0.05, l, m + h * 0.25, l, b);
            pb.line_to(r, b);
        }
        3 => {
            pb.move_to(l + w * 0.06, t + h * 0.14);
            pb.cubic_to(l + w * 0.15, t - h * 0.03, r, t - h * 0.03, r, t + h * 0.23);
            pb.cubic_to(r, m - h * 0.02, cx, m, cx - w * 0.1, m);
            pb.cubic_to(r, m, r, m + h * 0.06, r, b - h * 0.22);
            pb.cubic_to(r, b + h * 0.04, l + w * 0.12, b + h * 0.04, l + w * 0.04, b - h * 0.12);
        }
        4 => {
            pb.move_to(r - w * 0.15, b);
            pb.line_to(r - w * 0.15, t);
            pb.line_to(l, m + h * 0.14);
            pb.line_to(r, m + h * 0.14);
        }
        5 => {
            pb.move_to(r - w * 0.05, t);
            pb.line_to(l + w * 0.08, t);
            pb.line_to(l + w * 0.04, m - h * 0.04);
            pb.cubic_to(cx, m - h * 0.16, r, m - h * 0.06, r, b - h * 0.22);
            pb.cubic_to(r, b + h * 0.04, l + w * 0.08, b + h * 0.04, l, b - h * 0.12);
        }
        6 => {
            pb.move_to(r - w * 0.08, t + h * 0.12);
            pb.cubic_to(cx, t - h * 0.06, l, t + h * 0.08, l, m + h * 0.08);
            pb.cubic_to(l, b + h * 0.06, r, b + h * 0.06, r, b - h * 0.24);
            pb.cubic_to(r, m - h * 0.08, l, m - h * 0.08, l, m + h * 0.12);
        }
        7 => {
            pb.move_to(l, t);
            pb.line_to(r, t);
            pb.line_to(cx - w * 0.12, b);
        }
        8 => {
            pb.move_to(cx, m);
            pb.cubic_to(l, m, l, t, cx, t);
            pb.cubic_to(r, t, r, m, cx, m);
            pb.cubic_to(r + w * 0.04, m, r + w * 0.04, b, cx, b);
            pb.cubic_to(l - w * 0.04, b, l - w * 0.04, m, cx, m);
        }
        9 => {
            pb.move_to(l + w * 0.08, b - h * 0.12);
            pb.cubic_to(cx, b + h * 0.06, r, b - h * 0.08, r, m - h * 0.08);
            pb.cubic_to(r, t - h * 0.06, l, t - h * 0.06, l, t + h * 0.24);
            pb.cubic_to(l, m + h * 0.08, r, m + h * 0.08, r, m - h * 0.10);
        }
        _ => return,
    }
    let Some(path) = pb.finish() else {
        return;
    };
    let mut paint = Paint::default();
    paint.set_color(col);
    paint.anti_alias = true;
    let stroke = Stroke {
        width: sw,
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..Default::default()
    };
    pixmap.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canvas_to_norm_maps_letterboxed_contain_accurately() {
        // 200x100 image inside 400x400 canvas -> rendered at x=0..400, y=100..300
        let center = canvas_to_norm(200.0, 200.0, 400.0, 400.0, 200, 100, true).unwrap();
        assert!((center.0 - 0.5).abs() < 1e-4);
        assert!((center.1 - 0.5).abs() < 1e-4);

        let top_left = canvas_to_norm(0.0, 100.0, 400.0, 400.0, 200, 100, true).unwrap();
        assert!(top_left.0.abs() < 1e-4);
        assert!(top_left.1.abs() < 1e-4);

        // Far outside letterbox top margin should reject on initial press
        assert!(canvas_to_norm(200.0, 20.0, 400.0, 400.0, 200, 100, true).is_none());
        // Dragging outside should still clamp cleanly
        let clamped = canvas_to_norm(200.0, 20.0, 400.0, 400.0, 200, 100, false).unwrap();
        assert!((clamped.0 - 0.5).abs() < 1e-4);
        assert!(clamped.1.abs() < 1e-4);
    }

    #[test]
    fn renders_all_tools_and_exports_valid_png() {
        let w = 240u32;
        let h = 160u32;
        let mut rgba = vec![255u8; (w * h * 4) as usize];
        // Paint left half dark blue so mosaic has visible variance
        for y in 0..h {
            for x in 0..w / 2 {
                let i = ((y * w + x) * 4) as usize;
                rgba[i] = ((x * 2) % 255) as u8;
                rgba[i + 1] = ((y * 3) % 255) as u8;
                rgba[i + 2] = 200;
                rgba[i + 3] = 255;
            }
        }
        let items = vec![
            Annotation {
                tool: AnnotTool::Mosaic,
                color_idx: 0,
                x0: 0.05,
                y0: 0.1,
                x1: 0.45,
                y1: 0.45,
                step_num: 0,
            },
            Annotation {
                tool: AnnotTool::Rect,
                color_idx: 0,
                x0: 0.15,
                y0: 0.2,
                x1: 0.65,
                y1: 0.75,
                step_num: 0,
            },
            Annotation {
                tool: AnnotTool::Arrow,
                color_idx: 1,
                x0: 0.75,
                y0: 0.2,
                x1: 0.55,
                y1: 0.55,
                step_num: 0,
            },
            Annotation {
                tool: AnnotTool::Step,
                color_idx: 2,
                x0: 0.8,
                y0: 0.75,
                x1: 0.8,
                y1: 0.75,
                step_num: 12,
            },
        ];

        let png = export_annotated_png(&rgba, w, h, &items).expect("export annotated png");
        assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
        let decoded = image::load_from_memory(&png).expect("decode exported png");
        assert_eq!(decoded.width(), w);
        assert_eq!(decoded.height(), h);
    }
}
