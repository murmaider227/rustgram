//! The bar at the left of a reply, a quote or a web page: in one colour, or in slanted bands of two
//! or three (`Ui::Text::ValidateQuotePaintCache`, `FillQuotePaint` in `ui/text/text_quote.cpp`).

use egui::epaint::Mesh;
use egui::{Color32, CornerRadius, Painter, Pos2, Rect, Shape};

/// The colours of a bar; the first one is always there.
pub type Outlines = [Option<Color32>; 3];

/// `st.outlineShift`: where the bands begin.
const SHIFT: f32 = 2.0;
/// What is rounded at the ends of the bar has one colour.
const CAP: f32 = 5.0;

/// The bands of a bar from `top` to `bottom`: colour, and top and bottom at its right edge. At the
/// left edge they are one width of the bar lower.
fn bands(outline: f32, top: f32, bottom: f32, colors: Outlines) -> Vec<(Color32, f32, f32)> {
    // Two: the first and the second in turn. Three: first, third, second.
    let order: Vec<Color32> = [colors[0], colors[2], colors[1]]
        .into_iter()
        .flatten()
        .collect();
    let mut result = Vec::new();
    let mut from = top - outline;
    let mut till = top + SHIFT + outline;
    for color in order.iter().cycle() {
        if from >= bottom {
            break;
        }
        result.push((*color, from, till));
        from = till;
        till += 2.0 * outline;
    }
    result
}

/// Paints the bar into `rect`, which is as wide as the bar.
pub fn paint_quote_bar(painter: &Painter, rect: Rect, corners: CornerRadius, colors: Outlines) {
    let Some(first) = colors[0] else {
        return;
    };
    if colors[1].is_none() || rect.height() <= 2.0 * CAP {
        painter.rect_filled(rect, corners, first);
        return;
    }
    let outline = rect.width();
    let bands = bands(outline, rect.top(), rect.bottom(), colors);
    let last = bands
        .iter()
        .rfind(|(_, from, _)| *from < rect.bottom() - CAP)
        .map_or(first, |(color, ..)| *color);
    let mut top = rect;
    top.max.y = rect.top() + CAP;
    let mut bottom = rect;
    bottom.min.y = rect.bottom() - CAP;
    let (above, below) = (
        CornerRadius {
            sw: 0,
            se: 0,
            ..corners
        },
        CornerRadius {
            nw: 0,
            ne: 0,
            ..corners
        },
    );
    painter.rect_filled(top, above, first);
    painter.rect_filled(bottom, below, last);
    let middle = Rect::from_min_max(top.left_bottom(), bottom.right_top());
    let mut mesh = Mesh::default();
    for (color, from, till) in bands {
        let index = mesh.vertices.len() as u32;
        for at in [
            Pos2::new(rect.right(), from),
            Pos2::new(rect.right(), till),
            Pos2::new(rect.left(), till + outline),
            Pos2::new(rect.left(), from + outline),
        ] {
            mesh.colored_vertex(at, color);
        }
        mesh.add_triangle(index, index + 1, index + 2);
        mesh.add_triangle(index, index + 2, index + 3);
    }
    painter.with_clip_rect(middle).add(Shape::mesh(mesh));
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: Color32 = Color32::RED;
    const B: Color32 = Color32::GREEN;
    const C: Color32 = Color32::BLUE;

    #[test]
    fn the_bands_follow_each_other_without_a_gap() {
        // `outline * 4` high for two colours, `outline * 6` for three.
        for (colors, order) in [
            ([Some(A), Some(B), None], vec![A, B, A, B]),
            ([Some(A), Some(B), Some(C)], vec![A, C, B, A]),
        ] {
            let bands = bands(3.0, 10.0, 60.0, colors);
            let shown: Vec<Color32> = bands.iter().take(4).map(|band| band.0).collect();
            assert_eq!(shown, order);
            assert_eq!((bands[1].1, bands[1].2), (15.0, 21.0));
            for pair in bands.windows(2) {
                assert_eq!(pair[0].2, pair[1].1);
            }
            assert!(bands[0].1 + 3.0 <= 10.0, "nothing is bare at the top");
            assert!(bands[bands.len() - 1].2 >= 60.0);
        }
    }
}
