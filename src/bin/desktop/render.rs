//! Procedural fly rendering into a premultiplied BGRA buffer.
//!
//! The overlay is small, so a tiny software rasteriser is simpler and more
//! predictable than a graphics dependency. Shapes are anti-aliased ellipses
//! blended into a transparent 32-bit buffer.

/// Per-frame visual state derived from the organism.
pub struct FlyRender {
    /// Screen-space heading in radians. Screen y points down.
    pub angle: f32,
    /// Wing-flap phase in `[0, 1]`.
    pub flap: f32,
    /// Energy in `[0, 1]`, used to desaturate the body.
    pub energy: f32,
    /// Whether the simulation is paused.
    pub paused: bool,
}

/// A food source projected into overlay pixels.
///
/// Markers are presentation only: the simulation never reads them, and the fly
/// still has to sense and reach the food through its own odour and touch
/// receptors.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FoodMarker {
    /// Screen-space centre in pixels.
    pub x: f32,
    /// Screen-space centre in pixels.
    pub y: f32,
    /// Fraction of capacity remaining, in `[0, 1]`.
    pub fill: f32,
    /// Visibility multiplier from distance, in `[0, 1]`.
    pub strength: f32,
    /// True when the source is outside the local view and pinned to the edge.
    pub edge: bool,
}

/// Draw food markers and then the fly in a premultiplied BGRA buffer.
///
/// Markers are drawn first so the fly passes in front of them. The buffer is
/// cleared before drawing.
pub fn draw_scene(
    pixels: &mut [u32],
    width: usize,
    height: usize,
    fly: &FlyRender,
    food: &[FoodMarker],
) {
    if width == 0 || height == 0 || pixels.len() < width * height {
        return;
    }
    pixels[..width * height].fill(0);
    for marker in food {
        draw_food_marker(pixels, width, height, marker);
    }
    draw_fly_body(pixels, width, height, fly);
}

/// Draw only the fly, used by tests as a reference for the food-free scene.
#[cfg(test)]
pub fn draw_fly(pixels: &mut [u32], width: usize, height: usize, fly: &FlyRender) {
    draw_scene(pixels, width, height, fly, &[]);
}

fn draw_food_marker(pixels: &mut [u32], width: usize, height: usize, marker: &FoodMarker) {
    let fill = marker.fill.clamp(0.0, 1.0);
    let strength = marker.strength.clamp(0.0, 1.0);
    if strength <= 0.0 {
        return;
    }
    if marker.edge {
        // A compact dot on the rim pointing toward a distant patch: dim halo
        // plus a brighter core that fades as the patch is depleted.
        ellipse(
            pixels,
            width,
            height,
            marker.x,
            marker.y,
            3.4,
            3.4,
            0.0,
            (0.08, 0.22, 0.10),
            0.55 * strength,
        );
        ellipse(
            pixels,
            width,
            height,
            marker.x,
            marker.y,
            2.0,
            2.0,
            0.0,
            (0.34, 0.78, 0.34),
            (0.40 + 0.40 * fill) * strength,
        );
        return;
    }

    // A small tuft: brown stem with a green canopy and a highlight. At a
    // 96-pixel overlay this reads as a tiny tree at the food position.
    let dim = (0.50 + 0.50 * fill) * strength;
    ellipse(
        pixels,
        width,
        height,
        marker.x,
        marker.y + 2.3,
        0.9,
        2.2,
        0.0,
        (0.33, 0.21, 0.09),
        0.80 * strength,
    );
    ellipse(
        pixels,
        width,
        height,
        marker.x,
        marker.y - 0.4,
        3.8,
        3.2,
        0.0,
        (0.18, 0.58, 0.23),
        dim,
    );
    ellipse(
        pixels,
        width,
        height,
        marker.x - 0.9,
        marker.y - 1.4,
        1.7,
        1.3,
        0.0,
        (0.58, 0.88, 0.48),
        0.38 * fill * strength,
    );
}

fn draw_fly_body(pixels: &mut [u32], width: usize, height: usize, fly: &FlyRender) {
    let cx = width as f32 * 0.5;
    let cy = height as f32 * 0.5;
    let angle = fly.angle;
    let cos = angle.cos();
    let sin = angle.sin();
    let to_screen = |lx: f32, ly: f32| (cx + lx * cos - ly * sin, cy + lx * sin + ly * cos);

    let energy = fly.energy.clamp(0.0, 1.0);
    let body = (
        0.34 + 0.12 * energy,
        0.21 + 0.08 * energy,
        0.09 + 0.04 * energy,
    );
    let thorax = (body.0 + 0.06, body.1 + 0.05, body.2 + 0.03);
    let head = (body.0 - 0.06, body.1 - 0.05, body.2 - 0.03);

    // Soft shadow under the whole animal.
    ellipse(
        pixels,
        width,
        height,
        cx + 3.0,
        cy + 4.0,
        18.0,
        10.0,
        angle,
        (0.0, 0.0, 0.0),
        0.22,
    );

    // Wings, drawn behind the body. The flap changes their spread and
    // transparency, which reads as motion at this size.
    for side in [-1.0f32, 1.0] {
        let (wx, wy) = to_screen(-2.0, side * 7.0);
        let wing_angle = angle + side * (0.55 + fly.flap * 0.35);
        let alpha = 0.30 + 0.18 * fly.flap;
        ellipse(
            pixels,
            width,
            height,
            wx,
            wy,
            16.0,
            5.5,
            wing_angle,
            (0.82, 0.90, 1.0),
            alpha,
        );
        ellipse(
            pixels,
            width,
            height,
            wx,
            wy,
            11.0,
            3.2,
            wing_angle,
            (0.96, 0.99, 1.0),
            alpha * 0.45,
        );
    }

    // Legs, partly hidden by the body.
    for (lx, spread) in [(-4.0f32, 7.0f32), (1.0, 8.0), (5.0, 6.5)] {
        for side in [-1.0f32, 1.0] {
            let (leg_x, leg_y) = to_screen(lx, side * spread * 0.55);
            ellipse(
                pixels,
                width,
                height,
                leg_x,
                leg_y,
                7.0,
                0.8,
                angle + side * 0.9,
                (0.16, 0.10, 0.05),
                0.72,
            );
        }
    }

    // Abdomen with darker segment stripes.
    let (abdomen_x, abdomen_y) = to_screen(-7.0, 0.0);
    ellipse(
        pixels, width, height, abdomen_x, abdomen_y, 13.0, 6.5, angle, body, 1.0,
    );
    for lx in [-13.0f32, -9.0, -5.0] {
        let (stripe_x, stripe_y) = to_screen(lx, 0.0);
        ellipse(
            pixels,
            width,
            height,
            stripe_x,
            stripe_y,
            0.9,
            5.9,
            angle,
            (0.17, 0.09, 0.03),
            0.50,
        );
    }

    // Thorax and head.
    let (thorax_x, thorax_y) = to_screen(2.0, 0.0);
    ellipse(
        pixels, width, height, thorax_x, thorax_y, 7.5, 5.6, angle, thorax, 1.0,
    );
    let (head_x, head_y) = to_screen(11.0, 0.0);
    ellipse(
        pixels, width, height, head_x, head_y, 4.6, 4.2, angle, head, 1.0,
    );

    // Compound eyes.
    for side in [-1.0f32, 1.0] {
        let (eye_x, eye_y) = to_screen(12.4, side * 2.7);
        ellipse(
            pixels,
            width,
            height,
            eye_x,
            eye_y,
            2.1,
            2.3,
            angle,
            (0.72, 0.08, 0.04),
            0.95,
        );
    }

    // Antennae.
    for side in [-1.0f32, 1.0] {
        let (antenna_x, antenna_y) = to_screen(15.5, side * 1.6);
        ellipse(
            pixels,
            width,
            height,
            antenna_x,
            antenna_y,
            5.0,
            0.45,
            angle + side * 0.28,
            (0.20, 0.12, 0.06),
            0.80,
        );
    }

    // Small specular highlight on the thorax.
    let (glint_x, glint_y) = to_screen(2.8, -1.6);
    ellipse(
        pixels,
        width,
        height,
        glint_x,
        glint_y,
        3.6,
        1.8,
        angle,
        (1.0, 1.0, 0.95),
        0.16,
    );

    if fly.paused {
        draw_pause_badge(pixels, width, height);
    }
}

fn draw_pause_badge(pixels: &mut [u32], width: usize, height: usize) {
    let cx = width as f32 - 13.0;
    let cy = 13.0;
    ellipse(
        pixels,
        width,
        height,
        cx,
        cy,
        9.0,
        9.0,
        0.0,
        (0.0, 0.0, 0.0),
        0.35,
    );
    for offset in [-2.5f32, 2.5] {
        ellipse(
            pixels,
            width,
            height,
            cx + offset,
            cy,
            1.4,
            4.4,
            0.0,
            (1.0, 1.0, 1.0),
            0.88,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn ellipse(
    pixels: &mut [u32],
    width: usize,
    height: usize,
    cx: f32,
    cy: f32,
    rx: f32,
    ry: f32,
    angle: f32,
    color: (f32, f32, f32),
    alpha: f32,
) {
    if rx <= 0.0 || ry <= 0.0 || alpha <= 0.0 {
        return;
    }
    let extent = rx.max(ry) + 1.0;
    let min_x = ((cx - extent).floor() as i32).max(0);
    let max_x = ((cx + extent).ceil() as i32).min(width as i32 - 1);
    let min_y = ((cy - extent).floor() as i32).max(0);
    let max_y = ((cy + extent).ceil() as i32).min(height as i32 - 1);
    if min_x > max_x || min_y > max_y {
        return;
    }

    let cos = angle.cos();
    let sin = angle.sin();
    let feather = rx.min(ry);
    for py in min_y..=max_y {
        for px in min_x..=max_x {
            let dx = px as f32 + 0.5 - cx;
            let dy = py as f32 + 0.5 - cy;
            let lx = dx * cos + dy * sin;
            let ly = -dx * sin + dy * cos;
            let q = (lx / rx) * (lx / rx) + (ly / ry) * (ly / ry);
            if q < 1.0 {
                let distance = q.sqrt();
                let coverage = ((1.0 - distance) * feather + 0.5).clamp(0.0, 1.0);
                blend(pixels, width, px, py, color, alpha * coverage);
            }
        }
    }
}

fn blend(pixels: &mut [u32], width: usize, x: i32, y: i32, color: (f32, f32, f32), alpha: f32) {
    if x < 0 || y < 0 {
        return;
    }
    let index = y as usize * width + x as usize;
    if index >= pixels.len() {
        return;
    }
    let alpha = alpha.clamp(0.0, 1.0);
    if alpha <= 0.0 {
        return;
    }

    let destination = pixels[index];
    let da = ((destination >> 24) & 0xff) as f32 / 255.0;
    let dr = ((destination >> 16) & 0xff) as f32 / 255.0;
    let dg = ((destination >> 8) & 0xff) as f32 / 255.0;
    let db = (destination & 0xff) as f32 / 255.0;

    let sr = color.0.clamp(0.0, 1.0) * alpha;
    let sg = color.1.clamp(0.0, 1.0) * alpha;
    let sb = color.2.clamp(0.0, 1.0) * alpha;

    let out_a = alpha + da * (1.0 - alpha);
    if out_a <= 0.0 {
        pixels[index] = 0;
        return;
    }
    let out_r = sr + dr * (1.0 - alpha);
    let out_g = sg + dg * (1.0 - alpha);
    let out_b = sb + db * (1.0 - alpha);

    let a = (out_a * 255.0).round() as u32;
    let r = (out_r * 255.0).round().min(255.0) as u32;
    let g = (out_g * 255.0).round().min(255.0) as u32;
    let b = (out_b * 255.0).round().min(255.0) as u32;
    pixels[index] = (a << 24) | (r << 16) | (g << 8) | b;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fly() -> FlyRender {
        FlyRender {
            angle: 0.3,
            flap: 0.5,
            energy: 0.8,
            paused: false,
        }
    }

    fn alpha_at(pixels: &[u32], width: usize, x: usize, y: usize) -> u32 {
        (pixels[y * width + x] >> 24) & 0xff
    }

    fn max_alpha_near(
        pixels: &[u32],
        width: usize,
        height: usize,
        cx: i32,
        cy: i32,
        radius: i32,
    ) -> u32 {
        let mut best = 0;
        for y in (cy - radius)..=(cy + radius) {
            for x in (cx - radius)..=(cx + radius) {
                if x >= 0 && y >= 0 && (x as usize) < width && (y as usize) < height {
                    best = best.max(alpha_at(pixels, width, x as usize, y as usize));
                }
            }
        }
        best
    }

    #[test]
    fn scene_without_food_matches_fly_only() {
        let mut with_scene = vec![0u32; 96 * 96];
        let mut with_fly = vec![0u32; 96 * 96];
        draw_scene(&mut with_scene, 96, 96, &fly(), &[]);
        draw_fly(&mut with_fly, 96, 96, &fly());
        assert_eq!(with_scene, with_fly);
        assert!(with_scene.iter().any(|pixel| *pixel != 0));
    }

    #[test]
    fn in_view_food_marker_draws_a_green_tuft() {
        let mut pixels = vec![0u32; 96 * 96];
        draw_scene(
            &mut pixels,
            96,
            96,
            &fly(),
            &[FoodMarker {
                x: 20.0,
                y: 70.0,
                fill: 1.0,
                strength: 1.0,
                edge: false,
            }],
        );
        assert!(max_alpha_near(&pixels, 96, 96, 20, 70, 5) > 200);
        // Green must dominate the red and blue channels of the canopy.
        let index = 70 * 96 + 20;
        let pixel = pixels[index];
        let r = (pixel >> 16) & 0xff;
        let g = (pixel >> 8) & 0xff;
        let b = pixel & 0xff;
        assert!(g > r && g > b);
    }

    #[test]
    fn depleted_food_is_dimmer_than_full_food() {
        let draw = |fill: f32| {
            let mut pixels = vec![0u32; 96 * 96];
            draw_scene(
                &mut pixels,
                96,
                96,
                &fly(),
                &[FoodMarker {
                    x: 20.0,
                    y: 70.0,
                    fill,
                    strength: 1.0,
                    edge: false,
                }],
            );
            max_alpha_near(&pixels, 96, 96, 20, 70, 5)
        };
        assert!(draw(0.0) < draw(1.0));
    }

    #[test]
    fn edge_marker_stays_inside_the_buffer() {
        let mut pixels = vec![0u32; 96 * 96];
        draw_scene(
            &mut pixels,
            96,
            96,
            &fly(),
            &[FoodMarker {
                x: 2.0,
                y: 2.0,
                fill: 0.5,
                strength: 0.5,
                edge: true,
            }],
        );
        assert!(max_alpha_near(&pixels, 96, 96, 2, 2, 5) > 0);
        assert!(alpha_at(&pixels, 96, 0, 0) > 0);
    }
}
