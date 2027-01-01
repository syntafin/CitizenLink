use crate::economy::EconomySession;
use crate::i18n::Language;
use chrono::{DateTime, Local};
use slint::{Image, Rgba8Pixel, SharedPixelBuffer};

const CANVAS_W: u32 = 1120;
const CANVAS_H: u32 = 320;
const PAD_X: f32 = 24.0;
const PAD_Y: f32 = 26.0;

const BG_COLOR: [u8; 3] = [0x1b, 0x1e, 0x23];
const GRID_COLOR: [u8; 3] = [0x2b, 0x30, 0x3a];
const ACCENT_COLOR: [u8; 3] = [0x4c, 0xc2, 0xff];
const OK_COLOR: [u8; 3] = [0x4c, 0xd9, 0x84];
const ERR_COLOR: [u8; 3] = [0xf0, 0x6a, 0x6a];
const WARN_COLOR: [u8; 3] = [0xf5, 0xb2, 0x38];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChartPoint {
    pub balance: i64,
    pub timestamp_unix: i64,
    pub delta_sign: i8,
    pub is_offline_jump_from_prev: bool,
}

#[derive(Clone)]
pub struct RenderedWealthChart {
    pub image: Image,
    pub y_max_label: String,
    pub y_mid_label: String,
    pub y_min_label: String,
    pub x_start_label: String,
    pub x_mid_label: String,
    pub x_end_label: String,
    pub has_offline_jump: bool,
}

fn sign_i64(v: i64) -> i8 {
    if v > 0 {
        1
    } else if v < 0 {
        -1
    } else {
        0
    }
}

pub fn build_chart_points(
    sessions: &[&EconomySession],
    single_session_detail: bool,
) -> Vec<ChartPoint> {
    if sessions.is_empty() {
        return Vec::new();
    }

    let total_tx: usize = sessions.iter().map(|s| s.transactions.len()).sum();
    let use_tx_detail = sessions.len() == 1 && (single_session_detail || total_tx > 0)
        || (sessions.len() >= 2 && total_tx > 0 && total_tx <= 60);

    if use_tx_detail {
        let mut pts = Vec::with_capacity(total_tx + sessions.len() * 2 + 1);
        for (i, s) in sessions.iter().enumerate() {
            if i == 0 {
                pts.push(ChartPoint {
                    balance: s.start_balance,
                    timestamp_unix: s.started_at_unix,
                    delta_sign: 0,
                    is_offline_jump_from_prev: false,
                });
            } else if s.offline_delta.is_some_and(|d| d != 0) {
                pts.push(ChartPoint {
                    balance: s.start_balance,
                    timestamp_unix: s.started_at_unix,
                    delta_sign: 0,
                    is_offline_jump_from_prev: true,
                });
            } else if s.transactions.is_empty() {
                pts.push(ChartPoint {
                    balance: s.start_balance,
                    timestamp_unix: s.started_at_unix,
                    delta_sign: 0,
                    is_offline_jump_from_prev: false,
                });
            }

            for tx in &s.transactions {
                pts.push(ChartPoint {
                    balance: tx.balance_after,
                    timestamp_unix: tx.timestamp_unix,
                    delta_sign: sign_i64(tx.delta),
                    is_offline_jump_from_prev: false,
                });
            }

            let end_ts = s.last_seen_at_unix.max(s.started_at_unix);
            let need_end = match pts.last() {
                Some(last) => {
                    last.balance != s.end_balance
                        || (s.transactions.is_empty() && last.timestamp_unix != end_ts)
                }
                None => true,
            };
            if need_end {
                pts.push(ChartPoint {
                    balance: s.end_balance,
                    timestamp_unix: end_ts,
                    delta_sign: sign_i64(s.net_delta()),
                    is_offline_jump_from_prev: false,
                });
            }
        }
        return pts;
    }

    let mut pts = Vec::with_capacity(sessions.len() * 2 + 1);
    pts.push(ChartPoint {
        balance: sessions[0].start_balance,
        timestamp_unix: sessions[0].started_at_unix,
        delta_sign: 0,
        is_offline_jump_from_prev: false,
    });

    for (i, s) in sessions.iter().enumerate() {
        if i > 0 && s.offline_delta.is_some_and(|d| d != 0) {
            pts.push(ChartPoint {
                balance: s.start_balance,
                timestamp_unix: s.started_at_unix,
                delta_sign: 0,
                is_offline_jump_from_prev: true,
            });
        }
        pts.push(ChartPoint {
            balance: s.end_balance,
            timestamp_unix: s.last_seen_at_unix.max(s.started_at_unix),
            delta_sign: sign_i64(s.net_delta()),
            is_offline_jump_from_prev: false,
        });
    }

    pts
}

fn format_thousands_sep(value: i64, sep: char) -> String {
    let neg = value < 0;
    let digits = value.unsigned_abs().to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3 + 1);
    if neg {
        out.push('-');
    }
    let len = digits.len();
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (len - i) % 3 == 0 {
            out.push(sep);
        }
        out.push(ch);
    }
    out
}

pub fn format_axis_auec(value: i64, y_min: i64, y_max: i64, lang: Language) -> String {
    let span = y_max.saturating_sub(y_min).abs();
    if y_max >= 1_000_000 && span < y_max / 10 {
        let sep = if matches!(lang, Language::En) {
            ','
        } else {
            '.'
        };
        return format_thousands_sep(value, sep);
    }
    format_compact_auec(value, lang)
}

pub fn format_compact_auec(value: i64, lang: Language) -> String {
    let neg = value < 0;
    let abs = value.unsigned_abs() as f64;
    let sign = if neg { "-" } else { "" };
    let sep = if matches!(lang, Language::En) {
        '.'
    } else {
        ','
    };

    if abs >= 1_000_000_000.0 {
        let num = format!("{:.2}", abs / 1_000_000_000.0).replace('.', &sep.to_string());
        match lang {
            Language::De => format!("{sign}{num} Mrd."),
            Language::Fr => format!("{sign}{num} Md"),
            Language::En => format!("{sign}{num}B"),
        }
    } else if abs >= 1_000_000.0 {
        let num = format!("{:.1}", abs / 1_000_000.0).replace('.', &sep.to_string());
        match lang {
            Language::De => format!("{sign}{num} Mio."),
            Language::Fr => format!("{sign}{num} M"),
            Language::En => format!("{sign}{num}M"),
        }
    } else if abs >= 10_000.0 {
        let num = format!("{:.0}", abs / 1_000.0);
        format!("{sign}{num}k")
    } else if abs >= 1_000.0 {
        let num = format!("{:.1}", abs / 1_000.0).replace('.', &sep.to_string());
        format!("{sign}{num}k")
    } else {
        format!("{sign}{}", value.unsigned_abs())
    }
}

fn format_axis_time(ts_unix: i64, same_day: bool, short_span: bool, lang: Language) -> String {
    let Some(dt_utc) = DateTime::from_timestamp(ts_unix, 0) else {
        return String::new();
    };
    let local: DateTime<Local> = dt_utc.with_timezone(&Local);
    if same_day {
        local.format("%H:%M").to_string()
    } else if short_span {
        if matches!(lang, Language::En) {
            local.format("%m-%d %H:%M").to_string()
        } else {
            local.format("%d.%m. %H:%M").to_string()
        }
    } else if matches!(lang, Language::En) {
        local.format("%Y-%m-%d").to_string()
    } else {
        local.format("%d.%m.%Y").to_string()
    }
}

#[inline]
fn blend_pixel(buf: &mut [u8], x: i32, y: i32, color: [u8; 3], alpha: f32) {
    if x < 0 || y < 0 || x >= CANVAS_W as i32 || y >= CANVAS_H as i32 {
        return;
    }
    let a = alpha.clamp(0.0, 1.0);
    if a <= 0.001 {
        return;
    }
    let idx = ((y as u32 * CANVAS_W + x as u32) * 4) as usize;
    let inv = 1.0 - a;
    buf[idx] = (buf[idx] as f32 * inv + color[0] as f32 * a).round() as u8;
    buf[idx + 1] = (buf[idx + 1] as f32 * inv + color[1] as f32 * a).round() as u8;
    buf[idx + 2] = (buf[idx + 2] as f32 * inv + color[2] as f32 * a).round() as u8;
    buf[idx + 3] = 255;
}

fn draw_h_line(buf: &mut [u8], y: i32, x0: i32, x1: i32, color: [u8; 3], alpha: f32) {
    for x in x0.max(0)..=x1.min(CANVAS_W as i32 - 1) {
        blend_pixel(buf, x, y, color, alpha);
    }
}

fn draw_area_fill(
    buf: &mut [u8],
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    bottom_y: f32,
    include_right: bool,
) {
    let min_x = x0.min(x1).floor().max(0.0) as i32;
    let raw_max_x = x0.max(x1).ceil().min(CANVAS_W as f32 - 1.0) as i32;
    let end_x = if include_right {
        raw_max_x + 1
    } else {
        raw_max_x
    };
    let dx = x1 - x0;
    let total_h = (bottom_y - PAD_Y).max(1.0);

    for x in min_x..end_x {
        let t = if dx.abs() < 0.001 {
            0.0
        } else {
            ((x as f32 - x0) / dx).clamp(0.0, 1.0)
        };
        let top_y = y0 + (y1 - y0) * t;
        let y_start = top_y.ceil().max(0.0) as i32;
        let y_end = bottom_y.floor().min(CANVAS_H as f32 - 1.0) as i32;
        for y in y_start..=y_end {
            let frac = ((bottom_y - y as f32) / total_h).clamp(0.0, 1.0);
            let alpha = 0.02 + frac * 0.20;
            blend_pixel(buf, x, y, ACCENT_COLOR, alpha);
        }
    }
}

fn draw_aa_segment(
    buf: &mut [u8],
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    color: [u8; 3],
    thickness: f32,
    dashed: bool,
) {
    let half = thickness * 0.5;
    let margin = (half + 1.5).ceil() as i32;
    let min_x = (x0.min(x1) as i32 - margin).max(0);
    let max_x = (x0.max(x1) as i32 + margin).min(CANVAS_W as i32 - 1);
    let min_y = (y0.min(y1) as i32 - margin).max(0);
    let max_y = (y0.max(y1) as i32 + margin).min(CANVAS_H as i32 - 1);

    let dx = x1 - x0;
    let dy = y1 - y0;
    let len_sq = dx * dx + dy * dy;
    let len = len_sq.sqrt();

    for y in min_y..=max_y {
        for x in min_x..=max_x {
            let px = x as f32 + 0.5;
            let py = y as f32 + 0.5;
            let (dist, proj_len) = if len_sq < 0.0001 {
                (((px - x0).powi(2) + (py - y0).powi(2)).sqrt(), 0.0)
            } else {
                let t = (((px - x0) * dx + (py - y0) * dy) / len_sq).clamp(0.0, 1.0);
                let cx = x0 + t * dx;
                let cy = y0 + t * dy;
                (((px - cx).powi(2) + (py - cy).powi(2)).sqrt(), t * len)
            };

            if dashed {
                let pattern_pos = proj_len % 18.0;
                if pattern_pos > 10.0 {
                    continue;
                }
            }

            let coverage = (half + 0.75 - dist).clamp(0.0, 1.0);
            if coverage > 0.0 {
                blend_pixel(buf, x, y, color, coverage);
            }
        }
    }
}

fn draw_circle(buf: &mut [u8], cx: f32, cy: f32, radius: f32, color: [u8; 3]) {
    let margin = (radius + 1.5).ceil() as i32;
    let min_x = (cx as i32 - margin).max(0);
    let max_x = (cx as i32 + margin).min(CANVAS_W as i32 - 1);
    let min_y = (cy as i32 - margin).max(0);
    let max_y = (cy as i32 + margin).min(CANVAS_H as i32 - 1);

    for y in min_y..=max_y {
        for x in min_x..=max_x {
            let px = x as f32 + 0.5;
            let py = y as f32 + 0.5;
            let dist = ((px - cx).powi(2) + (py - cy).powi(2)).sqrt();
            let coverage = (radius + 0.75 - dist).clamp(0.0, 1.0);
            if coverage > 0.0 {
                blend_pixel(buf, x, y, color, coverage);
            }
        }
    }
}

pub fn render_wealth_chart(points: &[ChartPoint], lang: Language) -> RenderedWealthChart {
    let mut raw = vec![0u8; (CANVAS_W * CANVAS_H * 4) as usize];
    for chunk in raw.chunks_exact_mut(4) {
        chunk[0] = BG_COLOR[0];
        chunk[1] = BG_COLOR[1];
        chunk[2] = BG_COLOR[2];
        chunk[3] = 255;
    }

    let plot_left = PAD_X;
    let plot_right = CANVAS_W as f32 - PAD_X;
    let plot_top = PAD_Y;
    let plot_bottom = CANVAS_H as f32 - PAD_Y;
    let plot_mid_y = (plot_top + plot_bottom) * 0.5;

    for gy in [plot_top.round() as i32, plot_mid_y.round() as i32, plot_bottom.round() as i32] {
        draw_h_line(&mut raw, gy, plot_left as i32, plot_right as i32, GRID_COLOR, 1.0);
    }

    if points.is_empty() {
        let buf = SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(&raw, CANVAS_W, CANVAS_H);
        return RenderedWealthChart {
            image: Image::from_rgba8(buf),
            y_max_label: String::new(),
            y_mid_label: String::new(),
            y_min_label: String::new(),
            x_start_label: String::new(),
            x_mid_label: String::new(),
            x_end_label: String::new(),
            has_offline_jump: false,
        };
    }

    let raw_min = points.iter().map(|p| p.balance).min().unwrap_or(0);
    let raw_max = points.iter().map(|p| p.balance).max().unwrap_or(0);
    let (y_min, y_max) = if raw_min == raw_max {
        let pad = (raw_max.abs() / 20).max(10_000);
        ((raw_min - pad).max(0), raw_max + pad)
    } else {
        let span = raw_max - raw_min;
        let pad = (span as f64 * 0.10).round() as i64;
        ((raw_min - pad).max(0), raw_max + pad)
    };
    let y_mid = (y_min + y_max) / 2;
    let y_span = (y_max - y_min).max(1) as f64;

    let coords: Vec<(f32, f32, &ChartPoint)> = if points.len() == 1 {
        let p = &points[0];
        let y = plot_top + ((y_max - p.balance) as f64 / y_span) as f32 * (plot_bottom - plot_top);
        vec![(plot_left, y, p), (plot_right, y, p)]
    } else {
        let step_x = (plot_right - plot_left) / (points.len() - 1) as f32;
        points
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let x = plot_left + i as f32 * step_x;
                let y = plot_top
                    + ((y_max - p.balance) as f64 / y_span) as f32 * (plot_bottom - plot_top);
                (x, y, p)
            })
            .collect()
    };

    let mut has_offline_jump = false;

    // Area fill first so lines sit cleanly on top (avoid double-blending shared X boundaries).
    let seg_count = coords.len().saturating_sub(1);
    for (i, pair) in coords.windows(2).enumerate() {
        let (x0, y0, _) = pair[0];
        let (x1, y1, p1) = pair[1];
        if p1.is_offline_jump_from_prev {
            has_offline_jump = true;
        } else {
            let next_is_jump = coords
                .get(i + 2)
                .is_some_and(|p| p.2.is_offline_jump_from_prev);
            let include_right = i + 1 == seg_count || next_is_jump;
            draw_area_fill(&mut raw, x0, y0, x1, y1, plot_bottom, include_right);
        }
    }

    // Crisp anti-aliased line segments.
    for pair in coords.windows(2) {
        let (x0, y0, _) = pair[0];
        let (x1, y1, p1) = pair[1];
        if p1.is_offline_jump_from_prev {
            draw_aa_segment(&mut raw, x0, y0, x1, y1, WARN_COLOR, 2.5, true);
        } else {
            draw_aa_segment(&mut raw, x0, y0, x1, y1, ACCENT_COLOR, 2.8, false);
        }
    }

    // Point markers (thinned cleanly when > 40 points).
    let marker_step = if coords.len() > 40 {
        (coords.len() / 24).max(2)
    } else {
        1
    };
    let last_idx = coords.len().saturating_sub(1);
    for (i, (x, y, p)) in coords.iter().enumerate() {
        if i == 0 || i == last_idx || i % marker_step == 0 {
            let dot_color = if p.delta_sign > 0 {
                OK_COLOR
            } else if p.delta_sign < 0 {
                ERR_COLOR
            } else {
                ACCENT_COLOR
            };
            draw_circle(&mut raw, *x, *y, 7.5, BG_COLOR);
            draw_circle(&mut raw, *x, *y, 5.0, dot_color);
        }
    }

    let first_ts = points.first().map(|p| p.timestamp_unix).unwrap_or(0);
    let last_ts = points.last().map(|p| p.timestamp_unix).unwrap_or(0);
    let same_day = match (
        DateTime::from_timestamp(first_ts, 0),
        DateTime::from_timestamp(last_ts, 0),
    ) {
        (Some(a), Some(b)) => {
            a.with_timezone(&Local).date_naive() == b.with_timezone(&Local).date_naive()
        }
        _ => true,
    };

    let short_span = (last_ts - first_ts).abs() <= 48 * 3600;
    let x_start_label = format_axis_time(first_ts, same_day, short_span, lang);
    let x_end_label = if points.len() > 1 && last_ts != first_ts {
        format_axis_time(last_ts, same_day, short_span, lang)
    } else {
        String::new()
    };
    let x_mid_label = if points.len() >= 3 && last_ts != first_ts {
        format_axis_time((first_ts + last_ts) / 2, same_day, short_span, lang)
    } else {
        String::new()
    };

    let buf = SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(&raw, CANVAS_W, CANVAS_H);
    RenderedWealthChart {
        image: Image::from_rgba8(buf),
        y_max_label: format_axis_auec(y_max, y_min, y_max, lang),
        y_mid_label: format_axis_auec(y_mid, y_min, y_max, lang),
        y_min_label: format_axis_auec(y_min, y_min, y_max, lang),
        x_start_label,
        x_mid_label,
        x_end_label,
        has_offline_jump,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::economy::BalanceTransaction;

    fn sample_session(
        id: &str,
        start_ts: i64,
        end_ts: i64,
        start_bal: i64,
        end_bal: i64,
        income: i64,
        expense: i64,
        offline_delta: Option<i64>,
    ) -> EconomySession {
        EconomySession {
            id: id.to_string(),
            sc_pid: 1,
            sc_start_ts: Some(start_ts),
            env: "LIVE".to_string(),
            player_name: Some("Nova".to_string()),
            started_at_unix: start_ts,
            last_seen_at_unix: end_ts,
            start_balance: start_bal,
            end_balance: end_bal,
            total_income: income,
            total_expense: expense,
            offline_delta,
            transactions: vec![],
        }
    }

    #[test]
    fn renders_empty_single_flat_and_multi_session_charts_without_panic() {
        let empty = render_wealth_chart(&[], Language::De);
        assert!(empty.y_max_label.is_empty());
        assert!(!empty.has_offline_jump);

        let one = vec![ChartPoint {
            balance: 1_000_000,
            timestamp_unix: 1_700_000_000,
            delta_sign: 0,
            is_offline_jump_from_prev: false,
        }];
        let rendered_one = render_wealth_chart(&one, Language::En);
        assert!(!rendered_one.y_max_label.is_empty());
        assert!(!rendered_one.has_offline_jump);

        let s1 = sample_session("1", 1_700_000_000, 1_700_003_600, 1_000_000, 1_250_000, 300_000, 50_000, None);
        let s2 = sample_session("2", 1_700_086_400, 1_700_090_000, 1_600_000, 1_400_000, 0, 200_000, Some(350_000));
        let pts = build_chart_points(&[&s1, &s2], false);
        assert_eq!(pts.len(), 4);
        assert!(pts[2].is_offline_jump_from_prev);

        let rendered_multi = render_wealth_chart(&pts, Language::De);
        assert!(rendered_multi.has_offline_jump);
        assert!(!rendered_multi.x_start_label.is_empty());
        assert!(!rendered_multi.x_end_label.is_empty());
    }

    #[test]
    fn builds_intra_session_points_when_single_session() {
        let mut s = sample_session("1", 1_700_000_000, 1_700_000_500, 500_000, 620_000, 150_000, 30_000, None);
        s.transactions.push(BalanceTransaction {
            timestamp_unix: 1_700_000_100,
            delta: 150_000,
            balance_after: 650_000,
            location: None,
            ship: None,
            contract: None,
            activity: None,
        });
        s.transactions.push(BalanceTransaction {
            timestamp_unix: 1_700_000_300,
            delta: -30_000,
            balance_after: 620_000,
            location: None,
            ship: None,
            contract: None,
            activity: None,
        });
        let pts = build_chart_points(&[&s], true);
        assert_eq!(pts.len(), 3);
        assert_eq!(pts[0].balance, 500_000);
        assert_eq!(pts[1].balance, 650_000);
        assert_eq!(pts[1].delta_sign, 1);
        assert_eq!(pts[2].balance, 620_000);
        assert_eq!(pts[2].delta_sign, -1);
    }

    #[test]
    fn formats_compact_auec_per_language() {
        assert_eq!(format_compact_auec(13_400_000, Language::De), "13,4 Mio.");
        assert_eq!(format_compact_auec(13_400_000, Language::En), "13.4M");
        assert_eq!(format_compact_auec(13_400_000, Language::Fr), "13,4 M");
        assert_eq!(format_compact_auec(420_000, Language::De), "420k");
        assert_eq!(format_compact_auec(850, Language::En), "850");
    }

    #[test]
    fn adaptive_y_axis_uses_full_precision_when_span_is_small_on_large_balance() {
        let s1 = sample_session(
            "1",
            1_700_000_000,
            1_700_003_600,
            13_618_391,
            13_661_516,
            43_125,
            0,
            None,
        );
        let pts = build_chart_points(&[&s1], false);
        let rendered = render_wealth_chart(&pts, Language::De);
        assert_ne!(rendered.y_max_label, rendered.y_mid_label);
        assert_ne!(rendered.y_mid_label, rendered.y_min_label);
        assert!(rendered.y_max_label.contains('.'));
    }

    #[test]
    fn multi_session_with_few_transactions_plots_transaction_detail_and_offline_jump() {
        let mut s1 = sample_session(
            "1",
            1_700_000_000,
            1_700_003_600,
            13_618_391,
            13_661_516,
            43_125,
            0,
            None,
        );
        s1.transactions.push(BalanceTransaction {
            timestamp_unix: 1_700_000_500,
            delta: 18_500,
            balance_after: 13_636_891,
            location: None,
            ship: None,
            contract: None,
            activity: None,
        });
        s1.transactions.push(BalanceTransaction {
            timestamp_unix: 1_700_001_500,
            delta: 24_625,
            balance_after: 13_661_516,
            location: None,
            ship: None,
            contract: None,
            activity: None,
        });
        let mut s2 = sample_session(
            "2",
            1_700_004_000,
            1_700_005_000,
            13_700_000,
            13_699_625,
            0,
            375,
            Some(38_484),
        );
        s2.transactions.push(BalanceTransaction {
            timestamp_unix: 1_700_004_500,
            delta: -375,
            balance_after: 13_699_625,
            location: None,
            ship: None,
            contract: None,
            activity: None,
        });

        let pts = build_chart_points(&[&s1, &s2], false);
        // start s1 + 2 tx s1 + offline jump s2 + 1 tx s2 = 5 points
        assert_eq!(pts.len(), 5);
        assert_eq!(pts[0].balance, 13_618_391);
        assert_eq!(pts[1].balance, 13_636_891);
        assert_eq!(pts[2].balance, 13_661_516);
        assert!(pts[3].is_offline_jump_from_prev);
        assert_eq!(pts[3].balance, 13_700_000);
        assert_eq!(pts[4].balance, 13_699_625);
        assert_eq!(pts[4].delta_sign, -1);
    }
}
