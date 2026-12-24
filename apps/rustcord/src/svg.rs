//! Downloaded SVGs (Discord's Nitro art), drawn on a decoder thread.
//!
//! egui_extras draws an SVG on the UI thread the first time it is shown; the
//! Nitro Home's partner art embeds megabytes of PNGs and took 300 ms there.
//! RustCord's built-in icons (`bytes://…svg`) still go through egui_extras:
//! they are small and drawn once.

use eframe::egui::{self, load::SizeHint};
use resvg::tiny_skia::{self, IntSize, Rect, Transform};
use resvg::usvg::{self, NodeKind, TreeParsing};

/// `bytes` drawn at the size egui asks for, refusing anything bigger than a
/// downloaded picture may be (see [`crate::net_images::MAX_DECODE_BYTES`]).
pub fn rasterize(bytes: &[u8], hint: SizeHint) -> Result<egui::ColorImage, String> {
    let mut options = usvg::Options::default();
    // Pictures inside the file come from the file itself (data: URLs) only:
    // a downloaded SVG never reads a file from this computer.
    options.image_href_resolver.resolve_string = Box::new(|_, _| None);
    let mut tree = usvg::Tree::from_data(bytes, &options).map_err(|e| e.to_string())?;
    let size = scaled(tree.size.to_int_size(), hint).ok_or("an SVG can't be drawn at that size")?;
    if u64::from(size.width()) * u64::from(size.height()) * 4 > crate::net_images::MAX_DECODE_BYTES {
        return Err(format!("an SVG drawn at {}x{} is too big", size.width(), size.height()));
    }
    tree.size = size.to_size();
    if let Some(canvas) = canvas_in_user_space(&tree) {
        drop_frame_clips(&tree.root, canvas);
    }
    let mut pixmap = tiny_skia::Pixmap::new(size.width(), size.height()).ok_or("no memory for an SVG")?;
    resvg::Tree::from_usvg(&tree).render(Transform::default(), &mut pixmap.as_mut());
    // tiny-skia's pixels are premultiplied, as egui's are.
    Ok(egui::ColorImage::from_rgba_premultiplied([size.width() as usize, size.height() as usize], pixmap.data()))
}

/// The SVG's own size, scaled the way egui_extras does for `hint`.
fn scaled(size: IntSize, hint: SizeHint) -> Option<IntSize> {
    match hint {
        SizeHint::Size(w, h) => Some(size.scale_to(IntSize::from_wh(w, h)?)),
        SizeHint::Width(w) => size.scale_to_width(w),
        SizeHint::Height(h) => size.scale_to_height(h),
        SizeHint::Scale(z) => size.scale_by(z.into_inner()),
    }
}

/// What the picture shows, in the SVG's own coordinates, less the last pixel
/// at each edge: rounding the size to whole pixels leaves up to one there
/// that the drawing doesn't cover.
fn canvas_in_user_space(tree: &usvg::Tree) -> Option<Rect> {
    let to_canvas = usvg::utils::view_box_to_transform(tree.view_box.rect, tree.view_box.aspect, tree.size);
    Rect::from_ltrb(1.0, 1.0, tree.size.width() - 1.0, tree.size.height() - 1.0)?.transform(to_canvas.invert()?)
}

/// Figma, which Discord's art comes from, wraps drawings in clips to their
/// frame: rectangles around everything that shows anyway. Each costs a layer
/// and a mask the size of what it wraps, and resvg 0.37 loses a clipped layer
/// inside another that starts far off the canvas (the Logitech card's art,
/// a 1267 px pattern 736 px to the left, drew nothing). Clips that hide
/// nothing on the canvas are dropped.
///
/// (Only the last pixel at an edge can tell: where rounding the size leaves
/// a sliver outside the drawing, what lies beyond its frame shows faintly.)
fn drop_frame_clips(node: &usvg::Node, canvas: Rect) {
    if let NodeKind::Group(ref mut group) = *node.borrow_mut() {
        // A filter can move what a clip hides into view: keep every clip under one.
        if !group.filters.is_empty() {
            return;
        }
        if group.clip_path.as_deref().is_some_and(|clip| hides_nothing(clip, group.abs_transform, canvas)) {
            group.clip_path = None;
        }
    }
    for child in node.children() {
        drop_frame_clips(&child, canvas);
    }
}

/// Whether `clip`, on a group drawn with `group_ts`, is one rectangle that
/// covers the whole canvas.
fn hides_nothing(clip: &usvg::ClipPath, group_ts: Transform, canvas: Rect) -> bool {
    let ts = group_ts.pre_concat(clip.transform);
    if clip.units != usvg::Units::UserSpaceOnUse || clip.clip_path.is_some() || ts.has_skew() {
        return false;
    }
    let mut shapes = clip.root.children();
    let (Some(shape), None) = (shapes.next(), shapes.next()) else {
        return false;
    };
    let NodeKind::Path(ref path) = *shape.borrow() else {
        return false;
    };
    path.visibility == usvg::Visibility::Visible
        && path.fill.is_some()
        && is_rectangle(&path.data)
        && path.data.bounds().transform(ts).is_some_and(|r| r.left() <= canvas.left() && r.top() <= canvas.top() && r.right() >= canvas.right() && r.bottom() >= canvas.bottom())
}

/// A path that is exactly an axis-aligned rectangle (what `<rect>` without
/// rounded corners becomes).
fn is_rectangle(path: &tiny_skia::Path) -> bool {
    use tiny_skia::PathSegment::{Close, LineTo, MoveTo};
    let segments: Vec<_> = path.segments().collect();
    let corners = match segments[..] {
        [MoveTo(a), LineTo(b), LineTo(c), LineTo(d), Close] => [a, b, c, d],
        // Some exporters go back to the first corner before closing.
        [MoveTo(a), LineTo(b), LineTo(c), LineTo(d), LineTo(e), Close] if e == a => [a, b, c, d],
        _ => return false,
    };
    let b = path.bounds();
    let is_corner = |p: &tiny_skia::Point| (p.x == b.left() || p.x == b.right()) && (p.y == b.top() || p.y == b.bottom());
    // Four different corners, each edge straight across or down: no bow tie.
    corners.iter().all(is_corner)
        && (0..4).all(|i| (i + 1..4).all(|j| corners[i] != corners[j]))
        && (0..4).all(|i| {
            let (a, c) = (corners[i], corners[(i + 1) % 4]);
            a.x == c.x || a.y == c.y
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn opaque_at(image: &egui::ColorImage, x: usize, y: usize) -> bool {
        image.pixels[y * image.size[0] + x].a() > 0
    }

    /// Figma's export of the Logitech card: a frame clip inside a frame clip
    /// around a fill that starts far to the left.
    const NESTED_FRAMES: &str = r##"<svg width="364" height="380" viewBox="0 0 364 380" fill="none" xmlns="http://www.w3.org/2000/svg">
        <g clip-path="url(#a)"><g clip-path="url(#b)">
            <rect x="-736" y="-236" width="1267" height="1267" fill="#1e90ff"/>
        </g></g>
        <defs>
            <clipPath id="a"><rect width="364" height="380" fill="white"/></clipPath>
            <clipPath id="b"><rect width="364" height="380" fill="white"/></clipPath>
        </defs>
    </svg>"##;

    #[test]
    fn frame_clips_inside_frame_clips_still_draw() {
        let image = rasterize(NESTED_FRAMES.as_bytes(), SizeHint::Size(468, 418)).unwrap();
        assert_eq!(image.size, [401, 418]);
        assert!(image.pixels.iter().all(|p| p.a() == 255), "the fill covers the whole card");
    }

    #[test]
    fn clips_smaller_than_the_canvas_are_kept() {
        let svg = r#"<svg width="100" height="100" viewBox="0 0 100 100" xmlns="http://www.w3.org/2000/svg">
            <g clip-path="url(#c)"><rect width="100" height="100" fill="red"/></g>
            <defs><clipPath id="c"><rect width="50" height="100"/></clipPath></defs>
        </svg>"#;
        let image = rasterize(svg.as_bytes(), SizeHint::Size(100, 100)).unwrap();
        assert!(opaque_at(&image, 10, 50));
        assert!(!opaque_at(&image, 90, 50));
    }

    #[test]
    fn only_plain_rectangles_count_as_frames() {
        let rect = |d: &str| {
            let svg = format!(r#"<svg width="10" height="10" xmlns="http://www.w3.org/2000/svg"><path d="{d}"/></svg>"#);
            let tree = usvg::Tree::from_data(svg.as_bytes(), &usvg::Options::default()).unwrap();
            let shape = tree.root.first_child().unwrap();
            let is = matches!(*shape.borrow(), NodeKind::Path(ref p) if is_rectangle(&p.data));
            is
        };
        assert!(rect("M0 0H10V10H0Z"));
        assert!(rect("M0 0H10V10H0V0Z"));
        assert!(!rect("M0 0L10 10H0V0Z"), "a diagonal edge");
        assert!(!rect("M0 0H10V10H5Z"), "a corner missing");
    }

    #[test]
    fn a_downloaded_svg_never_reads_local_files() {
        let dir = std::env::temp_dir().join(format!("rustcord-svg-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let png = dir.join("red.png");
        image::RgbaImage::from_pixel(4, 4, image::Rgba([255, 0, 0, 255])).save(&png).unwrap();
        let svg = format!(r#"<svg width="4" height="4" xmlns="http://www.w3.org/2000/svg"><image width="4" height="4" href="{}"/></svg>"#, png.display().to_string().replace('\\', "/"));
        // usvg's own settings would read it.
        let unguarded = egui_extras::image::load_svg_bytes_with_size(svg.as_bytes(), Some(SizeHint::Size(4, 4))).unwrap();
        let image = rasterize(svg.as_bytes(), SizeHint::Size(4, 4)).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert!(unguarded.pixels.iter().all(|p| p.a() == 255));
        assert!(image.pixels.iter().all(|p| p.a() == 0));
    }

    #[test]
    fn colours_stay_premultiplied() {
        let svg = r#"<svg width="2" height="2" xmlns="http://www.w3.org/2000/svg"><rect width="2" height="2" fill="white" fill-opacity="0.5"/></svg>"#;
        let image = rasterize(svg.as_bytes(), SizeHint::Size(2, 2)).unwrap();
        let p = image.pixels[0];
        assert!((126..=129).contains(&p.a()) && p.r() == p.a(), "{p:?}");
    }
}
