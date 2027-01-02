use image::{imageops::FilterType, RgbaImage};
use slint::{Image, Rgba8Pixel, SharedPixelBuffer};
use std::f32::consts::PI;

pub const MEDALLION_SIZE: u32 = 176;
const CENTER: f32 = MEDALLION_SIZE as f32 * 0.5; // 88.0
const RING_RADIUS: f32 = 73.0;
const RING_HALF_W: f32 = 5.5;
const O2_RING_RADIUS: f32 = 61.5;
const O2_RING_HALF_W: f32 = 3.0;
const INNER_SAFE_RADIUS: f32 = RING_RADIUS - RING_HALF_W - 7.0; // 60.5

const TRACK_RGB: [f32; 3] = [27.0, 37.0, 52.0];
const NEUTRAL_RING_RGB: [f32; 3] = [57.0, 74.0, 96.0];
const CYAN_RGB: [f32; 3] = [98.0, 206.0, 255.0]; // #62ceff
const GREEN_RGB: [f32; 3] = [76.0, 217.0, 132.0]; // #4cd984
const AMBER_RGB: [f32; 3] = [245.0, 178.0, 56.0]; // #f5b238
const RED_RGB: [f32; 3] = [255.0, 82.0, 94.0]; // #ff525e

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ShipVisualCacheKey {
    pub slug_key: String,
    pub is_landed: bool,
    pub shields_pct: Option<u8>,
    pub faces_pct: Vec<u8>,
    pub hull_pct: Option<u8>,
    pub combat_alert: bool,
    pub pulse_high: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct PersonVisualCacheKey {
    pub hp_pct: Option<u8>,
    pub o2_pct: Option<u8>,
    pub is_eva: bool,
    pub injury_level: u8, // 0=normal, 1=injured, 2=downed/dead
    pub is_dead: bool,
    pub pulse_high: bool,
}

#[derive(Debug, Clone)]
pub struct ShipVisualSpec {
    pub shields_ratio: Option<f32>,
    pub shield_faces: Vec<f32>,
    pub hull_ratio: Option<f32>,
    pub combat_alert: bool,
    pub pulse_high: bool,
}

impl ShipVisualSpec {
    pub fn cache_key(&self, slug: Option<&str>, is_landed: bool) -> ShipVisualCacheKey {
        ShipVisualCacheKey {
            slug_key: slug.unwrap_or("").to_string(),
            is_landed,
            shields_pct: self.shields_ratio.map(ratio_to_pct),
            faces_pct: self.shield_faces.iter().copied().map(ratio_to_pct).collect(),
            hull_pct: self.hull_ratio.map(ratio_to_pct),
            combat_alert: self.combat_alert,
            pulse_high: self.combat_alert && self.pulse_high,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct PersonVisualSpec {
    pub hp_ratio: Option<f32>,
    pub o2_ratio: Option<f32>,
    pub is_eva: bool,
    pub injury_level: u8,
    pub is_dead: bool,
    pub pulse_high: bool,
}

impl PersonVisualSpec {
    pub fn cache_key(&self) -> PersonVisualCacheKey {
        PersonVisualCacheKey {
            hp_pct: self.hp_ratio.map(ratio_to_pct),
            o2_pct: self.o2_ratio.map(ratio_to_pct),
            is_eva: self.is_eva,
            injury_level: self.injury_level,
            is_dead: self.is_dead,
            pulse_high: self.injury_level >= 2 && self.pulse_high,
        }
    }
}

fn ratio_to_pct(r: f32) -> u8 {
    (r.clamp(0.0, 1.0) * 100.0).round() as u8
}

fn shield_color(ratio: f32) -> [f32; 3] {
    if ratio > 0.50 {
        CYAN_RGB
    } else if ratio > 0.20 {
        AMBER_RGB
    } else {
        RED_RGB
    }
}

fn hp_color(ratio: f32, injury_level: u8) -> [f32; 3] {
    if injury_level >= 2 || ratio <= 0.25 {
        RED_RGB
    } else if injury_level == 1 || ratio <= 0.60 {
        AMBER_RGB
    } else {
        GREEN_RGB
    }
}

#[inline]
fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[inline]
fn blend_premul(dst: &mut [f32; 4], rgb: [f32; 3], alpha: f32) {
    let a = alpha.clamp(0.0, 1.0);
    if a <= 0.0001 {
        return;
    }
    let sr = (rgb[0] / 255.0).clamp(0.0, 1.0);
    let sg = (rgb[1] / 255.0).clamp(0.0, 1.0);
    let sb = (rgb[2] / 255.0).clamp(0.0, 1.0);
    dst[0] = sr * a + dst[0] * (1.0 - a);
    dst[1] = sg * a + dst[1] * (1.0 - a);
    dst[2] = sb * a + dst[2] * (1.0 - a);
    dst[3] = a + dst[3] * (1.0 - a);
}

fn finalize_rgba(canvas: &[[f32; 4]]) -> RgbaImage {
    let mut img = RgbaImage::new(MEDALLION_SIZE, MEDALLION_SIZE);
    for (i, p) in canvas.iter().enumerate() {
        let x = (i as u32) % MEDALLION_SIZE;
        let y = (i as u32) / MEDALLION_SIZE;
        let a = p[3].clamp(0.0, 1.0);
        let (r, g, b) = if a > 0.001 {
            (
                (p[0] / a).clamp(0.0, 1.0),
                (p[1] / a).clamp(0.0, 1.0),
                (p[2] / a).clamp(0.0, 1.0),
            )
        } else {
            (0.0, 0.0, 0.0)
        };
        img.put_pixel(
            x,
            y,
            image::Rgba([
                (r * 255.0).round() as u8,
                (g * 255.0).round() as u8,
                (b * 255.0).round() as u8,
                (a * 255.0).round() as u8,
            ]),
        );
    }
    img
}

fn rgba_to_slint_image(img: &RgbaImage) -> Image {
    let (w, h) = img.dimensions();
    let buf = SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(img.as_raw(), w, h);
    Image::from_rgba8(buf)
}

/// Returns clockwise angle in `[0, 360)` where `0°` = 12 o'clock (top / front).
#[inline]
fn angle_deg_cw_from_top(dx: f32, dy: f32) -> f32 {
    let rad = dx.atan2(-dy);
    let deg = rad.to_degrees();
    if deg < 0.0 {
        deg + 360.0
    } else {
        deg
    }
}

/// Renders a VerseMFD-style circular shield ring with a centered top-down ship image (or fallback chevron).
pub fn render_ship_medallion_rgba(
    spec: &ShipVisualSpec,
    ship_img: Option<&RgbaImage>,
) -> RgbaImage {
    let mut canvas = vec![[0.0f32; 4]; (MEDALLION_SIZE * MEDALLION_SIZE) as usize];

    let face_count = spec.shield_faces.len();
    let has_shields = face_count > 0 || spec.shields_ratio.is_some();

    for y in 0..MEDALLION_SIZE {
        for x in 0..MEDALLION_SIZE {
            let dx = x as f32 + 0.5 - CENTER;
            let dy = y as f32 + 0.5 - CENTER;
            let r = (dx * dx + dy * dy).sqrt();
            let dist = (r - RING_RADIUS).abs();
            let idx = (y * MEDALLION_SIZE + x) as usize;

            // Soft subtle inner disc backdrop
            if r < RING_RADIUS - RING_HALF_W {
                blend_premul(&mut canvas[idx], [14.0, 20.0, 30.0], 0.34);
            }

            // Combat alert crimson outer halo
            if spec.combat_alert && r > RING_RADIUS - 2.0 && r < RING_RADIUS + 14.0 {
                let falloff = ((r - (RING_RADIUS + 5.0)).abs() / 9.0).clamp(0.0, 1.0);
                let halo = (1.0 - falloff) * if spec.pulse_high { 0.48 } else { 0.22 };
                blend_premul(&mut canvas[idx], RED_RGB, halo);
            }

            if !has_shields {
                // Neutral ring for unshielded ground vehicles
                let ring_cov = 1.0 - smoothstep(RING_HALF_W - 0.8, RING_HALF_W + 0.8, dist);
                blend_premul(&mut canvas[idx], NEUTRAL_RING_RGB, ring_cov * 0.72);
                continue;
            }

            let ang = angle_deg_cw_from_top(dx, dy);

            let (in_gap, face_ratio) = if face_count >= 4 {
                // 4 quadrants rotated 45°: Front=Top, Right=Starboard, Back=Bottom, Left=Port
                let q_ang = (ang + 45.0) % 360.0;
                let within_q = q_ang % 90.0;
                let gap = !(3.5..=86.5).contains(&within_q);
                let ratio = if !(45.0..315.0).contains(&ang) {
                    spec.shield_faces[0] // Front
                } else if ang < 135.0 {
                    spec.shield_faces[3] // Right
                } else if ang < 225.0 {
                    spec.shield_faces[1] // Back
                } else {
                    spec.shield_faces[2] // Left
                };
                (gap, ratio.clamp(0.0, 1.0))
            } else if face_count == 2 {
                // 2 semicircles: Front=Top, Back=Bottom with gaps at 3 & 9 o'clock
                let gap = (86.0..=94.0).contains(&ang) || (266.0..=274.0).contains(&ang);
                let ratio = if !(90.0..270.0).contains(&ang) {
                    spec.shield_faces[0]
                } else {
                    spec.shield_faces[1]
                };
                (gap, ratio.clamp(0.0, 1.0))
            } else {
                // Single bubble shield
                let ratio = spec
                    .shield_faces
                    .first()
                    .copied()
                    .or(spec.shields_ratio)
                    .unwrap_or(0.0)
                    .clamp(0.0, 1.0);
                (false, ratio)
            };

            if in_gap {
                continue;
            }

            // Track ring
            let track_cov = 1.0 - smoothstep(RING_HALF_W - 0.8, RING_HALF_W + 0.8, dist);
            blend_premul(&mut canvas[idx], TRACK_RGB, track_cov * 0.85);

            if face_ratio >= 0.01 {
                let col = shield_color(face_ratio);
                // Soft glow around active shield ring
                if dist < RING_HALF_W + 9.0 {
                    let g = ((RING_HALF_W + 9.0 - dist) / (RING_HALF_W + 9.0)).clamp(0.0, 1.0);
                    let glow_alpha = g * g * (0.28 + 0.14 * face_ratio);
                    blend_premul(&mut canvas[idx], col, glow_alpha);
                }
                let intensity = 0.45 + 0.55 * face_ratio;
                blend_premul(&mut canvas[idx], col, track_cov * intensity);
            }
        }
    }

    // Composite top-down ship image scaled to fit safely inside INNER_SAFE_RADIUS
    if let Some(ship) = ship_img {
        composite_ship_image(&mut canvas, ship, spec.hull_ratio);
    } else {
        draw_fallback_ship_chevron(&mut canvas, spec.hull_ratio);
    }

    finalize_rgba(&canvas)
}

pub fn render_ship_medallion(spec: &ShipVisualSpec, ship_img: Option<&RgbaImage>) -> Image {
    let rgba = render_ship_medallion_rgba(spec, ship_img);
    rgba_to_slint_image(&rgba)
}

fn composite_ship_image(canvas: &mut [[f32; 4]], ship: &RgbaImage, hull_ratio: Option<f32>) {
    let (sw, sh) = ship.dimensions();
    if sw == 0 || sh == 0 {
        return;
    }

    let half_w = sw as f32 * 0.5;
    let half_h = sh as f32 * 0.5;
    let mut max_r = 1.0f32;
    let mut found_opaque = false;

    for (x, y, p) in ship.enumerate_pixels() {
        if p[3] > 16 {
            found_opaque = true;
            let dx = x as f32 + 0.5 - half_w;
            let dy = y as f32 + 0.5 - half_h;
            let r = (dx * dx + dy * dy).sqrt();
            if r > max_r {
                max_r = r;
            }
        }
    }

    if !found_opaque {
        max_r = (half_w * half_w + half_h * half_h).sqrt().max(1.0);
    }

    let scale = (INNER_SAFE_RADIUS / max_r).min((INNER_SAFE_RADIUS * 2.0) / sw.max(sh) as f32);
    let tw = ((sw as f32 * scale).round() as u32).max(1);
    let th = ((sh as f32 * scale).round() as u32).max(1);
    let resized = image::imageops::resize(ship, tw, th, FilterType::Lanczos3);

    let ox = ((MEDALLION_SIZE as f32 - tw as f32) * 0.5).round() as i32;
    let oy = ((MEDALLION_SIZE as f32 - th as f32) * 0.5).round() as i32;

    let dmg_tint = match hull_ratio {
        Some(h) if h < 0.45 => ((0.45 - h.clamp(0.0, 0.45)) / 0.45) * 0.38,
        _ => 0.0,
    };

    for (x, y, p) in resized.enumerate_pixels() {
        let a = p[3] as f32 / 255.0;
        if a <= 0.005 {
            continue;
        }
        let cx = ox + x as i32;
        let cy = oy + y as i32;
        if cx < 0 || cy < 0 || cx >= MEDALLION_SIZE as i32 || cy >= MEDALLION_SIZE as i32 {
            continue;
        }
        let mut rgb = [p[0] as f32, p[1] as f32, p[2] as f32];
        if dmg_tint > 0.0 {
            rgb[0] = rgb[0] * (1.0 - dmg_tint) + RED_RGB[0] * dmg_tint;
            rgb[1] = rgb[1] * (1.0 - dmg_tint) + RED_RGB[1] * dmg_tint;
            rgb[2] = rgb[2] * (1.0 - dmg_tint) + RED_RGB[2] * dmg_tint;
        }
        let idx = (cy as u32 * MEDALLION_SIZE + cx as u32) as usize;
        blend_premul(&mut canvas[idx], rgb, a);
    }
}

fn draw_fallback_ship_chevron(canvas: &mut [[f32; 4]], hull_ratio: Option<f32>) {
    let base_rgb = match hull_ratio {
        Some(h) if h < 0.35 => [212.0, 120.0, 126.0],
        Some(h) if h < 0.65 => [206.0, 184.0, 146.0],
        _ => [166.0, 178.0, 194.0],
    };

    // Clean monochrome top-down spacecraft silhouette pointing UP
    for y in 36..140 {
        for x in 42..134 {
            let nx = (x as f32 + 0.5 - CENTER) / 42.0; // [-1, 1]
            let ny = (y as f32 + 0.5 - CENTER) / 46.0; // [-1, 1], -1 = nose
            let ax = nx.abs();

            // Delta fuselage + swept wings
            let hull_half = if ny < -0.1 {
                ((ny + 0.95) * 0.42).max(0.0)
            } else if ny < 0.55 {
                0.35 + (ny + 0.1) * 0.95
            } else if ny < 0.78 {
                (0.95 - (ny - 0.55) * 1.9).max(0.28)
            } else if ny < 0.92 {
                0.28 - (ny - 0.78) * 1.2
            } else {
                0.0
            };

            let in_wing_notch = ny > 0.62 && ax < 0.22;
            if hull_half > 0.01 && ax <= hull_half && !in_wing_notch {
                let edge_dist = (hull_half - ax).min(1.0);
                let cov = smoothstep(0.0, 0.05, edge_dist);
                // Center ridge highlight for subtle 3D clay look
                let shade = 0.78 + 0.22 * (1.0 - ax / hull_half.max(0.01));
                let col = [
                    base_rgb[0] * shade,
                    base_rgb[1] * shade,
                    base_rgb[2] * shade,
                ];
                let idx = (y * MEDALLION_SIZE + x) as usize;
                blend_premul(&mut canvas[idx], col, cov * 0.95);

                // Dark cockpit canopy
                if (-0.52..-0.18).contains(&ny) && ax < 0.12 - (ny + 0.35).abs() * 0.25 {
                    blend_premul(&mut canvas[idx], [28.0, 36.0, 48.0], cov * 0.85);
                }
            }
        }
    }
}

/// Renders a matching VerseMFD-style FPS/EVA person medallion with HP outer ring, optional O2 arc,
/// monochrome pilot silhouette, and clear medical emergency state when injured/downed.
pub fn render_person_medallion_rgba(spec: &PersonVisualSpec) -> RgbaImage {
    let mut canvas = vec![[0.0f32; 4]; (MEDALLION_SIZE * MEDALLION_SIZE) as usize];
    let has_known_hp = spec.hp_ratio.is_some() || spec.injury_level > 0;
    let hp_r = spec
        .hp_ratio
        .unwrap_or(if spec.injury_level >= 2 { 0.0 } else { 1.0 })
        .clamp(0.0, 1.0);
    let ring_col = hp_color(hp_r, spec.injury_level);
    let show_o2 = spec.is_eva || spec.o2_ratio.is_some_and(|o| o < 0.65);

    for y in 0..MEDALLION_SIZE {
        for x in 0..MEDALLION_SIZE {
            let dx = x as f32 + 0.5 - CENTER;
            let dy = y as f32 + 0.5 - CENTER;
            let r = (dx * dx + dy * dy).sqrt();
            let dist = (r - RING_RADIUS).abs();
            let idx = (y * MEDALLION_SIZE + x) as usize;

            if r < RING_RADIUS - RING_HALF_W {
                let bg = if spec.injury_level >= 2 {
                    if spec.pulse_high {
                        [62.0, 18.0, 24.0]
                    } else {
                        [44.0, 14.0, 18.0]
                    }
                } else {
                    [14.0, 20.0, 30.0]
                };
                blend_premul(&mut canvas[idx], bg, if spec.injury_level >= 2 { 0.72 } else { 0.34 });
            }

            // Downed outer emergency halo
            if spec.injury_level >= 2 && r > RING_RADIUS - 3.0 && r < RING_RADIUS + 14.0 {
                let f = (1.0 - (r - (RING_RADIUS + 4.0)).abs() / 10.0).clamp(0.0, 1.0);
                let halo = f * if spec.pulse_high { 0.55 } else { 0.25 };
                blend_premul(&mut canvas[idx], RED_RGB, halo);
            }

            // Outer HP track
            let track_cov = 1.0 - smoothstep(RING_HALF_W - 0.8, RING_HALF_W + 0.8, dist);
            let ang = angle_deg_cw_from_top(dx, dy);

            if !has_known_hp {
                blend_premul(&mut canvas[idx], NEUTRAL_RING_RGB, track_cov * 0.72);
            } else {
                blend_premul(&mut canvas[idx], TRACK_RGB, track_cov * 0.88);

                let fill_deg = if spec.injury_level >= 2 {
                    360.0 // Full pulsing crimson emergency ring when downed/dead
                } else {
                    hp_r * 360.0
                };

                if fill_deg > 1.0 && ang <= fill_deg {
                    if dist < RING_HALF_W + 8.0 {
                        let g = ((RING_HALF_W + 8.0 - dist) / (RING_HALF_W + 8.0)).clamp(0.0, 1.0);
                        let glow_alpha = g * g * if spec.injury_level >= 2 {
                            if spec.pulse_high { 0.48 } else { 0.24 }
                        } else {
                            0.26
                        };
                        blend_premul(&mut canvas[idx], ring_col, glow_alpha);
                    }
                    blend_premul(&mut canvas[idx], ring_col, track_cov * 0.96);
                }
            }

            // Inner O2 arc for EVA or low oxygen
            if show_o2 {
                if let Some(o2) = spec.o2_ratio {
                    let o2_r = o2.clamp(0.0, 1.0);
                    let o2_dist = (r - O2_RING_RADIUS).abs();
                    let o2_cov = 1.0 - smoothstep(O2_RING_HALF_W - 0.7, O2_RING_HALF_W + 0.7, o2_dist);
                    blend_premul(&mut canvas[idx], TRACK_RGB, o2_cov * 0.7);
                    if ang <= o2_r * 360.0 {
                        let o2_col = if o2_r <= 0.20 {
                            RED_RGB
                        } else if o2_r <= 0.40 {
                            AMBER_RGB
                        } else {
                            CYAN_RGB
                        };
                        blend_premul(&mut canvas[idx], o2_col, o2_cov * 0.92);
                    }
                }
            }
        }
    }

    draw_person_silhouette(&mut canvas, spec.injury_level, spec.is_dead);
    finalize_rgba(&canvas)
}

pub fn render_person_medallion(spec: &PersonVisualSpec) -> Image {
    let rgba = render_person_medallion_rgba(spec);
    rgba_to_slint_image(&rgba)
}

fn draw_rounded_capsule_sdf(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32, r: f32) -> f32 {
    let pax = px - ax;
    let pay = py - ay;
    let bax = bx - ax;
    let bay = by - ay;
    let h = ((pax * bax + pay * bay) / (bax * bax + bay * bay).max(0.0001)).clamp(0.0, 1.0);
    let dx = pax - bax * h;
    let dy = pay - bay * h;
    (dx * dx + dy * dy).sqrt() - r
}

fn draw_person_silhouette(canvas: &mut [[f32; 4]], injury_level: u8, is_dead: bool) {
    let body_rgb = match injury_level {
        2 => [228.0, 118.0, 126.0],
        1 => [232.0, 188.0, 118.0],
        _ => [186.0, 196.0, 208.0],
    };

    for y in 34..144 {
        for x in 48..128 {
            let px = x as f32 + 0.5 - CENTER;
            let py = y as f32 + 0.5 - CENTER;

            // Helmet / head
            let d_head = ((px * px) + (py + 29.0) * (py + 29.0)).sqrt() - 12.5;
            // Neck / upper torso + armored shoulders
            let d_shoulders = draw_rounded_capsule_sdf(px, py, -17.5, -10.0, 17.5, -10.0, 7.5);
            let d_torso = draw_rounded_capsule_sdf(px, py, 0.0, -9.0, 0.0, 14.0, 13.0);
            // Arms
            let d_arm_l = draw_rounded_capsule_sdf(px, py, -20.0, -6.0, -23.0, 20.0, 5.2);
            let d_arm_r = draw_rounded_capsule_sdf(px, py, 20.0, -6.0, 23.0, 20.0, 5.2);
            // Legs
            let d_leg_l = draw_rounded_capsule_sdf(px, py, -7.8, 17.0, -9.5, 44.0, 6.0);
            let d_leg_r = draw_rounded_capsule_sdf(px, py, 7.8, 17.0, 9.5, 44.0, 6.0);

            let d_body = d_head
                .min(d_shoulders)
                .min(d_torso)
                .min(d_arm_l)
                .min(d_arm_r)
                .min(d_leg_l)
                .min(d_leg_r);

            if d_body < 1.0 {
                let cov = 1.0 - smoothstep(-0.7, 0.9, d_body);
                // Subtle monochrome vertical shading like FleetYards renders
                let shade = 0.80 + 0.20 * (1.0 - (px.abs() / 24.0).clamp(0.0, 1.0));
                let col = [body_rgb[0] * shade, body_rgb[1] * shade, body_rgb[2] * shade];
                let idx = (y * MEDALLION_SIZE + x) as usize;
                blend_premul(&mut canvas[idx], col, cov * 0.96);

                // Dark helmet visor slit
                let d_visor = draw_rounded_capsule_sdf(px, py, -5.5, -29.0, 5.5, -29.0, 3.6);
                if d_visor < 0.8 {
                    let vcov = 1.0 - smoothstep(-0.5, 0.7, d_visor);
                    blend_premul(&mut canvas[idx], [28.0, 35.0, 46.0], vcov * 0.88);
                }
            }
        }
    }

    // Emergency badge overlay for incapacitated / dead players
    if injury_level >= 2 {
        let bx = CENTER;
        let by = CENTER + 2.0;
        let badge_r = 16.0;
        for y in 68..112 {
            for x in 66..110 {
                let dx = x as f32 + 0.5 - bx;
                let dy = y as f32 + 0.5 - by;
                let d = (dx * dx + dy * dy).sqrt() - badge_r;
                if d < 1.0 {
                    let cov = 1.0 - smoothstep(-0.7, 0.9, d);
                    let idx = (y * MEDALLION_SIZE + x) as usize;
                    blend_premul(&mut canvas[idx], [185.0, 28.0, 44.0], cov * 0.96);

                    if is_dead {
                        // Crisp white X
                        let d1 = draw_rounded_capsule_sdf(dx, dy, -6.5, -6.5, 6.5, 6.5, 2.2);
                        let d2 = draw_rounded_capsule_sdf(dx, dy, -6.5, 6.5, 6.5, -6.5, 2.2);
                        let xd = d1.min(d2);
                        if xd < 0.8 {
                            let xcov = 1.0 - smoothstep(-0.5, 0.7, xd);
                            blend_premul(&mut canvas[idx], [255.0, 240.0, 242.0], xcov);
                        }
                    } else {
                        // Crisp white medical cross
                        let dc1 = draw_rounded_capsule_sdf(dx, dy, -8.0, 0.0, 8.0, 0.0, 2.8);
                        let dc2 = draw_rounded_capsule_sdf(dx, dy, 0.0, -8.0, 0.0, 8.0, 2.8);
                        let cd = dc1.min(dc2);
                        if cd < 0.8 {
                            let ccov = 1.0 - smoothstep(-0.5, 0.7, cd);
                            blend_premul(&mut canvas[idx], [255.0, 246.0, 246.0], ccov);
                        }
                    }
                }
            }
        }
    }
}

#[allow(dead_code)]
fn _keep_pi() -> f32 {
    PI
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_four_face_shield_colors_correctly() {
        let spec = ShipVisualSpec {
            shields_ratio: Some(0.75),
            shield_faces: vec![1.0, 0.1, 0.4, 0.9], // Front=cyan, Back=red, Left=amber, Right=cyan
            hull_ratio: Some(1.0),
            combat_alert: false,
            pulse_high: false,
        };
        let img = render_ship_medallion_rgba(&spec, None);
        assert_eq!(img.dimensions(), (MEDALLION_SIZE, MEDALLION_SIZE));

        // Top pixel (front face = 1.0 -> cyan)
        let top = img.get_pixel(88, 15);
        assert!(top[2] > top[0], "front face should be cyan, got {:?}", top);

        // Bottom pixel (back face = 0.1 -> red)
        let bottom = img.get_pixel(88, 161);
        assert!(bottom[0] > bottom[2], "back face should be red, got {:?}", bottom);

        // Left pixel (left face = 0.4 -> amber)
        let left = img.get_pixel(15, 88);
        assert!(
            left[0] > 180 && left[1] > 120 && left[2] < 110,
            "left face should be amber, got {:?}",
            left
        );
    }

    #[test]
    fn composite_ship_stays_inside_shield_ring() {
        let ship = RgbaImage::from_pixel(120, 60, image::Rgba([200, 200, 200, 255]));
        let spec = ShipVisualSpec {
            shields_ratio: None,
            shield_faces: Vec::new(),
            hull_ratio: Some(1.0),
            combat_alert: false,
            pulse_high: false,
        };
        let img = render_ship_medallion_rgba(&spec, Some(&ship));
        // Just inside the shield ring (r ~ 64px from center) should be mostly transparent/backdrop, not solid ship grey.
        let p = img.get_pixel(88 + 64, 88);
        assert!(p[3] < 150, "ship sprite should not touch ring radius, got {:?}", p);
    }

    #[test]
    fn renders_person_medallion_states_cleanly() {
        for (hp, o2, eva, lvl, dead) in [
            (Some(0.95), None, false, 0, false),
            (Some(0.88), Some(0.45), true, 0, false),
            (Some(0.28), Some(0.80), false, 1, false),
            (Some(0.0), Some(0.10), true, 2, false),
            (Some(0.0), None, false, 2, true),
        ] {
            let img = render_person_medallion_rgba(&PersonVisualSpec {
                hp_ratio: hp,
                o2_ratio: o2,
                is_eva: eva,
                injury_level: lvl,
                is_dead: dead,
                pulse_high: true,
            });
            assert_eq!(img.dimensions(), (MEDALLION_SIZE, MEDALLION_SIZE));
            // Center pixel must contain visible silhouette or medical badge
            assert!(img.get_pixel(88, 88)[3] > 200);
        }
    }

    #[test]
    fn person_medallion_hp_ring_colors_and_unknown_hp_fallback() {
        let top_pixel = |hp: Option<f32>, injury_level: u8| {
            let img = render_person_medallion_rgba(&PersonVisualSpec {
                hp_ratio: hp,
                o2_ratio: None,
                is_eva: false,
                injury_level,
                is_dead: false,
                pulse_high: false,
            });
            *img.get_pixel(88, 15)
        };

        let green = top_pixel(Some(1.0), 0);
        assert!(
            green[1] > green[0] && green[1] > green[2],
            "100% HP ring should be green, got {:?}",
            green
        );

        let amber = top_pixel(Some(0.45), 0);
        assert!(
            amber[0] > amber[1] && amber[1] > amber[2],
            "45% HP ring should be amber, got {:?}",
            amber
        );

        let red = top_pixel(Some(0.20), 0);
        assert!(
            red[0] > 180 && red[1] < 130 && red[2] < 130,
            "20% HP ring should be red, got {:?}",
            red
        );

        let neutral = top_pixel(None, 0);
        assert!(
            neutral[2] > neutral[1] && neutral[1] > neutral[0] && neutral[2] < 140,
            "unknown HP ring should be neutral grey-blue, got {:?}",
            neutral
        );
    }
}
