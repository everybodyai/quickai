//! The small pictures of the window's buttons (the theme, the guides, Settings, a model's menu, the box that adds a
//! model, the chat's), drawn as lines in the colour of the text so that they are sharp at any scale and in both
//! themes, and need no font of pictures. Each is drawn in a square of 24 units, as the usual icon sets are.

use eframe::egui::{self, Color32, Pos2, Rect, Shape, Stroke};

use super::theme;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Icon {
    Sun,
    Moon,
    Help,
    /// About QuickAI: a ring with an i.
    Info,
    Gear,
    Chevron,
    Back,
    Plus,
    Folder,
    Search,
    Download,
    More,
    Send,
    Clip,
    Close,
    Check,
    Computer,
    /// A graphics card: a chip with its pins (the panel's Graphics, C213).
    Chip,
    Sliders,
    /// « and »: the sidebar and the panel at the right are put away and brought back with them, each
    /// pointing the way its side goes.
    DoubleLeft,
    DoubleRight,
    /// ︽ and ︾: the log under the page is brought up and put away with them.
    DoubleUp,
    DoubleDown,
    Chat,
    Refresh,
    Plug,
    Globe,
    Stop,
    Play,
    Copy,
    Pencil,
    // what a model can be wanted for, on the first page of the recommended list
    Code,
    Bulb,
    Image,
    Document,
    Translate,
    Mic,
    FileSearch,
    Film,
    Brush,
    // what a model can do, beside its name
    Eye,
    Headphones,
    Wrench,
    Bolt,
    // what a configuration says of itself, and what can be done with it
    Warn,
    Lock,
    Undo,
    Save,
    Trash,
    Upload,
    // the pages of the Settings: the program's builds, and how it is started
    Package,
    Terminal,
    Keyboard,
    Route,
    /// An address opened in the browser: a box, and an arrow out of its corner.
    External,
    /// What Connect an app gives: the address, two links of a chain; the key.
    Link,
    Key,
    /// Hands-free (C216): the lines of a voice.
    Wave,
    /// A row that opens: › while it is closed (an open one has the ⌄ of `Chevron`).
    ChevronRight,
    /// A model the recommended list says to start with: a star, filled.
    Star,
    /// Earlier messages summarized (C223): lines that grow shorter, and the turn of an arrow.
    Fold,
    /// Jinson's mark at the size of a button: the ring of its dial round its voice (C247).
    Jinson,
}

/// Draws `icon` in `rect` (it is drawn in the largest square that fits, in the middle) in `color`.
pub(super) fn paint(painter: &egui::Painter, rect: Rect, icon: Icon, color: Color32) {
    let side = rect.width().min(rect.height());
    let unit = side / 24.0;
    let origin = rect.center() - egui::vec2(side, side) / 2.0;
    let at = |x: f32, y: f32| Pos2::new(origin.x + x * unit, origin.y + y * unit);
    let stroke = Stroke::new((1.7 * unit).max(1.2), color);
    let line = |points: &[(f32, f32)]| {
        painter.add(Shape::line(
            points.iter().map(|(x, y)| at(*x, *y)).collect(),
            stroke,
        ));
    };
    let ring = |x: f32, y: f32, r: f32| {
        painter.circle_stroke(at(x, y), r * unit, stroke);
    };
    let dot = |x: f32, y: f32, r: f32| {
        painter.circle_filled(at(x, y), r * unit, color);
    };
    match icon {
        Icon::Sun => {
            ring(12.0, 12.0, 4.0);
            for i in 0..8 {
                let a = i as f32 * std::f32::consts::FRAC_PI_4;
                let (s, c) = a.sin_cos();
                line(&[
                    (12.0 + 7.0 * c, 12.0 + 7.0 * s),
                    (12.0 + 9.5 * c, 12.0 + 9.5 * s),
                ]);
            }
        }
        Icon::Moon => {
            // a crescent: most of a circle, and the arc of the circle that bites it
            let mut points = Vec::new();
            for i in 0..=26 {
                let a = (5.0 + i as f32 * 10.0).to_radians();
                points.push((12.0 + 9.0 * a.cos(), 12.0 + 9.0 * a.sin()));
            }
            for i in 0..=16 {
                let a = (216.3 - i as f32 * (162.6 / 16.0)).to_radians();
                points.push((16.85 + 7.0 * a.cos(), 7.15 + 7.0 * a.sin()));
            }
            line(&points);
        }
        Icon::Jinson => {
            ring(12.0, 12.0, 9.0);
            dot(12.0, 12.0, 3.4);
        }
        Icon::Info => {
            ring(12.0, 12.0, 9.0);
            line(&[(12.0, 11.0), (12.0, 16.5)]);
            dot(12.0, 7.8, 1.15);
        }
        Icon::Help => {
            ring(12.0, 12.0, 9.0);
            let mut points = Vec::new();
            for i in 0..=10 {
                let a = (200.0 + i as f32 * 21.0).to_radians();
                points.push((12.0 + 2.6 * a.cos(), 9.6 + 2.6 * a.sin()));
            }
            points.push((12.0, 13.6));
            points.push((12.0, 14.2));
            line(&points);
            dot(12.0, 17.0, 1.1);
        }
        Icon::Gear => {
            ring(12.0, 12.0, 3.0);
            // the body of the wheel, and its eight teeth
            ring(12.0, 12.0, 6.6);
            for i in 0..8 {
                let a = i as f32 * std::f32::consts::FRAC_PI_4;
                let (s, c) = a.sin_cos();
                painter.add(Shape::line_segment(
                    [
                        at(12.0 + 6.6 * c, 12.0 + 6.6 * s),
                        at(12.0 + 9.4 * c, 12.0 + 9.4 * s),
                    ],
                    Stroke::new(stroke.width * 1.9, color),
                ));
            }
        }
        Icon::Chevron => line(&[(6.0, 9.0), (12.0, 15.0), (18.0, 9.0)]),
        Icon::Back => line(&[(15.0, 6.0), (9.0, 12.0), (15.0, 18.0)]),
        Icon::Plus => {
            line(&[(12.0, 5.0), (12.0, 19.0)]);
            line(&[(5.0, 12.0), (19.0, 12.0)]);
        }
        Icon::Folder => line(&[
            (3.0, 18.0),
            (3.0, 6.0),
            (9.5, 6.0),
            (11.5, 8.0),
            (21.0, 8.0),
            (21.0, 18.0),
            (3.0, 18.0),
        ]),
        Icon::Search => {
            ring(10.5, 10.5, 6.5);
            line(&[(15.5, 15.5), (20.0, 20.0)]);
        }
        Icon::Download => {
            line(&[(12.0, 4.0), (12.0, 15.0)]);
            line(&[(7.0, 10.5), (12.0, 15.5), (17.0, 10.5)]);
            line(&[(5.0, 20.0), (19.0, 20.0)]);
        }
        Icon::More => {
            for x in [5.0, 12.0, 19.0] {
                dot(x, 12.0, 1.7);
            }
        }
        Icon::Send => {
            line(&[(5.0, 12.0), (18.0, 12.0)]);
            line(&[(12.5, 6.0), (18.5, 12.0), (12.5, 18.0)]);
        }
        Icon::Clip => {
            // a paper clip: two long sides joined by turns
            let mut points = vec![(15.5, 7.0), (15.5, 16.0)];
            for i in 0..=8 {
                let a = (i as f32 * 22.5).to_radians();
                points.push((12.0 + 3.5 * a.cos(), 16.0 + 3.5 * a.sin()));
            }
            points.push((8.5, 6.0));
            for i in 0..=8 {
                let a = (180.0 + i as f32 * 22.5).to_radians();
                points.push((11.0 + 2.5 * a.cos(), 6.0 + 2.5 * a.sin()));
            }
            points.push((13.5, 15.0));
            line(&points);
        }
        Icon::Close => {
            line(&[(6.0, 6.0), (18.0, 18.0)]);
            line(&[(18.0, 6.0), (6.0, 18.0)]);
        }
        Icon::Check => line(&[(5.0, 12.5), (9.5, 17.0), (19.0, 7.5)]),
        Icon::Computer => {
            line(&[
                (3.0, 5.0),
                (21.0, 5.0),
                (21.0, 16.0),
                (3.0, 16.0),
                (3.0, 5.0),
            ]);
            line(&[(8.5, 20.0), (15.5, 20.0)]);
            line(&[(12.0, 16.0), (12.0, 20.0)]);
        }
        Icon::Chip => {
            line(&[
                (6.0, 6.0),
                (18.0, 6.0),
                (18.0, 18.0),
                (6.0, 18.0),
                (6.0, 6.0),
            ]);
            line(&[
                (9.5, 9.5),
                (14.5, 9.5),
                (14.5, 14.5),
                (9.5, 14.5),
                (9.5, 9.5),
            ]);
            for at in [9.5, 14.5] {
                line(&[(at, 2.5), (at, 6.0)]);
                line(&[(at, 18.0), (at, 21.5)]);
                line(&[(2.5, at), (6.0, at)]);
                line(&[(18.0, at), (21.5, at)]);
            }
        }
        Icon::Sliders => {
            line(&[(4.0, 8.0), (13.0, 8.0)]);
            line(&[(19.0, 8.0), (20.0, 8.0)]);
            ring(16.0, 8.0, 2.4);
            line(&[(4.0, 16.0), (6.5, 16.0)]);
            line(&[(12.5, 16.0), (20.0, 16.0)]);
            ring(9.5, 16.0, 2.4);
        }
        Icon::DoubleLeft => {
            line(&[(12.0, 6.5), (6.5, 12.0), (12.0, 17.5)]);
            line(&[(18.0, 6.5), (12.5, 12.0), (18.0, 17.5)]);
        }
        Icon::DoubleUp => {
            line(&[(6.5, 12.0), (12.0, 6.5), (17.5, 12.0)]);
            line(&[(6.5, 18.0), (12.0, 12.5), (17.5, 18.0)]);
        }
        Icon::DoubleDown => {
            line(&[(6.5, 6.0), (12.0, 11.5), (17.5, 6.0)]);
            line(&[(6.5, 12.0), (12.0, 17.5), (17.5, 12.0)]);
        }
        Icon::DoubleRight => {
            line(&[(6.0, 6.5), (11.5, 12.0), (6.0, 17.5)]);
            line(&[(12.0, 6.5), (17.5, 12.0), (12.0, 17.5)]);
        }
        Icon::Chat => line(&[
            (4.0, 5.0),
            (20.0, 5.0),
            (20.0, 16.0),
            (10.0, 16.0),
            (5.5, 20.0),
            (5.5, 16.0),
            (4.0, 16.0),
            (4.0, 5.0),
        ]),
        Icon::Refresh => {
            let mut points = Vec::new();
            for i in 0..=20 {
                let a = (-60.0 + i as f32 * 15.0).to_radians();
                points.push((12.0 + 7.5 * a.cos(), 12.0 + 7.5 * a.sin()));
            }
            line(&points);
            let end = (-60.0f32).to_radians();
            let (ex, ey) = (12.0 + 7.5 * end.cos(), 12.0 + 7.5 * end.sin());
            line(&[(ex - 4.5, ey - 0.6), (ex, ey), (ex - 0.4, ey + 4.6)]);
        }
        Icon::Plug => {
            // two prongs, the body of the plug, and its cord
            line(&[(9.0, 2.5), (9.0, 7.5)]);
            line(&[(15.0, 2.5), (15.0, 7.5)]);
            let mut body = vec![(6.0, 7.5), (18.0, 7.5), (18.0, 12.0)];
            for i in 0..=8 {
                let a = (i as f32 * 22.5).to_radians();
                body.push((12.0 + 6.0 * a.cos(), 12.0 + 5.0 * a.sin()));
            }
            body.push((6.0, 7.5));
            line(&body);
            line(&[(12.0, 17.0), (12.0, 21.5)]);
        }
        Icon::Globe => {
            ring(12.0, 12.0, 9.0);
            line(&[(3.0, 12.0), (21.0, 12.0)]);
            // a meridian: an ellipse as tall as the globe
            let points: Vec<(f32, f32)> = (0..=24)
                .map(|i| {
                    let a = (i as f32 * 15.0).to_radians();
                    (12.0 + 4.0 * a.cos(), 12.0 + 9.0 * a.sin())
                })
                .collect();
            line(&points);
        }
        Icon::Pencil => {
            // a pencil slanting up to the right, its point at the bottom left, and the line where its tip begins
            line(&[
                (16.5, 4.0),
                (20.0, 7.5),
                (8.0, 19.5),
                (4.0, 20.0),
                (4.5, 16.0),
                (16.5, 4.0),
            ]);
            line(&[(14.0, 6.5), (17.5, 10.0)]);
        }
        Icon::Copy => {
            // two sheets, the front one whole
            line(&[
                (8.5, 8.5),
                (19.5, 8.5),
                (19.5, 19.5),
                (8.5, 19.5),
                (8.5, 8.5),
            ]);
            line(&[
                (15.5, 8.5),
                (15.5, 4.5),
                (4.5, 4.5),
                (4.5, 15.5),
                (8.5, 15.5),
            ]);
        }
        Icon::External => {
            line(&[
                (13.0, 5.0),
                (5.0, 5.0),
                (5.0, 19.0),
                (19.0, 19.0),
                (19.0, 11.0),
            ]);
            line(&[(14.0, 4.0), (20.0, 4.0), (20.0, 10.0)]);
            line(&[(20.0, 4.0), (11.0, 13.0)]);
        }
        Icon::Link => {
            // two links of a chain, at 45 degrees, each a loop with round ends
            let link = |cx: f32, cy: f32| {
                let (ux, uy) = (
                    std::f32::consts::FRAC_1_SQRT_2,
                    -std::f32::consts::FRAC_1_SQRT_2,
                );
                let (nx, ny) = (-uy, ux);
                let (h, r) = (3.0, 3.2);
                let mut points = Vec::new();
                for (end, from) in [(h, -90.0_f32), (-h, 90.0)] {
                    for i in 0..=8 {
                        let a = (from + i as f32 * 22.5).to_radians();
                        let (s, c) = a.sin_cos();
                        points.push((
                            cx + end * ux + r * (c * ux + s * nx),
                            cy + end * uy + r * (c * uy + s * ny),
                        ));
                    }
                }
                points.push(points[0]);
                line(&points);
            };
            link(8.6, 15.4);
            link(15.4, 8.6);
        }
        Icon::Key => {
            ring(8.0, 16.0, 4.0);
            line(&[(10.9, 13.1), (20.0, 4.0)]);
            line(&[(17.0, 7.0), (19.5, 9.5)]);
            line(&[(14.6, 9.4), (16.6, 11.4)]);
        }
        Icon::ChevronRight => line(&[(9.0, 6.0), (15.0, 12.0), (9.0, 18.0)]),
        Icon::Fold => {
            line(&[(4.0, 6.5), (20.0, 6.5)]);
            line(&[(4.0, 12.0), (14.0, 12.0)]);
            line(&[(4.0, 17.5), (9.5, 17.5)]);
            line(&[(16.5, 14.5), (19.5, 17.5), (16.5, 20.5)]);
        }
        Icon::Star => {
            // five triangles round a pentagon, each convex, in the order of the hands of a clock
            let point = |r: f32, k: f32| {
                let a = -std::f32::consts::FRAC_PI_2 + k * std::f32::consts::PI / 5.0;
                at(12.0 + r * a.cos(), 12.8 + r * a.sin())
            };
            let inner: Vec<Pos2> = (0..5).map(|i| point(4.4, (2 * i + 1) as f32)).collect();
            painter.add(Shape::convex_polygon(inner.clone(), color, Stroke::NONE));
            for i in 0..5 {
                let tip = point(10.5, (2 * i) as f32);
                painter.add(Shape::convex_polygon(
                    vec![inner[(i + 4) % 5], tip, inner[i]],
                    color,
                    Stroke::NONE,
                ));
            }
        }
        Icon::Wave => {
            // the lines of a voice, of the heights it has
            for (x, half) in [
                (3.0, 1.5),
                (7.0, 5.5),
                (11.0, 9.0),
                (15.0, 3.5),
                (19.0, 6.5),
                (22.0, 1.5),
            ] {
                line(&[(x, 12.0 - half), (x, 12.0 + half)]);
            }
        }
        Icon::Play => {
            painter.add(Shape::convex_polygon(
                vec![at(8.0, 5.0), at(19.5, 12.0), at(8.0, 19.0)],
                color,
                Stroke::NONE,
            ));
        }
        Icon::Stop => {
            painter.rect_filled(
                Rect::from_min_max(at(7.0, 7.0), at(17.0, 17.0)),
                1.8 * unit,
                color,
            );
        }
        Icon::Code => {
            line(&[(8.0, 6.0), (2.5, 12.0), (8.0, 18.0)]);
            line(&[(16.0, 6.0), (21.5, 12.0), (16.0, 18.0)]);
            line(&[(13.5, 4.5), (10.5, 19.5)]);
        }
        Icon::Bulb => {
            // a bulb: a round top narrowing to its base, and the two lines of the base
            let mut points = vec![(9.5, 15.0)];
            for i in 0..=10 {
                let a = (135.0 + i as f32 * 27.0).to_radians();
                points.push((12.0 + 6.5 * a.cos(), 9.0 + 6.5 * a.sin()));
            }
            points.push((14.5, 15.0));
            line(&points);
            line(&[(9.5, 15.0), (9.5, 17.0), (14.5, 17.0), (14.5, 15.0)]);
            line(&[(10.0, 20.0), (14.0, 20.0)]);
        }
        Icon::Image => {
            line(&[
                (3.5, 4.5),
                (20.5, 4.5),
                (20.5, 19.5),
                (3.5, 19.5),
                (3.5, 4.5),
            ]);
            ring(9.0, 9.5, 1.8);
            line(&[
                (3.5, 17.0),
                (9.5, 12.0),
                (13.5, 15.5),
                (16.0, 13.5),
                (20.5, 17.5),
            ]);
        }
        Icon::Document => {
            line(&[
                (14.0, 3.0),
                (6.0, 3.0),
                (6.0, 21.0),
                (18.0, 21.0),
                (18.0, 7.0),
                (14.0, 3.0),
                (14.0, 7.0),
                (18.0, 7.0),
            ]);
            line(&[(9.0, 12.0), (15.0, 12.0)]);
            line(&[(9.0, 16.0), (13.5, 16.0)]);
        }
        Icon::Translate => {
            // a character of a script on the left and a Latin A on the right
            line(&[(3.0, 6.0), (12.0, 6.0)]);
            line(&[(7.5, 3.5), (7.5, 6.0)]);
            line(&[(10.0, 6.0), (8.0, 11.0), (4.0, 14.0)]);
            line(&[(6.0, 8.5), (11.0, 13.0)]);
            line(&[(12.5, 20.5), (16.5, 10.5), (20.5, 20.5)]);
            line(&[(14.0, 17.0), (19.0, 17.0)]);
        }
        Icon::Mic => {
            let mut points = vec![(9.0, 6.0)];
            for i in 0..=8 {
                let a = (180.0 + i as f32 * 22.5).to_radians();
                points.push((12.0 + 3.0 * a.cos(), 6.0 + 3.0 * a.sin()));
            }
            points.push((15.0, 12.0));
            for i in 0..=8 {
                let a = (i as f32 * 22.5).to_radians();
                points.push((12.0 + 3.0 * a.cos(), 12.0 + 3.0 * a.sin()));
            }
            points.push((9.0, 6.0));
            line(&points);
            let cup: Vec<(f32, f32)> = (0..=12)
                .map(|i| {
                    let a = (i as f32 * 15.0).to_radians();
                    (12.0 + 6.5 * a.cos(), 11.0 + 6.5 * a.sin())
                })
                .collect();
            line(&cup);
            line(&[(12.0, 17.5), (12.0, 21.0)]);
        }
        Icon::FileSearch => {
            line(&[(13.0, 3.0), (5.0, 3.0), (5.0, 21.0), (10.5, 21.0)]);
            line(&[(13.0, 3.0), (17.0, 7.0), (17.0, 10.0)]);
            line(&[(13.0, 3.0), (13.0, 7.0), (17.0, 7.0)]);
            ring(15.0, 15.5, 3.2);
            line(&[(17.4, 17.9), (20.5, 21.0)]);
        }
        Icon::Film => {
            line(&[
                (3.5, 5.0),
                (20.5, 5.0),
                (20.5, 19.0),
                (3.5, 19.0),
                (3.5, 5.0),
            ]);
            line(&[(7.5, 5.0), (7.5, 19.0)]);
            line(&[(16.5, 5.0), (16.5, 19.0)]);
            line(&[(3.5, 12.0), (7.5, 12.0)]);
            line(&[(16.5, 12.0), (20.5, 12.0)]);
        }
        Icon::Brush => {
            // a brush slanting down to the left, and its stroke
            line(&[(19.5, 3.5), (11.0, 12.0)]);
            line(&[(21.0, 5.0), (12.5, 13.5)]);
            line(&[(19.5, 3.5), (21.0, 5.0)]);
            line(&[
                (11.0, 12.0),
                (8.0, 13.0),
                (6.5, 17.0),
                (3.5, 20.0),
                (8.5, 19.5),
                (11.5, 16.5),
                (12.5, 13.5),
            ]);
        }
        Icon::Eye => {
            let lid = |sign: f32| -> Vec<(f32, f32)> {
                (0..=16)
                    .map(|i| {
                        let x = 2.0 + i as f32 * 1.25;
                        let t = (x - 12.0) / 10.0;
                        (x, 12.0 + sign * 6.5 * (1.0 - t * t))
                    })
                    .collect()
            };
            line(&lid(-1.0));
            line(&lid(1.0));
            ring(12.0, 12.0, 3.0);
        }
        Icon::Headphones => {
            let band: Vec<(f32, f32)> = (0..=12)
                .map(|i| {
                    let a = (180.0 + i as f32 * 15.0).to_radians();
                    (12.0 + 8.5 * a.cos(), 13.0 + 8.5 * a.sin())
                })
                .collect();
            line(&band);
            line(&[
                (3.5, 13.0),
                (3.5, 19.5),
                (7.5, 19.5),
                (7.5, 14.5),
                (3.5, 14.5),
            ]);
            line(&[
                (20.5, 13.0),
                (20.5, 19.5),
                (16.5, 19.5),
                (16.5, 14.5),
                (20.5, 14.5),
            ]);
        }
        Icon::Wrench => line(&wrench()),
        Icon::Bolt => line(&[
            (13.5, 2.5),
            (4.5, 13.5),
            (11.5, 13.5),
            (10.5, 21.5),
            (19.5, 10.5),
            (12.5, 10.5),
            (13.5, 2.5),
        ]),
        Icon::Warn => {
            line(&[(12.0, 3.5), (21.5, 20.0), (2.5, 20.0), (12.0, 3.5)]);
            line(&[(12.0, 9.5), (12.0, 14.0)]);
            dot(12.0, 17.0, 1.1);
        }
        Icon::Lock => {
            line(&[
                (5.0, 11.0),
                (19.0, 11.0),
                (19.0, 21.0),
                (5.0, 21.0),
                (5.0, 11.0),
            ]);
            // the shackle: two sides and the half circle that joins them
            let mut points = vec![(8.0, 11.0), (8.0, 7.0)];
            for i in 0..=8 {
                let a = (180.0 + i as f32 * 22.5).to_radians();
                points.push((12.0 + 4.0 * a.cos(), 7.0 + 4.0 * a.sin()));
            }
            points.push((16.0, 11.0));
            line(&points);
        }
        Icon::Undo => {
            line(&[(9.0, 14.0), (4.0, 9.0), (9.0, 4.0)]);
            // back along the top, round the right and home along the bottom
            let mut points = vec![(4.0, 9.0)];
            for i in 0..=8 {
                let a = (-90.0 + i as f32 * 22.5).to_radians();
                points.push((14.5 + 5.5 * a.cos(), 14.5 + 5.5 * a.sin()));
            }
            points.push((11.0, 20.0));
            line(&points);
        }
        Icon::Save => {
            line(&[
                (3.0, 3.0),
                (16.0, 3.0),
                (21.0, 8.0),
                (21.0, 21.0),
                (3.0, 21.0),
                (3.0, 3.0),
            ]);
            line(&[(7.0, 21.0), (7.0, 13.0), (17.0, 13.0), (17.0, 21.0)]);
            line(&[(7.0, 3.0), (7.0, 8.0), (15.0, 8.0)]);
        }
        Icon::Trash => {
            line(&[(3.0, 6.0), (21.0, 6.0)]);
            line(&[(8.5, 6.0), (8.5, 3.5), (15.5, 3.5), (15.5, 6.0)]);
            line(&[(5.5, 6.0), (6.5, 21.0), (17.5, 21.0), (18.5, 6.0)]);
        }
        Icon::Upload => {
            line(&[(12.0, 15.0), (12.0, 4.0)]);
            line(&[(7.0, 8.5), (12.0, 3.5), (17.0, 8.5)]);
            line(&[(5.0, 20.0), (19.0, 20.0)]);
        }
        Icon::Package => {
            line(&[
                (12.0, 3.0),
                (20.0, 7.5),
                (20.0, 16.5),
                (12.0, 21.0),
                (4.0, 16.5),
                (4.0, 7.5),
                (12.0, 3.0),
            ]);
            line(&[(4.0, 7.5), (12.0, 12.0), (20.0, 7.5)]);
            line(&[(12.0, 12.0), (12.0, 21.0)]);
        }
        Icon::Terminal => {
            line(&[
                (3.0, 5.0),
                (21.0, 5.0),
                (21.0, 19.0),
                (3.0, 19.0),
                (3.0, 5.0),
            ]);
            line(&[(7.0, 9.5), (10.0, 12.0), (7.0, 14.5)]);
            line(&[(12.5, 15.0), (17.0, 15.0)]);
        }
        Icon::Keyboard => {
            line(&[
                (2.0, 6.0),
                (22.0, 6.0),
                (22.0, 18.0),
                (2.0, 18.0),
                (2.0, 6.0),
            ]);
            for x in [6.0, 10.0, 14.0, 18.0] {
                dot(x, 10.0, 1.1);
            }
            line(&[(7.0, 14.5), (17.0, 14.5)]);
        }
        Icon::Route => {
            // a way from one point to another, with a turn and back
            ring(6.0, 19.0, 2.2);
            ring(18.0, 5.0, 2.2);
            line(&[
                (8.2, 19.0),
                (15.0, 19.0),
                (17.5, 18.0),
                (18.5, 15.5),
                (17.5, 13.0),
                (15.0, 12.0),
                (9.0, 12.0),
                (6.5, 11.0),
                (5.5, 8.5),
                (6.5, 6.0),
                (9.0, 5.0),
                (15.8, 5.0),
            ]);
        }
    }
}

/// The outline of a wrench, in the square of 24: a round head at the top right with its jaw open away from the handle,
/// and the handle down to a round end at the bottom left, drawn along the diagonal (as the usual icon sets draw it).
fn wrench() -> Vec<(f32, f32)> {
    // along the wrench (u, toward the jaw) and across it (v), from the middle of the head
    let head = (15.4_f32, 8.6_f32);
    let (along, across) = (
        (
            std::f32::consts::FRAC_1_SQRT_2,
            -std::f32::consts::FRAC_1_SQRT_2,
        ),
        (
            std::f32::consts::FRAC_1_SQRT_2,
            std::f32::consts::FRAC_1_SQRT_2,
        ),
    );
    let place = |u: f32, v: f32| {
        (
            head.0 + u * along.0 + v * across.0,
            head.1 + u * along.1 + v * across.1,
        )
    };
    let round: f32 = 5.6; // the head
    let jaw: f32 = 2.1; // half the opening of the jaw
    let deep = 0.9; // where the jaw's floor is, from the middle of the head
    let half: f32 = 1.65; // half the handle
    let reach = 14.4; // from the middle of the head to the end of the handle
    let arc = |from: f32, to: f32, steps: usize, centre: f32, r: f32| -> Vec<(f32, f32)> {
        (0..=steps)
            .map(|i| {
                let a = (from + (to - from) * i as f32 / steps as f32).to_radians();
                place(centre + r * a.cos(), r * a.sin())
            })
            .collect()
    };
    let lip = (jaw / round).asin().to_degrees();
    let neck = 180.0 - (half / round).asin().to_degrees();
    let mut points = vec![
        place((round * round - jaw * jaw).sqrt(), jaw),
        place(deep, jaw),
        place(deep, -jaw),
    ];
    points.extend(arc(-lip, -neck, 14, 0.0, round));
    points.extend(arc(-90.0, -270.0, 8, -reach + half, half));
    points.extend(arc(neck, lip, 14, 0.0, round));
    points
}

/// A button that is a picture and nothing else: no frame until the pointer is on it, `hover` said when it rests
/// there. `on` draws it pressed (its popup is open).
pub(super) fn icon_button(
    ui: &mut egui::Ui,
    icon: Icon,
    size: egui::Vec2,
    enabled: bool,
    on: bool,
) -> egui::Response {
    let sense = if enabled {
        egui::Sense::click()
    } else {
        egui::Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(size, sense);
    if ui.is_rect_visible(rect) {
        let p = theme::palette();
        let fill = if on || response.is_pointer_button_down_on() {
            p.raised_active
        } else if response.hovered() && enabled {
            p.raised_hover
        } else {
            Color32::TRANSPARENT
        };
        ui.painter().rect_filled(rect, 5.0, fill);
        let color = if !enabled {
            p.faint
        } else if response.hovered() || on {
            p.text
        } else {
            p.body
        };
        let side = (size.y - 10.0).clamp(12.0, 18.0);
        let square = Rect::from_center_size(rect.center(), egui::vec2(side, side));
        paint(ui.painter(), square, icon, color);
    }
    response
}

/// A button with a picture before its words, drawn as the window's buttons are (`role`), the least `height` high.
pub(super) fn labelled_button(
    ui: &mut egui::Ui,
    role: theme::Role,
    enabled: bool,
    icon: Icon,
    text: &str,
    height: f32,
) -> egui::Response {
    pictured_button(ui, role, enabled, icon, text, egui::vec2(0.0, height))
}

/// A button as `labelled_button`'s, as big as `size`: one of a card, where they stand under each other.
pub(super) fn wide_button(
    ui: &mut egui::Ui,
    role: theme::Role,
    icon: Icon,
    text: &str,
    size: egui::Vec2,
) -> egui::Response {
    pictured_button(ui, role, true, icon, text, size)
}

fn pictured_button(
    ui: &mut egui::Ui,
    role: theme::Role,
    enabled: bool,
    icon: Icon,
    text: &str,
    least: egui::Vec2,
) -> egui::Response {
    let icon_side = 14.0;
    let gap = 6.0;
    let pad = 11.0;
    let font = egui::TextStyle::Button.resolve(ui.style());
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_string(), font, Color32::PLACEHOLDER);
    let natural = pad * 2.0 + icon_side + gap + galley.size().x;
    let size = egui::vec2(natural.max(least.x), least.y);
    // the button is drawn by egui (so that its colours are the role's, hovered and pressed), with room left for the
    // picture, which is drawn over it
    let response = theme::button_sized(ui, role, enabled, "", size);
    if ui.is_rect_visible(response.rect) {
        let rect = response.rect;
        let visuals = ui.style().interact(&response);
        let color = text_color(role, enabled, visuals.fg_stroke.color);
        let left = rect.left() + (rect.width() - (icon_side + gap + galley.size().x)) / 2.0;
        let square = Rect::from_min_size(
            Pos2::new(left, rect.center().y - icon_side / 2.0),
            egui::vec2(icon_side, icon_side),
        );
        paint(ui.painter(), square, icon, color);
        ui.painter().galley(
            Pos2::new(
                square.right() + gap,
                rect.center().y - galley.size().y / 2.0,
            ),
            galley,
            color,
        );
    }
    response
}

/// A button that is a picture in a frame, drawn as the window's buttons are (`role`), `size` big: for a header whose
/// actions are known by their pictures, each named by the text that is shown when the pointer rests on it.
pub(super) fn framed_icon_button(
    ui: &mut egui::Ui,
    role: theme::Role,
    enabled: bool,
    icon: Icon,
    size: egui::Vec2,
) -> egui::Response {
    let response = theme::button_sized(ui, role, enabled, "", size);
    if ui.is_rect_visible(response.rect) {
        let visuals = ui.style().interact(&response);
        let color = text_color(role, enabled, visuals.fg_stroke.color);
        let side = (size.y - 13.0).clamp(12.0, 18.0);
        let square = Rect::from_center_size(response.rect.center(), egui::vec2(side, side));
        paint(ui.painter(), square, icon, color);
    }
    response
}

/// An item of a menu: its picture and words at the left, the width of the menu, lit when the pointer is on it. One that is
/// not `enabled` is greyed (and says why on hover, when it is asked to); a `danger` one is in the colour of what ends something.
pub(super) fn menu_item(
    ui: &mut egui::Ui,
    icon: Icon,
    text: &str,
    enabled: bool,
    danger: bool,
) -> egui::Response {
    ui.add_enabled_ui(enabled, |ui| {
        let p = theme::palette();
        let width = ui.available_width();
        let (rect, response) =
            ui.allocate_exact_size(egui::vec2(width, 28.0), egui::Sense::click());
        if ui.is_rect_visible(rect) {
            if response.hovered() && enabled {
                ui.painter().rect_filled(rect, 4.0, p.raised_hover);
            }
            let color = if !enabled {
                p.faint
            } else if danger {
                p.bad
            } else if response.hovered() {
                p.text
            } else {
                p.body
            };
            let square = Rect::from_min_size(
                Pos2::new(rect.left() + 8.0, rect.center().y - 7.0),
                egui::vec2(14.0, 14.0),
            );
            paint(ui.painter(), square, icon, color);
            ui.painter().text(
                Pos2::new(square.right() + 10.0, rect.center().y),
                egui::Align2::LEFT_CENTER,
                text,
                egui::TextStyle::Button.resolve(ui.style()),
                color,
            );
        }
        response
    })
    .inner
}

/// An item of a menu with the key that does the same at its right end (`Ctrl+,`), or none (`""`); `icon` may be none,
/// and the words keep their place either way.
pub(super) fn menu_item_keyed(
    ui: &mut egui::Ui,
    icon: Option<Icon>,
    text: &str,
    key: &str,
) -> egui::Response {
    let p = theme::palette();
    let width = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, 30.0), egui::Sense::click());
    if ui.is_rect_visible(rect) {
        if response.hovered() {
            ui.painter().rect_filled(rect, 5.0, p.raised_hover);
        }
        let color = if response.hovered() { p.text } else { p.body };
        let square = Rect::from_min_size(
            Pos2::new(rect.left() + 8.0, rect.center().y - 7.0),
            egui::vec2(14.0, 14.0),
        );
        if let Some(icon) = icon {
            paint(ui.painter(), square, icon, color);
        }
        ui.painter().text(
            Pos2::new(square.right() + 10.0, rect.center().y),
            egui::Align2::LEFT_CENTER,
            text,
            egui::TextStyle::Button.resolve(ui.style()),
            color,
        );
        if !key.is_empty() {
            ui.painter().text(
                Pos2::new(rect.right() - 8.0, rect.center().y),
                egui::Align2::RIGHT_CENTER,
                key,
                egui::TextStyle::Small.resolve(ui.style()),
                p.faint,
            );
        }
    }
    response
}

/// A copy button: a picture of two sheets, a tick for a moment once it has copied `text`. `salt` tells it from the
/// other copy buttons of the window.
pub(super) fn copy_button(ui: &mut egui::Ui, salt: &str, text: &str) {
    let id = egui::Id::new(("copied", salt));
    let now = ui.input(|i| i.time);
    let copied_at: Option<f64> = ui.data(|d| d.get_temp(id));
    let just = copied_at.is_some_and(|at| now - at < 1.5);
    let icon = if just { Icon::Check } else { Icon::Copy };
    let response = framed_icon_button(ui, theme::Role::Normal, true, icon, egui::vec2(28.0, 24.0))
        .on_hover_text(if just { "Copied" } else { "Copy" });
    if response.clicked() {
        ui.ctx().copy_text(text.to_string());
        ui.data_mut(|d| d.insert_temp(id, now));
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(1600));
    } else if just {
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(200));
    }
}

/// The colour of the words of a button of `role`: what egui would draw them in, but the role's own for the roles that
/// have one.
fn text_color(role: theme::Role, enabled: bool, drawn: Color32) -> Color32 {
    let p = theme::palette();
    if !enabled {
        return p.faint;
    }
    match role {
        theme::Role::Primary => p.on_accent,
        theme::Role::Danger => p.bad,
        theme::Role::Quiet => p.muted,
        theme::Role::Normal => drawn,
    }
}
