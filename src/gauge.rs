//! Gauge rendering, reproducing the Rainmeter original's geometry:
//! 116 px dial, temperature arc + needle sweeping 254° from 143°
//! (20–100 °C), load arc along the bottom, scale marks 20/40/60/80/100,
//! label at top, big temperature centre, `NN% LOAD` below. Angles are
//! screen degrees: 0° = east, increasing clockwise (y down).

use eframe::egui::{pos2, Color32, FontId, Painter, Pos2, Rect, Stroke, Vec2};

pub const GAUGE_SIZE: f32 = 116.0;
pub const GAUGE_GAP: f32 = 8.0;

const DIAL_START: f32 = 143.0;
const DIAL_SWEEP: f32 = 254.0;
const ARC_MIN: f32 = 20.0;
const ARC_MAX: f32 = 100.0;

pub const CPU_ACCENT: Color32 = Color32::from_rgb(99, 209, 229); // cyan
pub const GPU_ACCENT: Color32 = Color32::from_rgb(154, 214, 75); // green
const AMBER: Color32 = Color32::from_rgb(242, 181, 77);
const RED: Color32 = Color32::from_rgb(248, 101, 101);

pub struct GaugeSpec {
    pub label: &'static str,
    pub accent: Color32,
    pub warning: f32,
    pub high: f32,
}

pub const CPU: GaugeSpec = GaugeSpec {
    label: "CPU",
    accent: CPU_ACCENT,
    warning: 70.0,
    high: 85.0,
};
pub const GPU: GaugeSpec = GaugeSpec {
    label: "GPU",
    accent: GPU_ACCENT,
    warning: 75.0,
    high: 88.0,
};

fn polar(center: Pos2, radius: f32, deg: f32) -> Pos2 {
    let rad = deg.to_radians();
    pos2(center.x + radius * rad.cos(), center.y + radius * rad.sin())
}

fn arc_points(center: Pos2, radius: f32, from_deg: f32, sweep_deg: f32) -> Vec<Pos2> {
    let steps = ((sweep_deg.abs() / 2.0) as usize).max(2);
    (0..=steps)
        .map(|i| {
            polar(
                center,
                radius,
                from_deg + sweep_deg * i as f32 / steps as f32,
            )
        })
        .collect()
}

fn temp_color(spec: &GaugeSpec, temp: Option<f32>) -> Color32 {
    match temp {
        Some(t) if t >= spec.high => RED,
        Some(t) if t >= spec.warning => AMBER,
        _ => spec.accent,
    }
}

/// Paint one gauge into `rect` (expected `GAUGE_SIZE` square).
pub fn paint(
    painter: &Painter,
    rect: Rect,
    spec: &GaugeSpec,
    temp: Option<f32>,
    load: Option<f32>,
) {
    let center = rect.center();
    let s = rect.width() / GAUGE_SIZE; // scale factor vs. original pixels

    // Bezel + dial face (gradients of the original approximated with
    // layered circles; exact stops are in @Resources/Variables.inc).
    painter.circle_filled(center, 57.1 * s, Color32::from_rgb(28, 33, 39));
    painter.circle_stroke(
        center,
        57.1 * s,
        Stroke::new(0.8 * s, Color32::from_rgba_unmultiplied(146, 162, 172, 160)),
    );
    painter.circle_filled(center, 53.2 * s, Color32::from_rgb(20, 25, 31));
    painter.circle_stroke(
        center,
        53.2 * s,
        Stroke::new(0.75 * s, Color32::from_rgba_unmultiplied(90, 105, 118, 120)),
    );

    // Ticks: 17 over the dial sweep, every 4th is a main tick.
    for i in 0..=16 {
        let deg = DIAL_START + DIAL_SWEEP * i as f32 / 16.0;
        let main = i % 4 == 0;
        let (r0, r1) = if main { (45.5, 51.0) } else { (48.0, 51.0) };
        let color = if main {
            Color32::from_rgba_unmultiplied(185, 199, 208, 215)
        } else {
            Color32::from_rgba_unmultiplied(151, 171, 185, 143)
        };
        painter.line_segment(
            [polar(center, r0 * s, deg), polar(center, r1 * s, deg)],
            Stroke::new(if main { 0.95 } else { 0.65 } * s, color),
        );
    }

    // Temperature track + arc (radius ~42.5 in the original).
    let track = Color32::from_rgba_unmultiplied(110, 133, 149, 79);
    painter.add(eframe::egui::Shape::line(
        arc_points(center, 42.5 * s, DIAL_START, DIAL_SWEEP),
        Stroke::new(1.6 * s, track),
    ));
    let color = temp_color(spec, temp);
    if let Some(t) = temp {
        let frac = ((t - ARC_MIN) / (ARC_MAX - ARC_MIN)).clamp(0.0, 1.0);
        if frac > 0.0 {
            painter.add(eframe::egui::Shape::line(
                arc_points(center, 42.5 * s, DIAL_START, DIAL_SWEEP * frac),
                Stroke::new(1.6 * s, color.gamma_multiply(0.71)),
            ));
        }
        // Needle.
        let deg = DIAL_START + DIAL_SWEEP * frac;
        let tip = polar(center, 49.0 * s, deg);
        let base_l = polar(center, 40.0 * s, deg - 2.6);
        let base_r = polar(center, 40.0 * s, deg + 2.6);
        painter.add(eframe::egui::Shape::convex_polygon(
            vec![tip, base_l, polar(center, 41.2 * s, deg), base_r],
            color,
            Stroke::NONE,
        ));
    }

    // Load arc along the bottom: from 124° sweeping -68° (original).
    let load_track = Color32::from_rgba_unmultiplied(117, 137, 151, 101);
    painter.add(eframe::egui::Shape::line(
        arc_points(center, 48.2 * s, 124.0, -68.0),
        Stroke::new(1.8 * s, load_track),
    ));
    if let Some(l) = load {
        let frac = (l / 100.0).clamp(0.0, 1.0);
        if frac > 0.0 {
            painter.add(eframe::egui::Shape::line(
                arc_points(center, 48.2 * s, 124.0, -68.0 * frac),
                Stroke::new(1.8 * s, spec.accent.gamma_multiply(0.9)),
            ));
        }
    }

    // Divider line above the load text (original: y=72.5, x 47..69).
    painter.line_segment(
        [
            rect.min + Vec2::new(47.0 * s, 72.5 * s),
            rect.min + Vec2::new(69.0 * s, 72.5 * s),
        ],
        Stroke::new(0.65 * s, Color32::from_rgba_unmultiplied(130, 148, 160, 49)),
    );

    // Scale marks at the original coordinates.
    let mark_font = FontId::proportional(7.5 * s);
    let mark_color = Color32::from_rgb(150, 168, 181);
    for (text, x, y) in [
        ("20", 28.45, 80.27),
        ("40", 24.89, 41.49),
        ("60", 58.0, 20.5),
        ("80", 91.11, 41.49),
        ("100", 87.55, 80.27),
    ] {
        painter.text(
            rect.min + Vec2::new(x * s, y * s),
            eframe::egui::Align2::CENTER_CENTER,
            text,
            mark_font.clone(),
            mark_color,
        );
    }

    // Label (letter-spaced in the original; spaced manually here).
    let label: String = spec.label.chars().flat_map(|c| [c, '\u{2009}']).collect();
    painter.text(
        rect.min + Vec2::new(58.0 * s, 34.5 * s),
        eframe::egui::Align2::CENTER_CENTER,
        label.trim_end(),
        FontId::proportional(11.0 * s),
        spec.accent,
    );

    // Temperature, centre.
    let (temp_text, temp_size) = match temp {
        Some(t) => (format!("{}°C", t.round() as i32), 29.0),
        None => ("N/A".to_owned(), 19.0),
    };
    painter.text(
        rect.min + Vec2::new(58.0 * s, 55.5 * s),
        eframe::egui::Align2::CENTER_CENTER,
        temp_text,
        FontId::proportional(temp_size * s),
        Color32::from_rgb(240, 246, 250),
    );

    // Load, below the divider.
    let load_text = match load {
        Some(l) => format!("{}% LOAD", l.round() as i32),
        None => "N/A".to_owned(),
    };
    painter.text(
        rect.min + Vec2::new(58.0 * s, 89.0 * s),
        eframe::egui::Align2::CENTER_CENTER,
        load_text,
        FontId::proportional(10.5 * s),
        Color32::from_rgb(201, 214, 222),
    );
}
