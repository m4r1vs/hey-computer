//! Native Cairo vector charts and timelines for Material Design 3 Expressive cards:
//! - [`build_course`]: Weather/time-series curves, min-max range pills, 13 vector [`Sky`] icons,
//!   precipitation bars/areas, toned extra row, and click/keyboard cover swapping.
//! - [`build_track`]: Merge-request branch/pipeline/review/merge stop rail.
//! - [`build_hours`]: Day and 7-day calendar Gantt timelines driving [`Node::Pages`] selection.
//! - [`build_agenda`]: Vertical agenda timeline with `Look` rails, lane indentation, and notes.

use std::f64::consts::{FRAC_PI_2, PI, TAU};
use std::rc::Rc;

use crate::widget::tree::{
    Entry, Hours, Look, Per, Point, Sky, StopState, Tone, Track, TrackState,
};
use gtk4::cairo;
use gtk4::gdk;
use gtk4::glib;
use gtk4::pango;
use gtk4::prelude::*;

use super::{CardEnv, ChartPalette, Rgb, format_degrees, is_safe_url, nodes};

// ---------------------------------------------------------------------------
// 13 Vector Sky Icons (32x32 coordinate grid matching WeatherIcon.kt)
// ---------------------------------------------------------------------------

const SUN_TOP: Rgb = (1.0, 0.875, 0.361);
const SUN_BOT: Rgb = (1.0, 0.639, 0.098);
const RAY_TOP: Rgb = (1.0, 0.788, 0.235);
const RAY_BOT: Rgb = (1.0, 0.604, 0.122);
const MOON_TOP: Rgb = (1.0, 0.941, 0.722);
const MOON_BOT: Rgb = (0.953, 0.745, 0.294);
const WHITE_CLOUD_TOP: Rgb = (0.969, 0.980, 0.996);
const WHITE_CLOUD_BOT: Rgb = (0.663, 0.749, 0.855);
const GRAY_CLOUD_TOP: Rgb = (0.827, 0.871, 0.922);
const GRAY_CLOUD_BOT: Rgb = (0.494, 0.580, 0.698);
const DARK_CLOUD_TOP: Rgb = (0.639, 0.698, 0.788);
const DARK_CLOUD_BOT: Rgb = (0.337, 0.416, 0.541);
const WATER_TOP: Rgb = (0.424, 0.753, 1.0);
const WATER_BOT: Rgb = (0.122, 0.490, 0.945);
const ICE_DARK_TOP: Rgb = (0.847, 0.941, 1.0);
const ICE_DARK_BOT: Rgb = (0.455, 0.749, 0.961);
const ICE_LIGHT_TOP: Rgb = (0.427, 0.714, 0.941);
const ICE_LIGHT_BOT: Rgb = (0.184, 0.525, 0.839);
const BOLT_TOP: Rgb = (1.0, 0.894, 0.361);
const BOLT_BOT: Rgb = (1.0, 0.690, 0.0);
const AIR_TOP: Rgb = (0.620, 0.847, 0.949);
const AIR_BOT: Rgb = (0.310, 0.624, 0.839);
const MIST_TOP: Rgb = (0.765, 0.820, 0.882);
const MIST_BOT: Rgb = (0.569, 0.651, 0.749);

/// Draw any of the 13 vector [`Sky`] weather icons in Cairo within `(x, y, size, size)`.
pub fn draw_sky_icon(cr: &cairo::Context, sky: Sky, x: f64, y: f64, size: f64, dark: bool) {
    if sky == Sky::None || size <= 0.0 {
        return;
    }
    let _ = cr.save();
    cr.translate(x, y);
    let scale = size / 32.0;
    cr.scale(scale, scale);

    let (ice_top, ice_bot) = if dark {
        (ICE_DARK_TOP, ICE_DARK_BOT)
    } else {
        (ICE_LIGHT_TOP, ICE_LIGHT_BOT)
    };

    match sky {
        Sky::Sun => draw_sun(cr, 16.0, 16.0, 7.0),
        Sky::Night => {
            draw_moon(cr, 15.0, 16.5, 9.8);
            draw_star(cr, 25.0, 8.2, 2.9);
            draw_star(cr, 27.6, 16.0, 1.8);
        }
        Sky::Partly => {
            draw_sun(cr, 20.2, 11.4, 5.5);
            draw_cloud(
                cr,
                WHITE_CLOUD_TOP,
                WHITE_CLOUD_BOT,
                2.5,
                11.5,
                1.0,
                Some((SUN_BOT, 20.2, 12.0)),
            );
        }
        Sky::PartlyNight => {
            draw_moon(cr, 20.4, 11.4, 7.4);
            draw_cloud(
                cr,
                GRAY_CLOUD_TOP,
                GRAY_CLOUD_BOT,
                2.5,
                11.5,
                1.0,
                Some((MOON_BOT, 20.0, 13.0)),
            );
        }
        Sky::Cloud => {
            draw_cloud(cr, GRAY_CLOUD_TOP, GRAY_CLOUD_BOT, 12.4, 5.6, 0.72, None);
            draw_cloud(
                cr,
                WHITE_CLOUD_TOP,
                WHITE_CLOUD_BOT,
                2.0,
                9.4,
                1.02,
                Some((GRAY_CLOUD_BOT, 22.0, 12.0)),
            );
        }
        Sky::Drizzle => {
            draw_cloud(cr, WHITE_CLOUD_TOP, WHITE_CLOUD_BOT, 3.4, 3.6, 1.0, None);
            draw_drops(
                cr,
                &[
                    (11.0, 23.4, 2.6),
                    (17.0, 23.4, 2.6),
                    (22.6, 23.4, 2.6),
                    (13.4, 28.0, 1.6),
                    (19.4, 28.0, 1.6),
                ],
            );
        }
        Sky::Rain => {
            draw_cloud(cr, GRAY_CLOUD_TOP, GRAY_CLOUD_BOT, 3.4, 3.2, 1.0, None);
            draw_drops(
                cr,
                &[(10.4, 23.2, 5.0), (16.4, 23.2, 7.2), (22.4, 23.2, 5.0)],
            );
        }
        Sky::Downpour => {
            draw_cloud(cr, DARK_CLOUD_TOP, DARK_CLOUD_BOT, 3.4, 2.4, 1.0, None);
            draw_drops(
                cr,
                &[
                    (8.6, 22.4, 5.4),
                    (13.6, 22.4, 8.6),
                    (18.6, 22.4, 8.6),
                    (23.6, 22.4, 5.4),
                ],
            );
        }
        Sky::Sleet => {
            draw_cloud(cr, GRAY_CLOUD_TOP, GRAY_CLOUD_BOT, 3.4, 3.0, 1.0, None);
            draw_drops(cr, &[(11.0, 23.2, 5.4), (22.4, 23.2, 5.4)]);
            draw_flake(cr, 16.0, 27.0, 2.8, ice_top, ice_bot);
        }
        Sky::Snow => {
            draw_cloud(cr, WHITE_CLOUD_TOP, WHITE_CLOUD_BOT, 3.4, 2.4, 1.0, None);
            draw_flake(cr, 9.6, 24.6, 2.7, ice_top, ice_bot);
            draw_flake(cr, 16.4, 27.4, 3.1, ice_top, ice_bot);
            draw_flake(cr, 23.0, 24.2, 2.4, ice_top, ice_bot);
        }
        Sky::Thunder => {
            draw_cloud(cr, DARK_CLOUD_TOP, DARK_CLOUD_BOT, 3.4, 2.4, 1.0, None);
            draw_drops(cr, &[(9.4, 22.8, 4.6), (23.4, 22.8, 4.6)]);
            draw_bolt(cr);
        }
        Sky::Fog => {
            draw_cloud(cr, WHITE_CLOUD_TOP, WHITE_CLOUD_BOT, 3.4, 2.6, 0.98, None);
            draw_mist_bar(cr, 6.0, 23.4, 14.5);
            draw_mist_bar(cr, 22.8, 23.4, 3.6);
            draw_mist_bar(cr, 9.0, 27.6, 3.0);
            draw_mist_bar(cr, 14.4, 27.6, 11.6);
        }
        Sky::Wind => draw_wind(cr),
        Sky::None => {}
    }

    let _ = cr.restore();
}

fn vertical_grad(y0: f64, y1: f64, top: Rgb, bot: Rgb) -> cairo::LinearGradient {
    let g = cairo::LinearGradient::new(0.0, y0, 0.0, y1);
    g.add_color_stop_rgba(0.0, top.0, top.1, top.2, 1.0);
    g.add_color_stop_rgba(1.0, bot.0, bot.1, bot.2, 1.0);
    g
}

fn draw_sun(cr: &cairo::Context, cx: f64, cy: f64, r: f64) {
    let ray_grad = vertical_grad(cy - r * 1.9, cy + r * 1.9, RAY_TOP, RAY_BOT);
    let _ = cr.set_source(&ray_grad);
    cr.set_line_width(r * 0.36);
    cr.set_line_cap(cairo::LineCap::Round);
    for step in 0..8 {
        let angle = (f64::from(step) + 0.5) * PI / 4.0;
        let dx = angle.cos();
        let dy = angle.sin();
        cr.move_to(cx + dx * r * 1.42, cy + dy * r * 1.42);
        cr.line_to(cx + dx * r * 1.86, cy + dy * r * 1.86);
        let _ = cr.stroke();
    }
    let disc_grad = vertical_grad(cy - r, cy + r, SUN_TOP, SUN_BOT);
    let _ = cr.set_source(&disc_grad);
    cr.arc(cx, cy, r, 0.0, TAU);
    let _ = cr.fill();
}

fn draw_moon(cr: &cairo::Context, cx: f64, cy: f64, r: f64) {
    cr.push_group();
    let grad = vertical_grad(cy - r, cy + r, MOON_TOP, MOON_BOT);
    let _ = cr.set_source(&grad);
    cr.arc(cx, cy, r, 0.0, TAU);
    let _ = cr.fill();

    cr.set_operator(cairo::Operator::DestOut);
    cr.set_source_rgba(0.0, 0.0, 0.0, 1.0);
    cr.arc(cx + r * 0.56, cy - r * 0.44, r * 0.88, 0.0, TAU);
    let _ = cr.fill();

    if cr.pop_group_to_source().is_ok() {
        let _ = cr.paint();
    }
}

fn draw_star(cr: &cairo::Context, cx: f64, cy: f64, s: f64) {
    let grad = vertical_grad(cy - s, cy + s, MOON_TOP, MOON_BOT);
    let _ = cr.set_source(&grad);
    cr.new_path();
    cr.move_to(cx, cy - s);
    cr.curve_to(cx, cy - s * 0.25, cx + s * 0.25, cy, cx + s, cy);
    cr.curve_to(cx + s * 0.25, cy, cx, cy + s * 0.25, cx, cy + s);
    cr.curve_to(cx, cy + s * 0.25, cx - s * 0.25, cy, cx - s, cy);
    cr.curve_to(cx - s * 0.25, cy, cx, cy - s * 0.25, cx, cy - s);
    cr.close_path();
    let _ = cr.fill();
}

fn draw_cloud(
    cr: &cairo::Context,
    top: Rgb,
    bot: Rgb,
    x: f64,
    y: f64,
    scale: f64,
    glow: Option<(Rgb, f64, f64)>,
) {
    let _ = cr.save();
    cr.translate(x, y);
    cr.scale(scale, scale);

    cr.push_group();
    let grad = vertical_grad(0.4, 17.4, top, bot);
    let _ = cr.set_source(&grad);
    rounded_rect(cr, 0.0, 7.6, 25.0, 9.8, 4.9);
    let _ = cr.fill();
    cr.arc(10.5, 6.7, 6.3, 0.0, TAU);
    let _ = cr.fill();
    cr.arc(17.8, 8.6, 4.6, 0.0, TAU);
    let _ = cr.fill();

    if let Some((g_rgb, gx, gy)) = glow {
        let local_x = (gx - x) / scale;
        let local_y = (gy - y) / scale;
        cr.set_operator(cairo::Operator::Atop);
        let rad = cairo::RadialGradient::new(local_x, local_y, 0.0, local_x, local_y, 9.0);
        rad.add_color_stop_rgba(0.0, g_rgb.0, g_rgb.1, g_rgb.2, 0.55);
        rad.add_color_stop_rgba(0.45, g_rgb.0, g_rgb.1, g_rgb.2, 0.35);
        rad.add_color_stop_rgba(1.0, g_rgb.0, g_rgb.1, g_rgb.2, 0.0);
        let _ = cr.set_source(&rad);
        cr.arc(local_x, local_y, 9.0, 0.0, TAU);
        let _ = cr.fill();
    }

    if cr.pop_group_to_source().is_ok() {
        let _ = cr.paint();
    }
    let _ = cr.restore();
}

fn draw_drops(cr: &cairo::Context, drops: &[(f64, f64, f64)]) {
    cr.set_line_width(2.3);
    cr.set_line_cap(cairo::LineCap::Round);
    for &(x, y, len) in drops {
        let ex = x - len * 0.32;
        let ey = y + len * 0.94;
        let grad = vertical_grad(y - 1.15, ey + 1.15, WATER_TOP, WATER_BOT);
        let _ = cr.set_source(&grad);
        cr.move_to(x, y);
        cr.line_to(ex, ey);
        let _ = cr.stroke();
    }
}

fn draw_flake(cr: &cairo::Context, cx: f64, cy: f64, s: f64, top: Rgb, bot: Rgb) {
    let grad = vertical_grad(cy - s, cy + s, top, bot);
    let _ = cr.set_source(&grad);
    cr.set_line_width(1.6);
    cr.set_line_cap(cairo::LineCap::Round);
    for step in 0..3 {
        let angle = f64::from(step) * PI / 3.0 + PI / 6.0;
        let dx = angle.cos() * s;
        let dy = angle.sin() * s;
        cr.move_to(cx - dx, cy - dy);
        cr.line_to(cx + dx, cy + dy);
        let _ = cr.stroke();
    }
}

fn draw_mist_bar(cr: &cairo::Context, x: f64, y: f64, len: f64) {
    let grad = vertical_grad(y - 1.15, y + 1.15, MIST_TOP, MIST_BOT);
    let _ = cr.set_source(&grad);
    rounded_rect(cr, x, y - 1.15, len, 2.3, 1.15);
    let _ = cr.fill();
}

fn draw_bolt(cr: &cairo::Context) {
    let grad = vertical_grad(14.8, 31.0, BOLT_TOP, BOLT_BOT);
    let _ = cr.set_source(&grad);
    cr.new_path();
    cr.move_to(18.6, 15.4);
    cr.line_to(11.6, 23.8);
    cr.line_to(15.6, 23.8);
    cr.line_to(13.6, 30.4);
    cr.line_to(21.2, 21.4);
    cr.line_to(17.0, 21.4);
    cr.close_path();
    let _ = cr.fill_preserve();
    cr.set_line_width(1.2);
    cr.set_line_join(cairo::LineJoin::Round);
    let _ = cr.stroke();
}

fn draw_wind(cr: &cairo::Context) {
    let grad = vertical_grad(3.8, 29.9, AIR_TOP, AIR_BOT);
    let _ = cr.set_source(&grad);
    cr.set_line_width(2.5);
    cr.set_line_cap(cairo::LineCap::Round);

    // Top curl (counter-clockwise up-curl)
    cr.new_path();
    cr.move_to(3.4, 12.6);
    cr.line_to(17.4, 12.6);
    cr.arc_negative(17.4, 8.8, 3.8, FRAC_PI_2, -165.0_f64.to_radians());
    let _ = cr.stroke();

    // Middle long curl
    cr.new_path();
    cr.move_to(6.4, 17.4);
    cr.line_to(24.2, 17.4);
    cr.arc_negative(24.2, 13.4, 4.0, FRAC_PI_2, -150.0_f64.to_radians());
    let _ = cr.stroke();

    // Lower down-curl
    cr.new_path();
    cr.move_to(3.4, 22.2);
    cr.line_to(15.8, 22.2);
    cr.arc(15.8, 25.4, 3.2, -FRAC_PI_2, 150.0_f64.to_radians());
    let _ = cr.stroke();
}

// ---------------------------------------------------------------------------
// Course Chart (Weather / Time Series)
// ---------------------------------------------------------------------------

struct CourseMetrics {
    has_skies: bool,
    has_temps: bool,
    is_ranges: bool,
    has_amount_bars: bool,
    has_amount_row: bool,
    has_extra_row: bool,
    is_hourly: bool,
    y_label: f64,
    y_sky: f64,
    y_temp_top: f64,
    temp_h: f64,
    mark_bottom: f64,
    y_amt_head: f64,
    y_amt_bar: f64,
    y_amt_text: f64,
    y_extra_head: f64,
    y_extra_text: f64,
    total_h: f64,
}

impl CourseMetrics {
    fn compute(
        per: Option<Per>,
        amount_label: Option<&str>,
        extra_label: Option<&str>,
        points: &[Point],
    ) -> Self {
        let has_skies = points.iter().any(|p| p.sky.is_some_and(|s| s != Sky::None));
        let has_temps = points.iter().any(|p| p.low.is_some() || p.high.is_some());
        let is_ranges = points.iter().any(|p| p.low.is_some());
        let has_amount_bars = points.iter().any(|p| p.amount.is_some());
        let has_amount_row = has_amount_bars || points.iter().any(|p| p.amount_text.is_some());
        let has_extra_row = points.iter().any(|p| p.extra.is_some());
        let is_hourly =
            matches!(per, Some(Per::Hour)) || (!matches!(per, Some(Per::Day)) && !is_ranges);

        let mut y = 10.0;
        let y_label = y + 12.0;
        y += 22.0;

        let y_sky = y + 2.0;
        if has_skies {
            y += 38.0;
        }

        let y_temp_top = y + 4.0;
        let temp_h = if !has_temps {
            0.0
        } else if is_ranges {
            94.0
        } else {
            78.0
        };
        if has_temps {
            y += temp_h + 6.0;
        }

        let mark_bottom = y + 4.0;
        y = mark_bottom + 4.0;

        let y_amt_head = y + 12.0;
        if has_amount_row {
            y += if amount_label.is_some() { 20.0 } else { 8.0 };
        }
        let y_amt_bar = y;
        if has_amount_bars {
            y += 34.0;
        }
        let y_amt_text = y + 14.0;
        if has_amount_row {
            y += 22.0;
        }

        let y_extra_head = y + 14.0;
        if has_extra_row {
            y += if extra_label.is_some() { 22.0 } else { 10.0 };
        }
        let y_extra_text = y + 13.0;
        if has_extra_row {
            y += 22.0;
        }

        Self {
            has_skies,
            has_temps,
            is_ranges,
            has_amount_bars,
            has_amount_row,
            has_extra_row,
            is_hourly,
            y_label,
            y_sky,
            y_temp_top,
            temp_h,
            mark_bottom,
            y_amt_head,
            y_amt_bar,
            y_amt_text,
            y_extra_head,
            y_extra_text,
            total_h: (y + 8.0).max(60.0),
        }
    }
}

pub(crate) fn build_course(
    env: &Rc<CardEnv>,
    per: Option<Per>,
    amount_label: Option<&str>,
    extra_label: Option<&str>,
    current: Option<u32>,
    points: &[Point],
) -> gtk4::Widget {
    if points.is_empty() {
        return gtk4::Box::new(gtk4::Orientation::Vertical, 0).upcast();
    }

    let metrics = Rc::new(CourseMetrics::compute(
        per,
        amount_label,
        extra_label,
        points,
    ));
    let points_rc: Rc<Vec<Point>> = Rc::new(points.to_vec());
    let amt_lbl_rc: Rc<Option<String>> = Rc::new(amount_label.map(ToString::to_string));
    let ext_lbl_rc: Rc<Option<String>> = Rc::new(extra_label.map(ToString::to_string));
    let current_idx = current.map(|c| c as usize).filter(|&i| i < points.len());

    let col_min_w = 56.0_f64;
    let min_width = (points.len() as f64 * col_min_w).round() as i32;

    let da = gtk4::DrawingArea::new();
    da.set_content_width(min_width);
    da.set_content_height(metrics.total_h.ceil() as i32);
    da.set_hexpand(true);
    da.set_focusable(true);

    let any_pressable = points
        .iter()
        .enumerate()
        .any(|(i, p)| p.cover.is_some() || Some(i) == current_idx);
    if any_pressable {
        da.set_cursor_from_name(Some("pointer"));
    }

    {
        let env_c = Rc::clone(env);
        let pts_c = Rc::clone(&points_rc);
        let met_c = Rc::clone(&metrics);
        let amt_c = Rc::clone(&amt_lbl_rc);
        let ext_c = Rc::clone(&ext_lbl_rc);
        da.set_draw_func(move |_da, cr, width, _height| {
            let selected = env_c.state.borrow().selected_course_point;
            let marked = selected.or(current_idx);
            draw_course_chart(
                cr,
                f64::from(width),
                &env_c.palette,
                &met_c,
                &pts_c,
                amt_c.as_deref(),
                ext_c.as_deref(),
                marked,
                selected.is_some(),
            );
        });
    }

    // Click to select point & swap card Cover.
    {
        let env_c = Rc::clone(env);
        let pts_c = Rc::clone(&points_rc);
        let da_c = da.clone();
        let click = gtk4::GestureClick::new();
        click.set_button(1);
        click.connect_released(move |_, _, x, _| {
            let _ = da_c.grab_focus();
            let w = f64::from(da_c.width().max(min_width));
            let each = (w / pts_c.len() as f64).max(col_min_w);
            let idx = ((x / each).floor() as usize).min(pts_c.len().saturating_sub(1));
            activate_course_point(&env_c, &pts_c, current_idx, idx);
        });
        da.add_controller(click);
    }

    // Left / Right / Escape keyboard navigation.
    {
        let env_c = Rc::clone(env);
        let pts_c = Rc::clone(&points_rc);
        let key = gtk4::EventControllerKey::new();
        key.connect_key_pressed(move |_, keyval, _, _| {
            let pressable: Vec<usize> = pts_c
                .iter()
                .enumerate()
                .filter_map(|(i, p)| (p.cover.is_some() || Some(i) == current_idx).then_some(i))
                .collect();
            if pressable.is_empty() {
                return glib::Propagation::Proceed;
            }
            let cur = env_c
                .state
                .borrow()
                .selected_course_point
                .or(current_idx)
                .unwrap_or(pressable[0]);
            match keyval {
                gdk::Key::Left | gdk::Key::h => {
                    let prev = pressable
                        .iter()
                        .rev()
                        .copied()
                        .find(|&i| i < cur)
                        .unwrap_or(pressable[0]);
                    select_exact_course_point(&env_c, &pts_c, current_idx, prev);
                    glib::Propagation::Stop
                }
                gdk::Key::Right | gdk::Key::l => {
                    let next = pressable
                        .iter()
                        .copied()
                        .find(|&i| i > cur)
                        .unwrap_or(*pressable.last().unwrap_or(&0));
                    select_exact_course_point(&env_c, &pts_c, current_idx, next);
                    glib::Propagation::Stop
                }
                gdk::Key::Escape => {
                    if env_c.state.borrow().selected_course_point.is_some() {
                        env_c.select_course_point(None, None);
                        glib::Propagation::Stop
                    } else {
                        glib::Propagation::Proceed
                    }
                }
                _ => glib::Propagation::Proceed,
            }
        });
        da.add_controller(key);
    }

    let da_c = da.clone();
    env.register_course_updater(Box::new(move || {
        da_c.queue_draw();
    }));

    let scroll = gtk4::ScrolledWindow::builder()
        .hscrollbar_policy(gtk4::PolicyType::Automatic)
        .vscrollbar_policy(gtk4::PolicyType::Never)
        .propagate_natural_height(true)
        .focusable(false)
        .child(&da)
        .build();
    scroll.upcast()
}

fn activate_course_point(
    env: &Rc<CardEnv>,
    points: &[Point],
    current_idx: Option<usize>,
    idx: usize,
) {
    let Some(pt) = points.get(idx) else {
        return;
    };
    let cur_selected = env.state.borrow().selected_course_point;
    if cur_selected == Some(idx) || Some(idx) == current_idx {
        env.select_course_point(None, None);
    } else if let Some(cov) = pt.cover.clone() {
        env.select_course_point(Some(idx), Some(cov));
    }
}

fn select_exact_course_point(
    env: &Rc<CardEnv>,
    points: &[Point],
    current_idx: Option<usize>,
    idx: usize,
) {
    let Some(pt) = points.get(idx) else {
        return;
    };
    if Some(idx) == current_idx {
        env.select_course_point(None, None);
    } else if let Some(cov) = pt.cover.clone() {
        env.select_course_point(Some(idx), Some(cov));
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_course_chart(
    cr: &cairo::Context,
    width: f64,
    pal: &ChartPalette,
    m: &CourseMetrics,
    points: &[Point],
    amount_label: Option<&str>,
    extra_label: Option<&str>,
    marked: Option<usize>,
    explicit_selection: bool,
) {
    let count = points.len();
    if count == 0 {
        return;
    }
    let each = (width / count as f64).max(56.0);
    let total_w = each * count as f64;
    let cx = |i: usize| each * (i as f64 + 0.5);

    // Highlight pill behind marked / selected column.
    if let Some(idx) = marked
        && idx < count
    {
        let pill_w = (each - 8.0).max(38.0);
        let px = cx(idx) - pill_w / 2.0;
        let ph = m.mark_bottom - 4.0;
        cr.set_source_rgba(
            pal.secondary_container.0,
            pal.secondary_container.1,
            pal.secondary_container.2,
            0.85,
        );
        rounded_rect(cr, px, 4.0, pill_w, ph, 16.0);
        let _ = cr.fill();
        if explicit_selection {
            cr.set_source_rgba(pal.primary.0, pal.primary.1, pal.primary.2, 0.9);
            cr.set_line_width(1.6);
            rounded_rect(cr, px + 0.8, 4.8, pill_w - 1.6, ph - 1.6, 15.2);
            let _ = cr.stroke();
        }
    }

    // 1. Column labels
    for (idx, pt) in points.iter().enumerate() {
        let is_marked = marked == Some(idx);
        let col = if is_marked {
            pal.on_surface
        } else {
            pal.on_surface_variant
        };
        let weight = if is_marked {
            cairo::FontWeight::Bold
        } else {
            cairo::FontWeight::Normal
        };
        draw_centered_text(cr, &pt.label, cx(idx), m.y_label, 12.0, weight, col);
    }

    // 2. Sky icons
    if m.has_skies {
        for (idx, pt) in points.iter().enumerate() {
            if let Some(sky) = pt.sky
                && sky != Sky::None
            {
                draw_sky_icon(cr, sky, cx(idx) - 15.0, m.y_sky, 30.0, pal.dark);
            }
        }
    }

    // 3. Temperatures (vertical min-max range pills OR smooth cubic spline through high)
    if m.has_temps {
        let mut min_t = i32::MAX;
        let mut max_t = i32::MIN;
        for pt in points {
            if let Some(lo) = pt.low {
                min_t = min_t.min(lo);
                max_t = max_t.max(lo);
            }
            if let Some(hi) = pt.high {
                min_t = min_t.min(hi);
                max_t = max_t.max(hi);
            }
        }
        let span_t = f64::from((max_t - min_t).max(1));

        if m.is_ranges {
            let bar_top = m.y_temp_top + 20.0;
            let bar_h = (m.temp_h - 42.0).max(24.0);
            let bar_bot = bar_top + bar_h;
            let y_of = |t: i32| bar_top + (f64::from(max_t - t) / span_t) * bar_h;

            for (idx, pt) in points.iter().enumerate() {
                let x = cx(idx);
                let warmest = pt.high.or(pt.low);
                let coldest = pt.low.or(pt.high);
                let (Some(hi), Some(lo)) = (warmest, coldest) else {
                    draw_centered_text(
                        cr,
                        "–",
                        x,
                        (bar_top + bar_bot) / 2.0 + 4.0,
                        12.0,
                        cairo::FontWeight::Normal,
                        pal.outline,
                    );
                    continue;
                };
                // Background groove
                cr.set_source_rgba(pal.on_surface.0, pal.on_surface.1, pal.on_surface.2, 0.10);
                rounded_rect(cr, x - 4.0, bar_top, 8.0, bar_h, 4.0);
                let _ = cr.fill();

                // Active min-max range pill
                let y0 = y_of(hi);
                let y1 = y_of(lo);
                let pill_h = (y1 - y0).max(8.0);
                let pill_y = y0.min(bar_bot - pill_h);
                cr.set_source_rgba(pal.primary.0, pal.primary.1, pal.primary.2, 1.0);
                rounded_rect(cr, x - 4.0, pill_y, 8.0, pill_h, 4.0);
                let _ = cr.fill();

                if let Some(h) = pt.high {
                    draw_centered_text(
                        cr,
                        &format_degrees(h),
                        x,
                        bar_top - 6.0,
                        12.5,
                        cairo::FontWeight::Bold,
                        pal.on_surface,
                    );
                }
                if let Some(l) = pt.low {
                    draw_centered_text(
                        cr,
                        &format_degrees(l),
                        x,
                        bar_bot + 15.0,
                        12.0,
                        cairo::FontWeight::Normal,
                        pal.on_surface_variant,
                    );
                }
            }
        } else {
            // Smooth monotone cubic spline through contiguous `high` runs.
            let line_top = m.y_temp_top + 22.0;
            let line_h = (m.temp_h - 34.0).max(20.0);
            let y_of = |t: i32| {
                if max_t == min_t {
                    line_top + line_h * 0.5
                } else {
                    line_top + (f64::from(max_t - t) / span_t) * line_h
                }
            };

            let mut run: Vec<(usize, f64, f64)> = Vec::new();
            let flush_run = |cr: &cairo::Context, run: &[(usize, f64, f64)]| {
                if run.is_empty() {
                    return;
                }
                let coords: Vec<(f64, f64)> = run.iter().map(|&(_, x, y)| (x, y)).collect();
                if coords.len() >= 2 {
                    // Subtle area wash beneath curve
                    let wash =
                        cairo::LinearGradient::new(0.0, line_top, 0.0, line_top + line_h + 6.0);
                    wash.add_color_stop_rgba(
                        0.0,
                        pal.primary.0,
                        pal.primary.1,
                        pal.primary.2,
                        0.22,
                    );
                    wash.add_color_stop_rgba(1.0, pal.primary.0, pal.primary.1, pal.primary.2, 0.0);
                    trace_monotone_spline(cr, &coords);
                    cr.line_to(coords.last().map_or(0.0, |p| p.0), line_top + line_h + 6.0);
                    cr.line_to(coords[0].0, line_top + line_h + 6.0);
                    cr.close_path();
                    let _ = cr.set_source(&wash);
                    let _ = cr.fill();

                    // Curve stroke
                    trace_monotone_spline(cr, &coords);
                    cr.set_source_rgba(pal.primary.0, pal.primary.1, pal.primary.2, 1.0);
                    cr.set_line_width(2.6);
                    cr.set_line_cap(cairo::LineCap::Round);
                    cr.set_line_join(cairo::LineJoin::Round);
                    let _ = cr.stroke();
                }
                for &(idx, x, y) in run {
                    cr.set_source_rgba(pal.primary.0, pal.primary.1, pal.primary.2, 1.0);
                    cr.arc(x, y, 3.6, 0.0, TAU);
                    let _ = cr.fill();
                    if let Some(h) = points[idx].high {
                        draw_centered_text(
                            cr,
                            &format_degrees(h),
                            x,
                            y - 9.0,
                            12.0,
                            cairo::FontWeight::Bold,
                            pal.on_surface,
                        );
                    }
                }
            };

            for (idx, pt) in points.iter().enumerate() {
                if let Some(h) = pt.high {
                    run.push((idx, cx(idx), y_of(h)));
                } else {
                    flush_run(cr, &run);
                    run.clear();
                    draw_centered_text(
                        cr,
                        "–",
                        cx(idx),
                        line_top + line_h * 0.5 + 4.0,
                        12.0,
                        cairo::FontWeight::Normal,
                        pal.outline,
                    );
                }
            }
            flush_run(cr, &run);
        }
    }

    // 4. Amount (precipitation) band + labels
    if m.has_amount_row {
        draw_band_heading(cr, total_w, m.y_amt_head, amount_label, pal);
        if m.has_amount_bars {
            let band_h = 30.0;
            let band_bot = m.y_amt_bar + band_h;
            let y_amt = |amt: u32| {
                let frac = f64::from(amt.min(1000)) / 1000.0;
                if amt == 0 {
                    band_bot
                } else {
                    band_bot - (band_h * frac).max(3.0)
                }
            };

            if m.is_hourly {
                // Smooth filled precipitation curve for hourly courses
                let half = each / 2.0;
                let mut run: Vec<(f64, f64)> = Vec::new();
                let flush_rain = |cr: &cairo::Context, run: &[(f64, f64)]| {
                    if run.is_empty() {
                        return;
                    }
                    let mut crest = Vec::with_capacity(run.len() + 2);
                    crest.push((run[0].0 - half, run[0].1));
                    crest.extend_from_slice(run);
                    if let Some(&last) = run.last() {
                        crest.push((last.0 + half, last.1));
                    }
                    trace_monotone_spline(cr, &crest);
                    cr.line_to(crest.last().map_or(0.0, |p| p.0), band_bot);
                    cr.line_to(crest[0].0, band_bot);
                    cr.close_path();
                    let grad = cairo::LinearGradient::new(0.0, m.y_amt_bar, 0.0, band_bot);
                    grad.add_color_stop_rgba(
                        0.0,
                        pal.primary.0,
                        pal.primary.1,
                        pal.primary.2,
                        0.45,
                    );
                    grad.add_color_stop_rgba(
                        1.0,
                        pal.primary.0,
                        pal.primary.1,
                        pal.primary.2,
                        0.10,
                    );
                    let _ = cr.set_source(&grad);
                    let _ = cr.fill();

                    trace_monotone_spline(cr, &crest);
                    cr.set_source_rgba(pal.primary.0, pal.primary.1, pal.primary.2, 0.9);
                    cr.set_line_width(1.8);
                    let _ = cr.stroke();
                };
                for (idx, pt) in points.iter().enumerate() {
                    if let Some(amt) = pt.amount {
                        run.push((cx(idx), y_amt(amt)));
                    } else {
                        flush_rain(cr, &run);
                        run.clear();
                    }
                }
                flush_rain(cr, &run);
            } else {
                // Rounded-top vertical daily bars
                for (idx, pt) in points.iter().enumerate() {
                    let Some(amt) = pt.amount else {
                        continue;
                    };
                    let x = cx(idx);
                    if amt == 0 {
                        cr.set_source_rgba(pal.primary.0, pal.primary.1, pal.primary.2, 0.35);
                        cr.set_line_width(2.0);
                        cr.set_line_cap(cairo::LineCap::Round);
                        cr.move_to(x - 8.0, band_bot - 1.0);
                        cr.line_to(x + 8.0, band_bot - 1.0);
                        let _ = cr.stroke();
                    } else {
                        let top = y_amt(amt);
                        let bh = band_bot - top;
                        let grad = cairo::LinearGradient::new(0.0, top, 0.0, band_bot);
                        grad.add_color_stop_rgba(
                            0.0,
                            pal.primary.0,
                            pal.primary.1,
                            pal.primary.2,
                            0.95,
                        );
                        grad.add_color_stop_rgba(
                            1.0,
                            pal.primary.0,
                            pal.primary.1,
                            pal.primary.2,
                            0.42,
                        );
                        let _ = cr.set_source(&grad);
                        let r_top = bh.min(6.0);
                        rounded_rect_corners(
                            cr,
                            x - 9.0,
                            top,
                            18.0,
                            bh,
                            CornerRadii {
                                tl: r_top,
                                tr: r_top,
                                br: 2.0,
                                bl: 2.0,
                            },
                        );
                        let _ = cr.fill();
                    }
                }
            }
        }

        for (idx, pt) in points.iter().enumerate() {
            let txt = pt.amount_text.as_deref().unwrap_or("–");
            let col = if pt.amount_text.is_some() {
                pal.on_surface
            } else {
                pal.outline
            };
            let weight = if marked == Some(idx) {
                cairo::FontWeight::Bold
            } else {
                cairo::FontWeight::Normal
            };
            draw_centered_text(cr, txt, cx(idx), m.y_amt_text, 11.5, weight, col);
        }
    }

    // 5. Extra row (with Tone::Bad error tinting)
    if m.has_extra_row {
        draw_band_heading(cr, total_w, m.y_extra_head, extra_label, pal);
        for (idx, pt) in points.iter().enumerate() {
            let txt = pt.extra.as_deref().unwrap_or("–");
            let col = match pt.tone {
                Tone::Bad => pal.error,
                Tone::Warn => pal.secondary,
                Tone::Good => pal.success,
                Tone::Accent => pal.primary,
                Tone::Neutral => {
                    if pt.extra.is_some() {
                        pal.on_surface
                    } else {
                        pal.outline
                    }
                }
            };
            let weight = if pt.tone != Tone::Neutral || marked == Some(idx) {
                cairo::FontWeight::Bold
            } else {
                cairo::FontWeight::Normal
            };
            draw_centered_text(cr, txt, cx(idx), m.y_extra_text, 11.5, weight, col);
        }
    }
}

fn draw_band_heading(
    cr: &cairo::Context,
    width: f64,
    baseline_y: f64,
    label: Option<&str>,
    pal: &ChartPalette,
) {
    let mut line_start = 6.0;
    if let Some(txt) = label.filter(|s| !s.is_empty()) {
        select_font(cr, cairo::FontSlant::Normal, cairo::FontWeight::Bold);
        cr.set_font_size(11.0);
        cr.set_source_rgba(
            pal.on_surface_variant.0,
            pal.on_surface_variant.1,
            pal.on_surface_variant.2,
            0.9,
        );
        show_text_at(cr, txt, 6.0, baseline_y);
        if let Ok(ext) = cr.text_extents(txt) {
            line_start = 6.0 + ext.x_advance() + 8.0;
        }
    }
    if line_start < width - 6.0 {
        cr.set_source_rgba(pal.outline.0, pal.outline.1, pal.outline.2, 0.25);
        cr.set_line_width(1.0);
        cr.move_to(line_start, baseline_y - 3.5);
        cr.line_to(width - 6.0, baseline_y - 3.5);
        let _ = cr.stroke();
    }
}

/// Fritsch-Carlson monotone cubic Hermite spline (never overshoots points).
fn trace_monotone_spline(cr: &cairo::Context, pts: &[(f64, f64)]) {
    cr.new_path();
    let Some(&(x0, y0)) = pts.first() else {
        return;
    };
    cr.move_to(x0, y0);
    if pts.len() < 2 {
        return;
    }
    let n = pts.len();
    let mut slopes = Vec::with_capacity(n - 1);
    for pair in pts.windows(2) {
        let dx = (pair[1].0 - pair[0].0).max(0.001);
        slopes.push((pair[1].1 - pair[0].1) / dx);
    }
    let mut tangents = vec![0.0; n];
    tangents[0] = slopes[0];
    tangents[n - 1] = slopes[n - 2];
    for i in 1..(n - 1) {
        if slopes[i - 1] * slopes[i] > 0.0 {
            tangents[i] = (slopes[i - 1] + slopes[i]) * 0.5;
        }
    }
    for (i, &slope) in slopes.iter().enumerate() {
        if slope == 0.0 {
            tangents[i] = 0.0;
            tangents[i + 1] = 0.0;
        } else {
            let a = tangents[i] / slope;
            let b = tangents[i + 1] / slope;
            let sum = a * a + b * b;
            if sum > 9.0 {
                let scale = 3.0 / sum.sqrt();
                tangents[i] = scale * a * slope;
                tangents[i + 1] = scale * b * slope;
            }
        }
    }
    for i in 1..n {
        let (fx, fy) = pts[i - 1];
        let (tx, ty) = pts[i];
        let third = (tx - fx) / 3.0;
        cr.curve_to(
            fx + third,
            fy + tangents[i - 1] * third,
            tx - third,
            ty - tangents[i] * third,
            tx,
            ty,
        );
    }
}

// ---------------------------------------------------------------------------
// Track Chart (Merge Request Branch / Pipeline / Review / Merge Rail)
// ---------------------------------------------------------------------------

pub(crate) fn build_track(env: &Rc<CardEnv>, track: &Track) -> gtk4::Widget {
    let track_rc = Rc::new(track.clone());
    let da = gtk4::DrawingArea::new();
    da.set_hexpand(true);
    let height = if track.stops.is_empty() { 58 } else { 114 };
    da.set_content_height(height);

    let pal = env.palette;
    da.set_draw_func(move |_da, cr, width, _height| {
        draw_track_rail(cr, f64::from(width), &pal, &track_rc);
    });
    da.upcast()
}

pub(crate) fn draw_track_rail(cr: &cairo::Context, width: f64, pal: &ChartPalette, track: &Track) {
    let inset = 20.0;
    let base_y = 26.0;
    let beside_y = 66.0;
    let leaves_x = inset;
    let joins_x = (width - inset - 16.0).max(leaves_x + 80.0);
    let bend = ((joins_x - leaves_x) * 0.14).clamp(22.0, 42.0);
    let stop_r = 10.5;
    let hole = 3.5;

    let end_state = match track.state {
        TrackState::Done => StopState::Done,
        TrackState::Now => StopState::Now,
        TrackState::Bad => StopState::Bad,
        TrackState::Open => StopState::Open,
    };

    // Target branch label (`into`) above the merge point.
    if let Some(into) = track.into.as_deref().filter(|s| !s.is_empty()) {
        select_font(cr, cairo::FontSlant::Normal, cairo::FontWeight::Bold);
        cr.set_font_size(11.0);
        let tw = cr.text_extents(into).map_or(0.0, |e| e.width());
        let tx = (joins_x - tw / 2.0).clamp(inset, (width - inset - tw).max(inset));
        cr.set_source_rgba(
            pal.on_primary_container.0,
            pal.on_primary_container.1,
            pal.on_primary_container.2,
            0.85,
        );
        show_text_at(cr, into, tx, 12.0);
    }

    // Target (`into`) main horizontal line.
    let end_clear = stop_radius(end_state, stop_r) + hole;
    cr.set_line_width(3.5);
    cr.set_line_cap(cairo::LineCap::Round);
    cr.set_source_rgba(
        pal.on_primary_container.0,
        pal.on_primary_container.1,
        pal.on_primary_container.2,
        0.24,
    );
    cr.move_to(4.0, base_y);
    cr.line_to((joins_x - end_clear).max(4.0), base_y);
    let _ = cr.stroke();

    if joins_x + end_clear < width - 4.0 {
        if end_state == StopState::Done {
            cr.set_source_rgba(pal.success.0, pal.success.1, pal.success.2, 1.0);
        } else {
            cr.set_source_rgba(
                pal.on_primary_container.0,
                pal.on_primary_container.1,
                pal.on_primary_container.2,
                0.24,
            );
        }
        cr.move_to(joins_x + end_clear, base_y);
        cr.line_to(width - 4.0, base_y);
        let _ = cr.stroke();
    }

    // Compute X positions for each stop along the lowered branch.
    let inner_left = leaves_x + bend;
    let inner_right = (joins_x - bend).max(inner_left + 12.0);
    let n = track.stops.len();
    let stop_xs: Vec<f64> = if n == 0 {
        Vec::new()
    } else if n == 1 {
        vec![(inner_left + inner_right) * 0.5]
    } else {
        (0..n)
            .map(|i| inner_left + (inner_right - inner_left) * (i as f64 / (n - 1) as f64))
            .collect()
    };

    // Determine how far progress reaches along the feature branch.
    let held_idx = track
        .stops
        .iter()
        .position(|s| matches!(s.state, StopState::Bad | StopState::Now | StopState::Open));
    let is_through = track.state == TrackState::Done || held_idx.is_none();

    // Opening bend from main line down to branch rail.
    draw_branch_curve(
        cr,
        leaves_x,
        base_y,
        inner_left,
        beside_y,
        pal.primary,
        track.draft,
        false,
    );

    // Segments along the lowered branch between stops.
    if n == 0 {
        draw_branch_segment(
            cr,
            inner_left,
            inner_right,
            beside_y,
            pal,
            is_through,
            track.draft,
        );
    } else {
        // From bend end to first stop
        let first_r = stop_radius(track.stops[0].state, stop_r) + hole;
        if stop_xs[0] - first_r > inner_left {
            draw_branch_segment(
                cr,
                inner_left,
                stop_xs[0] - first_r,
                beside_y,
                pal,
                true,
                track.draft,
            );
        }
        for i in 0..(n - 1) {
            let from_x = stop_xs[i] + stop_radius(track.stops[i].state, stop_r) + hole;
            let to_x = stop_xs[i + 1] - stop_radius(track.stops[i + 1].state, stop_r) - hole;
            if to_x > from_x {
                let reached = held_idx.is_none_or(|h| i < h);
                draw_branch_segment(cr, from_x, to_x, beside_y, pal, reached, track.draft);
            }
        }
        let last_x = stop_xs[n - 1] + stop_radius(track.stops[n - 1].state, stop_r) + hole;
        if inner_right > last_x {
            draw_branch_segment(
                cr,
                last_x,
                inner_right,
                beside_y,
                pal,
                is_through,
                track.draft,
            );
        }
    }

    // Rejoining bend from lowered branch back up to main line.
    let join_x_end = joins_x - end_clear * 0.55;
    let join_y_end = base_y + end_clear * 0.55;
    draw_branch_curve(
        cr,
        inner_right,
        beside_y,
        join_x_end.max(inner_right + 4.0),
        join_y_end,
        if is_through {
            pal.primary
        } else {
            pal.on_primary_container
        },
        track.draft && is_through,
        !is_through,
    );

    // Draw stop markers + labels & values.
    for (idx, stop) in track.stops.iter().enumerate() {
        let sx = stop_xs[idx];
        draw_stop_marker(cr, sx, beside_y, stop.state, stop_r, pal);
        draw_centered_text(
            cr,
            &stop.label,
            sx,
            beside_y + stop_r + 16.0,
            11.0,
            cairo::FontWeight::Normal,
            pal.on_primary_container,
        );
        if let Some(val) = stop.value.as_deref().filter(|s| !s.is_empty()) {
            draw_centered_text(
                cr,
                val,
                sx,
                beside_y + stop_r + 30.0,
                11.5,
                cairo::FontWeight::Bold,
                pal.on_primary_container,
            );
        }
    }

    // End / merge stop marker.
    draw_stop_marker(cr, joins_x, base_y, end_state, stop_r, pal);
}

#[allow(clippy::too_many_arguments)]
fn draw_branch_curve(
    cr: &cairo::Context,
    x0: f64,
    y0: f64,
    x1: f64,
    y1: f64,
    color: Rgb,
    dashed: bool,
    faint: bool,
) {
    let _ = cr.save();
    cr.set_line_width(3.5);
    cr.set_line_cap(cairo::LineCap::Round);
    cr.set_source_rgba(color.0, color.1, color.2, if faint { 0.45 } else { 1.0 });
    if faint {
        cr.set_dash(&[0.5, 7.5], 0.0);
    } else if dashed {
        cr.set_dash(&[6.0, 6.0], 0.0);
    }
    let c1x = x0 + (x1 - x0) * 0.55;
    let c2x = x0 + (x1 - x0) * 0.45;
    cr.new_path();
    cr.move_to(x0, y0);
    cr.curve_to(c1x, y0, c2x, y1, x1, y1);
    let _ = cr.stroke();
    let _ = cr.restore();
}

fn draw_branch_segment(
    cr: &cairo::Context,
    x0: f64,
    x1: f64,
    y: f64,
    pal: &ChartPalette,
    reached: bool,
    draft: bool,
) {
    let _ = cr.save();
    cr.set_line_width(3.5);
    cr.set_line_cap(cairo::LineCap::Round);
    if reached {
        cr.set_source_rgba(pal.primary.0, pal.primary.1, pal.primary.2, 1.0);
        if draft {
            cr.set_dash(&[6.0, 6.0], 0.0);
        }
    } else {
        cr.set_source_rgba(
            pal.on_primary_container.0,
            pal.on_primary_container.1,
            pal.on_primary_container.2,
            0.48,
        );
        cr.set_dash(&[0.5, 7.5], 0.0);
    }
    cr.move_to(x0, y);
    cr.line_to(x1, y);
    let _ = cr.stroke();
    let _ = cr.restore();
}

fn stop_radius(state: StopState, base: f64) -> f64 {
    match state {
        StopState::Plain => 6.0,
        StopState::Now => base + 1.5,
        StopState::Done | StopState::Warn | StopState::Open | StopState::Bad => base,
    }
}

fn draw_stop_marker(
    cr: &cairo::Context,
    cx: f64,
    cy: f64,
    state: StopState,
    base_r: f64,
    pal: &ChartPalette,
) {
    let r = stop_radius(state, base_r);
    match state {
        StopState::Plain => {
            cr.set_source_rgba(pal.primary.0, pal.primary.1, pal.primary.2, 1.0);
            cr.arc(cx, cy, r, 0.0, TAU);
            let _ = cr.fill();
        }
        StopState::Open => {
            // The ring is empty: the dotted line that bends away from it would
            // leave its first dots inside
            let _ = cr.save();
            cr.set_operator(cairo::Operator::Clear);
            cr.arc(cx, cy, r + 3.0, 0.0, TAU);
            let _ = cr.fill();
            let _ = cr.restore();
            cr.set_source_rgba(
                pal.on_primary_container.0,
                pal.on_primary_container.1,
                pal.on_primary_container.2,
                0.62,
            );
            cr.set_line_width(2.4);
            cr.arc(cx, cy, r - 1.2, 0.0, TAU);
            let _ = cr.stroke();
        }
        StopState::Done => {
            cr.set_source_rgba(pal.success.0, pal.success.1, pal.success.2, 1.0);
            cr.arc(cx, cy, r, 0.0, TAU);
            let _ = cr.fill();
            // Crisp checkmark inside
            cr.set_source_rgba(pal.on_success.0, pal.on_success.1, pal.on_success.2, 1.0);
            cr.set_line_width(2.1);
            cr.set_line_cap(cairo::LineCap::Round);
            cr.set_line_join(cairo::LineJoin::Round);
            cr.move_to(cx - 4.2, cy + 0.3);
            cr.line_to(cx - 1.2, cy + 3.4);
            cr.line_to(cx + 4.5, cy - 3.2);
            let _ = cr.stroke();
        }
        StopState::Warn => {
            cr.set_source_rgba(pal.secondary.0, pal.secondary.1, pal.secondary.2, 1.0);
            cr.arc(cx, cy, r, 0.0, TAU);
            let _ = cr.fill();
            cr.set_source_rgba(pal.on_primary.0, pal.on_primary.1, pal.on_primary.2, 1.0);
            cr.set_line_width(2.1);
            cr.set_line_cap(cairo::LineCap::Round);
            cr.move_to(cx, cy - 4.0);
            cr.line_to(cx, cy + 0.8);
            let _ = cr.stroke();
            cr.arc(cx, cy + 4.0, 1.2, 0.0, TAU);
            let _ = cr.fill();
        }
        StopState::Bad => {
            cr.set_source_rgba(pal.error.0, pal.error.1, pal.error.2, 1.0);
            cr.arc(cx, cy, r, 0.0, TAU);
            let _ = cr.fill();
            cr.set_source_rgba(pal.on_error.0, pal.on_error.1, pal.on_error.2, 1.0);
            cr.set_line_width(2.1);
            cr.set_line_cap(cairo::LineCap::Round);
            cr.move_to(cx - 3.5, cy - 3.5);
            cr.line_to(cx + 3.5, cy + 3.5);
            cr.move_to(cx + 3.5, cy - 3.5);
            cr.line_to(cx - 3.5, cy + 3.5);
            let _ = cr.stroke();
        }
        StopState::Now => {
            // Expressive pulsing outer ring + bold primary disc + inner dot.
            cr.set_source_rgba(pal.primary.0, pal.primary.1, pal.primary.2, 0.25);
            cr.arc(cx, cy, r + 3.5, 0.0, TAU);
            let _ = cr.fill();
            cr.set_source_rgba(pal.primary.0, pal.primary.1, pal.primary.2, 1.0);
            cr.arc(cx, cy, r, 0.0, TAU);
            let _ = cr.fill();
            cr.set_source_rgba(pal.on_primary.0, pal.on_primary.1, pal.on_primary.2, 1.0);
            cr.arc(cx, cy, 4.0, 0.0, TAU);
            let _ = cr.fill();
        }
    }
}

// ---------------------------------------------------------------------------
// Hours Gantt Timeline (Calendar Day / Week Cover)
// ---------------------------------------------------------------------------

pub(crate) fn build_hours(env: &Rc<CardEnv>, hours: &Hours) -> gtk4::Widget {
    let hours_rc = Rc::new(hours.clone());
    let rows_len = hours.rows.len().max(1);
    let is_week = hours.rows.len() > 1;
    let row_h: f64 = if is_week { 34.0 } else { 44.0 };
    let top_pad: f64 = 6.0;
    let tick_h: f64 = 22.0;
    let total_h = (top_pad + rows_len as f64 * row_h + tick_h + 6.0).ceil() as i32;

    let da = gtk4::DrawingArea::new();
    da.set_hexpand(true);
    da.set_content_height(total_h);

    let interactive = is_week && env.pages_count.is_some_and(|c| c > 0);
    if interactive {
        da.set_cursor_from_name(Some("pointer"));
    }

    {
        let env_c = Rc::clone(env);
        let hours_c = Rc::clone(&hours_rc);
        da.set_draw_func(move |_da, cr, width, _height| {
            let selected = env_c.state.borrow().selected_hours_row;
            draw_hours_timeline(
                cr,
                f64::from(width),
                &env_c.palette,
                &hours_c,
                top_pad,
                row_h,
                selected,
            );
        });
    }

    if interactive {
        let env_c = Rc::clone(env);
        let row_count = hours.rows.len();
        let pages_len = env.pages_count.unwrap_or(0);
        let click = gtk4::GestureClick::new();
        click.set_button(1);
        click.connect_released(move |_, _, _, y| {
            let row_idx = ((y - top_pad) / row_h).floor() as isize;
            if row_idx >= 0 && (row_idx as usize) < row_count && (row_idx as usize) < pages_len {
                let r = row_idx as usize;
                let cur = env_c.state.borrow().selected_hours_row;
                if cur == Some(r) {
                    env_c.select_hours_row(None);
                } else {
                    env_c.select_hours_row(Some(r));
                }
            }
        });
        da.add_controller(click);
    }

    let da_c = da.clone();
    env.register_hours_updater(Box::new(move || {
        da_c.queue_draw();
    }));

    da.upcast()
}

fn draw_hours_timeline(
    cr: &cairo::Context,
    width: f64,
    pal: &ChartPalette,
    hours: &Hours,
    top_pad: f64,
    row_h: f64,
    selected_row: Option<usize>,
) {
    if hours.to <= hours.from || hours.rows.is_empty() {
        return;
    }
    let is_week = hours.rows.len() > 1;
    let has_labels = hours
        .rows
        .iter()
        .any(|r| r.label.is_some() || r.note.is_some());
    let tl_left = if has_labels { 82.0 } else { 8.0 };
    let tl_right = (width - 8.0).max(tl_left + 40.0);
    let tl_w = tl_right - tl_left;
    let span_mins = f64::from(hours.to - hours.from);
    let x_of = |minute: i32| {
        let share = (f64::from(minute - hours.from) / span_mins).clamp(0.0, 1.0);
        tl_left + share * tl_w
    };

    // 1. Selected row highlight pill in week view.
    if is_week
        && let Some(sel) = selected_row
        && sel < hours.rows.len()
    {
        let ry = top_pad + sel as f64 * row_h;
        cr.set_source_rgba(pal.surface.0, pal.surface.1, pal.surface.2, 0.42);
        rounded_rect(cr, 2.0, ry + 1.0, width - 4.0, row_h - 2.0, 12.0);
        let _ = cr.fill();
        cr.set_source_rgba(pal.primary.0, pal.primary.1, pal.primary.2, 0.8);
        cr.set_line_width(1.4);
        rounded_rect(cr, 2.7, ry + 1.7, width - 5.4, row_h - 3.4, 11.3);
        let _ = cr.stroke();
    }

    // 2. Multi-day panes spanning rows `first..=last`.
    for pane in &hours.panes {
        let first = (pane.first as usize).min(hours.rows.len().saturating_sub(1));
        let last = (pane.last as usize).min(hours.rows.len().saturating_sub(1));
        if first > last {
            continue;
        }
        let py = top_pad + first as f64 * row_h + 2.0;
        let ph = (last - first + 1) as f64 * row_h - 4.0;
        let r_top = if pane.begins { 10.0 } else { 0.0 };
        let r_bot = if pane.ends { 10.0 } else { 0.0 };
        let fill_a = if pane.look == Look::Solid { 0.18 } else { 0.09 };
        cr.set_source_rgba(pal.primary.0, pal.primary.1, pal.primary.2, fill_a);
        rounded_rect_corners(
            cr,
            tl_left,
            py,
            tl_w,
            ph,
            CornerRadii {
                tl: r_top,
                tr: r_top,
                br: r_bot,
                bl: r_bot,
            },
        );
        let _ = cr.fill();
        cr.set_source_rgba(pal.primary.0, pal.primary.1, pal.primary.2, 0.55);
        cr.set_line_width(1.0);
        rounded_rect_corners(
            cr,
            tl_left + 0.5,
            py + 0.5,
            tl_w - 1.0,
            ph - 1.0,
            CornerRadii {
                tl: r_top,
                tr: r_top,
                br: r_bot,
                bl: r_bot,
            },
        );
        let _ = cr.stroke();

        // Pane title
        select_font(cr, cairo::FontSlant::Normal, cairo::FontWeight::Bold);
        cr.set_font_size(11.0);
        cr.set_source_rgba(
            pal.on_primary_container.0,
            pal.on_primary_container.1,
            pal.on_primary_container.2,
            0.9,
        );
        show_text_at(cr, &pane.title, tl_left + 8.0, py + 14.0);
    }

    // 3. Per-row labels, spans, and asides.
    for (row_idx, row) in hours.rows.iter().enumerate() {
        let ry = top_pad + row_idx as f64 * row_h;
        let mid_y = ry + row_h * 0.5;

        // Left day + date label column
        if has_labels {
            let weight = if row.today {
                cairo::FontWeight::Bold
            } else {
                cairo::FontWeight::Normal
            };
            if let Some(lbl) = row.label.as_deref() {
                select_font(cr, cairo::FontSlant::Normal, weight);
                cr.set_font_size(12.0);
                cr.set_source_rgba(
                    pal.on_primary_container.0,
                    pal.on_primary_container.1,
                    pal.on_primary_container.2,
                    0.92,
                );
                show_text_at(cr, lbl, 8.0, mid_y + 4.0);
            }
            if let Some(note) = row.note.as_deref() {
                select_font(cr, cairo::FontSlant::Normal, weight);
                cr.set_font_size(11.5);
                let tw = cr.text_extents(note).map_or(14.0, |e| e.width());
                let nx = 68.0 - tw;
                if row.today {
                    let pill_w = (tw + 10.0).max(20.0);
                    let pill_h = 20.0;
                    cr.set_source_rgba(pal.primary.0, pal.primary.1, pal.primary.2, 1.0);
                    rounded_rect(
                        cr,
                        nx + tw / 2.0 - pill_w / 2.0,
                        mid_y - pill_h / 2.0,
                        pill_w,
                        pill_h,
                        pill_h / 2.0,
                    );
                    let _ = cr.fill();
                    cr.set_source_rgba(pal.on_primary.0, pal.on_primary.1, pal.on_primary.2, 1.0);
                } else {
                    cr.set_source_rgba(
                        pal.on_primary_container.0,
                        pal.on_primary_container.1,
                        pal.on_primary_container.2,
                        0.78,
                    );
                }
                show_text_at(cr, note, nx, mid_y + 4.0);
            }
        }

        // Spans inside row
        let pad_v = if is_week { 4.0 } else { 5.0 };
        let avail_h = (row_h - pad_v * 2.0).max(10.0);
        for span in &row.spans {
            if span.to <= hours.from || span.from >= hours.to || span.look == Look::Free {
                continue;
            }
            let sx0 = x_of(span.from);
            let sx1 = x_of(span.to).max(sx0 + 3.0);
            let sw = sx1 - sx0;
            let lanes = span.lanes.max(1);
            let lane = span.lane.min(lanes - 1);
            let lane_gap = if lanes > 1 { 2.0 } else { 0.0 };
            let sh = ((avail_h - lane_gap * f64::from(lanes - 1)) / f64::from(lanes)).max(6.0);
            let sy = ry + pad_v + f64::from(lane) * (sh + lane_gap);
            let alpha = if span.faint { 0.40 } else { 1.0 };

            match span.look {
                Look::Free => {}
                Look::Way => {
                    let wy = sy + sh * 0.5;
                    cr.set_source_rgba(pal.primary.0, pal.primary.1, pal.primary.2, alpha);
                    let has_dot = sw >= 14.0;
                    let dot_r = if has_dot { 3.2 } else { 0.0 };
                    cr.set_line_width(if has_dot { 2.0 } else { 2.8 });
                    cr.set_line_cap(cairo::LineCap::Round);
                    cr.move_to(sx0 + dot_r, wy);
                    cr.line_to(sx1, wy);
                    let _ = cr.stroke();
                    if has_dot {
                        cr.arc(sx0 + dot_r, wy, dot_r, 0.0, TAU);
                        let _ = cr.fill();
                    }
                }
                Look::Solid | Look::Clear => {
                    let is_clear = span.look == Look::Clear;
                    let cut_start = span.from < hours.from;
                    let cut_end = span.to > hours.to || span.open;
                    let rad = (if is_week { 6.0_f64 } else { 9.0_f64 })
                        .min(sw / 2.0)
                        .min(sh / 2.0);
                    let radii = CornerRadii {
                        tl: if cut_start { 0.0 } else { rad },
                        tr: if cut_end { 0.0 } else { rad },
                        br: if cut_end { 0.0 } else { rad },
                        bl: if cut_start { 0.0 } else { rad },
                    };

                    let fill_alpha = if is_clear { alpha * 0.14 } else { alpha };
                    if span.open {
                        let grad = cairo::LinearGradient::new(sx0, 0.0, sx1, 0.0);
                        grad.add_color_stop_rgba(
                            0.0,
                            pal.primary.0,
                            pal.primary.1,
                            pal.primary.2,
                            fill_alpha,
                        );
                        grad.add_color_stop_rgba(
                            0.55,
                            pal.primary.0,
                            pal.primary.1,
                            pal.primary.2,
                            fill_alpha,
                        );
                        grad.add_color_stop_rgba(
                            1.0,
                            pal.primary.0,
                            pal.primary.1,
                            pal.primary.2,
                            0.0,
                        );
                        let _ = cr.set_source(&grad);
                    } else {
                        cr.set_source_rgba(pal.primary.0, pal.primary.1, pal.primary.2, fill_alpha);
                    }
                    rounded_rect_corners(cr, sx0, sy, sw, sh, radii);
                    let _ = cr.fill();

                    if is_clear {
                        if span.open {
                            let grad = cairo::LinearGradient::new(sx0, 0.0, sx1, 0.0);
                            grad.add_color_stop_rgba(
                                0.0,
                                pal.primary.0,
                                pal.primary.1,
                                pal.primary.2,
                                alpha,
                            );
                            grad.add_color_stop_rgba(
                                0.55,
                                pal.primary.0,
                                pal.primary.1,
                                pal.primary.2,
                                alpha,
                            );
                            grad.add_color_stop_rgba(
                                1.0,
                                pal.primary.0,
                                pal.primary.1,
                                pal.primary.2,
                                0.0,
                            );
                            let _ = cr.set_source(&grad);
                        } else {
                            cr.set_source_rgba(pal.primary.0, pal.primary.1, pal.primary.2, alpha);
                        }
                        cr.set_line_width(1.5);
                        rounded_rect_corners(
                            cr,
                            sx0 + 0.75,
                            sy + 0.75,
                            (sw - 1.5).max(1.0),
                            (sh - 1.5).max(1.0),
                            radii,
                        );
                        let _ = cr.stroke();
                    }

                    // Inline span title when wide enough.
                    if let Some(title) = span.title.as_deref().filter(|s| !s.is_empty())
                        && sw >= 38.0
                        && sh >= 14.0
                    {
                        let _ = cr.save();
                        rounded_rect_corners(cr, sx0 + 4.0, sy, (sw - 8.0).max(1.0), sh, radii);
                        cr.clip();
                        select_font(cr, cairo::FontSlant::Normal, cairo::FontWeight::Bold);
                        cr.set_font_size(11.0);
                        let tc = if is_clear {
                            pal.on_primary_container
                        } else {
                            pal.on_primary
                        };
                        cr.set_source_rgba(tc.0, tc.1, tc.2, alpha);
                        show_text_at(cr, title, sx0 + 6.0, sy + sh * 0.5 + 3.8);
                        let _ = cr.restore();
                    }
                }
            }
        }

        // Optional aside label (e.g. birthday)
        if let Some(aside) = row.aside.as_deref().filter(|s| !s.is_empty()) {
            select_font(cr, cairo::FontSlant::Italic, cairo::FontWeight::Normal);
            cr.set_font_size(11.0);
            let aw = cr.text_extents(aside).map_or(0.0, |e| e.width());
            cr.set_source_rgba(
                pal.on_primary_container.0,
                pal.on_primary_container.1,
                pal.on_primary_container.2,
                0.72,
            );
            show_text_at(cr, aside, (tl_right - aw - 4.0).max(tl_left), mid_y + 3.5);
        }
    }

    let bottom_y = top_pad + hours.rows.len() as f64 * row_h;

    // 4. Axis hairline (day view) + time ticks.
    if !is_week {
        cr.set_source_rgba(
            pal.on_primary_container.0,
            pal.on_primary_container.1,
            pal.on_primary_container.2,
            0.24,
        );
        cr.set_line_width(1.0);
        cr.move_to(tl_left, bottom_y + 3.0);
        cr.line_to(tl_right, bottom_y + 3.0);
        let _ = cr.stroke();
    }

    let now_label_span = if !is_week
        && let Some(now) = hours.now
        && now >= hours.from
        && now <= hours.to
        && let Some(now_text) = hours.now_text.as_deref().filter(|s| !s.is_empty())
    {
        select_font(cr, cairo::FontSlant::Normal, cairo::FontWeight::Bold);
        cr.set_font_size(11.0);
        let ntw = cr.text_extents(now_text).map_or(28.0, |e| e.width());
        let nx = (x_of(now) - ntw / 2.0).clamp(tl_left, (tl_right - ntw).max(tl_left));
        Some((nx - 6.0, nx + ntw + 6.0))
    } else {
        None
    };

    let tick_y = bottom_y + 17.0;
    for tick in &hours.ticks {
        if tick.at < hours.from || tick.at > hours.to {
            continue;
        }
        let tx = x_of(tick.at);
        select_font(cr, cairo::FontSlant::Normal, cairo::FontWeight::Normal);
        cr.set_font_size(11.0);
        let tw = cr.text_extents(&tick.text).map_or(0.0, |e| e.width());
        let clamped_x = (tx - tw / 2.0).clamp(tl_left, (tl_right - tw).max(tl_left));
        if let Some((nl, nr)) = now_label_span
            && clamped_x < nr
            && clamped_x + tw > nl
        {
            continue;
        }
        cr.set_source_rgba(
            pal.on_primary_container.0,
            pal.on_primary_container.1,
            pal.on_primary_container.2,
            0.72,
        );
        show_text_at(cr, &tick.text, clamped_x, tick_y);
    }

    // 5. `now` vertical hairline + top indicator dot + `now_text`.
    if let Some(now) = hours.now
        && now >= hours.from
        && now <= hours.to
    {
        let now_row = if hours.rows.len() == 1 {
            Some(0)
        } else {
            hours.rows.iter().position(|r| r.today)
        };
        if let Some(r_idx) = now_row {
            let nx = x_of(now);
            let ny0 = if is_week {
                top_pad + r_idx as f64 * row_h + 4.0
            } else {
                top_pad + 2.0
            };
            let ny1 = if is_week {
                top_pad + (r_idx + 1) as f64 * row_h - 3.0
            } else {
                bottom_y + 4.0
            };

            // Contrast halo then crisp ink hairline
            cr.set_line_cap(cairo::LineCap::Round);
            cr.set_source_rgba(
                pal.primary_container.0,
                pal.primary_container.1,
                pal.primary_container.2,
                0.9,
            );
            cr.set_line_width(5.0);
            cr.move_to(nx, ny0);
            cr.line_to(nx, ny1);
            let _ = cr.stroke();
            cr.arc(nx, ny0, 5.0, 0.0, TAU);
            let _ = cr.fill();

            cr.set_source_rgba(
                pal.on_primary_container.0,
                pal.on_primary_container.1,
                pal.on_primary_container.2,
                1.0,
            );
            cr.set_line_width(2.0);
            cr.move_to(nx, ny0);
            cr.line_to(nx, ny1);
            let _ = cr.stroke();
            cr.arc(nx, ny0, 3.2, 0.0, TAU);
            let _ = cr.fill();

            if !is_week && let Some(now_txt) = hours.now_text.as_deref().filter(|s| !s.is_empty()) {
                select_font(cr, cairo::FontSlant::Normal, cairo::FontWeight::Bold);
                cr.set_font_size(11.0);
                let nw = cr.text_extents(now_txt).map_or(0.0, |e| e.width());
                let clamped = (nx - nw / 2.0).clamp(tl_left, (tl_right - nw).max(tl_left));
                cr.set_source_rgba(
                    pal.on_primary_container.0,
                    pal.on_primary_container.1,
                    pal.on_primary_container.2,
                    1.0,
                );
                show_text_at(cr, now_txt, clamped, tick_y);
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Agenda Vertical Timeline
// ---------------------------------------------------------------------------

pub(crate) fn build_agenda(env: &Rc<CardEnv>, entries: &[Entry]) -> gtk4::Widget {
    let outer = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .spacing(4)
        .hexpand(true)
        .build();

    let has_times = entries
        .iter()
        .any(|e| e.when.is_some() || e.when_note.is_some());
    let max_lane = entries.iter().map(|e| e.lane.min(3)).max().unwrap_or(0);
    let rail_w = 12 + (max_lane as i32) * 9;

    let times = gtk4::SizeGroup::new(gtk4::SizeGroupMode::Horizontal);
    for (idx, entry) in entries.iter().enumerate() {
        let next_is_entry = entries.get(idx + 1).is_some_and(|n| n.look != Look::Free);

        let row = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(10)
            .hexpand(true)
            .build();

        // 1. Tabular left time column
        if has_times {
            let time_col = gtk4::Box::builder()
                .orientation(gtk4::Orientation::Vertical)
                .spacing(1)
                .valign(gtk4::Align::Start)
                .margin_top(4)
                .build();
            if let Some(when) = entry.when.as_deref().filter(|s| !s.is_empty()) {
                let lbl = gtk4::Label::builder()
                    .label(when)
                    .css_classes(["hc-card-when"])
                    .xalign(1.0)
                    .build();
                if entry.faint || entry.look == Look::Free {
                    lbl.set_opacity(0.65);
                }
                time_col.append(&lbl);
            }
            if let Some(note) = entry.when_note.as_deref().filter(|s| !s.is_empty()) {
                time_col.append(
                    &gtk4::Label::builder()
                        .label(note)
                        .css_classes(["hc-card-item-sub"])
                        .xalign(1.0)
                        .build(),
                );
            }
            times.add_widget(&time_col);
            row.append(&time_col);
        }

        // 2. Vertical `Look` rail drawn in Cairo
        let rail = gtk4::DrawingArea::new();
        rail.set_content_width(rail_w);
        rail.set_vexpand(true);
        let look = entry.look;
        let lane = entry.lane.min(3);
        let faint = entry.faint;
        let journey = entry.journey;
        let pal = env.palette;
        rail.set_draw_func(move |_da, cr, _w, h| {
            draw_agenda_rail(
                cr,
                f64::from(h),
                &pal,
                look,
                lane,
                faint,
                journey,
                next_is_entry,
            );
        });
        row.append(&rail);

        // 3. Content column
        let content = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(3)
            .hexpand(true)
            .margin_top(3)
            .margin_bottom(6)
            .build();
        if entry.journey {
            content.add_css_class("hc-card-item");
        }

        let safe_url = entry.url.as_deref().filter(|u| is_safe_url(u));
        let title_cls = if entry.faint || entry.look == Look::Free || entry.look == Look::Way {
            "hc-card-item-sub"
        } else {
            "hc-card-item-title"
        };
        let title_lbl = gtk4::Label::builder()
            .label(&entry.title)
            .css_classes([title_cls, "hc-card-entry"])
            .xalign(0.0)
            .wrap(true)
            .wrap_mode(pango::WrapMode::WordChar)
            .selectable(safe_url.is_none())
            .build();
        if let Some(u) = safe_url {
            title_lbl.add_css_class("hc-tone-accent-fg");
            let attrs = pango::AttrList::new();
            super::insert_pango_attr(
                &attrs,
                pango::AttrInt::new_underline(pango::Underline::Single).into(),
                0,
                entry.title.len(),
            );
            title_lbl.set_attributes(Some(&attrs));
            title_lbl.set_cursor_from_name(Some("pointer"));
            let cb = Rc::clone(&env.callbacks.on_open_url);
            let url_owned = u.to_string();
            let click = gtk4::GestureClick::new();
            click.set_button(1);
            click.connect_released(move |_, _, _, _| cb(url_owned.clone()));
            title_lbl.add_controller(click);
        }
        content.append(&title_lbl);

        if let Some(sub) = entry.subtitle.as_deref().filter(|s| !s.is_empty()) {
            content.append(
                &gtk4::Label::builder()
                    .label(sub)
                    .css_classes(["hc-card-item-sub"])
                    .xalign(0.0)
                    .wrap(true)
                    .wrap_mode(pango::WrapMode::WordChar)
                    .selectable(true)
                    .build(),
            );
        }

        if !entry.notes.is_empty() {
            let notes_flow = gtk4::FlowBox::new();
            notes_flow.set_selection_mode(gtk4::SelectionMode::None);
            notes_flow.set_column_spacing(6);
            notes_flow.set_row_spacing(4);
            notes_flow.set_activate_on_single_click(false);
            for note in &entry.notes {
                let b = nodes::build_badge(&note.text, note.tone, note.icon);
                notes_flow.insert(&b, -1);
                if let Some(fbc) = b.parent().and_downcast::<gtk4::FlowBoxChild>() {
                    fbc.set_focusable(false);
                }
            }
            content.append(&notes_flow);
        }

        row.append(&content);

        // 4. Optional inline button
        if let Some(btn_node) = &entry.button {
            let btn_w = nodes::build_node(env, btn_node);
            btn_w.set_valign(gtk4::Align::Center);
            row.append(&btn_w);
        }

        outer.append(&row);
    }

    outer.upcast()
}

#[allow(clippy::too_many_arguments)]
fn draw_agenda_rail(
    cr: &cairo::Context,
    height: f64,
    pal: &ChartPalette,
    look: Look,
    lane: u32,
    faint: bool,
    journey: bool,
    next_is_entry: bool,
) {
    let left = 3.0 + f64::from(lane) * 9.0;
    let bar_w = 5.5;
    let mid_x = left + bar_w * 0.5;
    let top = 5.0;
    let bot = (height - 5.0).max(top + 8.0);
    let alpha = if faint { 0.38 } else { 1.0 };

    if look == Look::Free {
        cr.set_source_rgba(pal.outline.0, pal.outline.1, pal.outline.2, 0.32);
        cr.set_line_width(1.5);
        cr.set_dash(&[2.0, 4.0], 0.0);
        cr.move_to(mid_x, top);
        cr.line_to(mid_x, bot);
        let _ = cr.stroke();
        return;
    }

    if journey {
        let dot = 3.4;
        cr.set_source_rgba(pal.primary.0, pal.primary.1, pal.primary.2, alpha);
        cr.set_line_width(2.0);
        cr.move_to(mid_x, top + dot);
        cr.line_to(mid_x, (bot - dot).max(top + dot));
        let _ = cr.stroke();
        cr.arc(mid_x, top + dot, dot, 0.0, TAU);
        let _ = cr.fill();
        cr.arc(mid_x, (bot - dot).max(top + dot), dot, 0.0, TAU);
        let _ = cr.fill();
        return;
    }

    match look {
        Look::Solid => {
            cr.set_source_rgba(pal.primary.0, pal.primary.1, pal.primary.2, alpha);
            rounded_rect(cr, left, top, bar_w, bot - top, bar_w * 0.5);
            let _ = cr.fill();
        }
        Look::Clear => {
            cr.set_source_rgba(pal.secondary.0, pal.secondary.1, pal.secondary.2, alpha);
            cr.set_line_width(1.6);
            rounded_rect(
                cr,
                left + 0.8,
                top + 0.8,
                bar_w - 1.6,
                (bot - top - 1.6).max(4.0),
                (bar_w - 1.6) * 0.5,
            );
            let _ = cr.stroke();
        }
        Look::Way => {
            let dot = 3.2;
            let from_y = top + 6.0;
            let to_y = if next_is_entry { height } else { bot };
            cr.set_source_rgba(pal.primary.0, pal.primary.1, pal.primary.2, alpha);
            cr.set_line_width(2.0);
            cr.set_dash(&[3.5, 3.5], 0.0);
            cr.move_to(mid_x, from_y + dot);
            cr.line_to(mid_x, to_y.max(from_y + dot));
            let _ = cr.stroke();
            cr.set_dash(&[], 0.0);
            cr.arc(mid_x, from_y, dot, 0.0, TAU);
            let _ = cr.fill();
        }
        Look::Free => {}
    }
}

// ---------------------------------------------------------------------------
// Shared Cairo Geometry & Text Helpers
// ---------------------------------------------------------------------------

#[derive(Clone, Copy)]
struct CornerRadii {
    tl: f64,
    tr: f64,
    br: f64,
    bl: f64,
}

fn rounded_rect(cr: &cairo::Context, x: f64, y: f64, w: f64, h: f64, r: f64) {
    let r = r.min(w * 0.5).min(h * 0.5).max(0.0);
    rounded_rect_corners(
        cr,
        x,
        y,
        w,
        h,
        CornerRadii {
            tl: r,
            tr: r,
            br: r,
            bl: r,
        },
    );
}

fn rounded_rect_corners(cr: &cairo::Context, x: f64, y: f64, w: f64, h: f64, r: CornerRadii) {
    let max_r = (w * 0.5).min(h * 0.5).max(0.0);
    let tl = r.tl.clamp(0.0, max_r);
    let tr = r.tr.clamp(0.0, max_r);
    let br = r.br.clamp(0.0, max_r);
    let bl = r.bl.clamp(0.0, max_r);

    cr.new_sub_path();
    cr.arc(x + w - tr, y + tr, tr, -FRAC_PI_2, 0.0);
    cr.arc(x + w - br, y + h - br, br, 0.0, FRAC_PI_2);
    cr.arc(x + bl, y + h - bl, bl, FRAC_PI_2, PI);
    cr.arc(x + tl, y + tl, tl, PI, PI + FRAC_PI_2);
    cr.close_path();
}

thread_local! {
    /// What the system writes with. Cairo knows no such name as "the font of the
    /// app", and what it takes for "sans-serif" is another one.
    static FAMILY: String = gtk4::is_initialized_main_thread()
        .then(gtk4::Settings::default)
        .flatten()
        .and_then(|s| s.gtk_font_name())
        .and_then(|name| pango::FontDescription::from_string(&name).family())
        .map_or_else(|| "sans-serif".to_string(), |family| family.to_string());
}

fn select_font(cr: &cairo::Context, slant: cairo::FontSlant, weight: cairo::FontWeight) {
    FAMILY.with(|family| cr.select_font_face(family, slant, weight));
}

/// `show_text` leaves its end as the current point, and the next `arc` would be
/// joined to it by a line.
fn show_text_at(cr: &cairo::Context, text: &str, x: f64, y: f64) {
    cr.move_to(x, y);
    let _ = cr.show_text(text);
    cr.new_path();
}

fn draw_centered_text(
    cr: &cairo::Context,
    text: &str,
    cx: f64,
    baseline_y: f64,
    size: f64,
    weight: cairo::FontWeight,
    color: Rgb,
) {
    select_font(cr, cairo::FontSlant::Normal, weight);
    cr.set_font_size(size);
    cr.set_source_rgba(color.0, color.1, color.2, 1.0);
    let w = cr.text_extents(text).map_or(0.0, |e| e.width());
    show_text_at(cr, text, cx - w * 0.5, baseline_y);
}
