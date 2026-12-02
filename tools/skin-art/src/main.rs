use std::fs;

use tiny_skia::{FillRule, LineCap, Paint, Path, PathBuilder, Pixmap, Rect, Stroke, Transform};

type Rgb = [u8; 3];

struct Palette {
    name: &'static str,
    coat: Rgb,
    shade: Rgb,
    light: Rgb,
    ink: Rgb,
    ear: Rgb,
    eyes: Rgb,
}

const POSES: [(&str, f32, f32); 13] = [
    ("idle", 0.0, 0.0),
    ("left", -1.0, 0.5),
    ("right", 1.0, 0.5),
    ("mouse", 1.0, 1.0),
    ("up", 0.0, -1.0),
    ("up-right", 1.0, -1.0),
    ("look-right", 1.0, 0.0),
    ("down-right", 1.0, 1.0),
    ("down", 0.0, 1.0),
    ("down-left", -1.0, 1.0),
    ("look-left", -1.0, 0.0),
    ("up-left", -1.0, -1.0),
    ("resting", 0.0, 1.0),
];

fn main() -> Result<(), Box<dyn std::error::Error>> {
    for palette in [
        Palette {
            name: "coal",
            coat: [56, 60, 72],
            shade: [39, 42, 54],
            light: [89, 91, 107],
            ink: [27, 29, 38],
            ear: [185, 105, 129],
            eyes: [249, 212, 117],
        },
        Palette {
            name: "cream",
            coat: [235, 179, 125],
            shade: [193, 118, 73],
            light: [255, 227, 181],
            ink: [96, 57, 45],
            ear: [219, 121, 120],
            eyes: [149, 190, 132],
        },
    ] {
        let path = format!("assets/skins/{}", palette.name);
        fs::create_dir_all(&path)?;
        for (pose, gaze_x, gaze_y) in POSES {
            render(&palette, pose, gaze_x, gaze_y).save_png(format!("{path}/{pose}.png"))?;
        }
    }
    Ok(())
}

fn render(p: &Palette, pose: &str, gaze_x: f32, gaze_y: f32) -> Pixmap {
    let mut canvas = Pixmap::new(192, 208).unwrap();
    let lying = pose == "resting";
    let floor = 198.0;
    let body_y = if lying { 139.0 } else { 119.0 };
    let face_y = if lying { 137.0 } else { 79.0 + gaze_y * 3.0 };
    let face_x = if lying { 57.0 } else { 63.0 + gaze_x * 4.0 };

    let mut tail = PathBuilder::new();
    tail.move_to(137.0, 160.0);
    tail.cubic_to(
        159.0,
        185.0,
        183.0,
        160.0,
        167.0,
        if lying { 163.0 } else { 129.0 },
    );
    stroke(&mut canvas, &tail.finish().unwrap(), 16.0, p.shade);

    oval(
        &mut canvas,
        48.0,
        body_y,
        102.0,
        floor - body_y - 4.0,
        p.ink,
    );
    oval(
        &mut canvas,
        50.0,
        body_y + 2.0,
        98.0,
        floor - body_y - 8.0,
        p.coat,
    );
    oval(
        &mut canvas,
        101.0,
        body_y + 12.0,
        38.0,
        floor - body_y - 19.0,
        p.shade,
    );
    oval(
        &mut canvas,
        46.0,
        body_y + 1.0,
        55.0,
        floor - body_y - 4.0,
        p.light,
    );

    for (x, y, w) in if lying {
        [(47.0, 177.0, 56.0), (29.0, 185.0, 57.0)]
    } else {
        [
            (
                74.0,
                if pose == "right" || pose == "mouse" {
                    165.0
                } else {
                    182.0
                },
                28.0,
            ),
            (41.0, if pose == "left" { 153.0 } else { 182.0 }, 27.0),
        ]
    } {
        oval(&mut canvas, x, y, w, 17.0, p.ink);
        oval(&mut canvas, x + 2.0, y + 2.0, w - 4.0, 12.5, p.shade);
    }

    for direction in [-1.0, 1.0] {
        let ex = face_x + direction * 26.0;
        triangle(
            &mut canvas,
            [
                (ex - 15.0, face_y + 12.0),
                (ex + direction * 5.0, face_y - 30.0),
                (ex + 15.0, face_y + 9.0),
            ],
            p.ink,
        );
        triangle(
            &mut canvas,
            [
                (ex - 11.0, face_y + 11.0),
                (ex + direction * 4.0, face_y - 22.0),
                (ex + 11.0, face_y + 9.0),
            ],
            p.ear,
        );
    }

    oval(&mut canvas, face_x - 43.0, face_y - 1.0, 86.0, 63.0, p.ink);
    oval(&mut canvas, face_x - 41.0, face_y + 1.0, 82.0, 59.0, p.coat);
    oval(
        &mut canvas,
        face_x - 22.0,
        face_y + 37.0,
        44.0,
        20.0,
        p.light,
    );

    for eye in [-1.0, 1.0] {
        let x = face_x + eye * 18.0;
        let y = face_y + 24.0;
        if lying {
            let mut lid = PathBuilder::new();
            lid.move_to(x - 5.0, y + 5.0);
            lid.quad_to(x, y + 10.0, x + 5.0, y + 5.0);
            stroke(&mut canvas, &lid.finish().unwrap(), 2.2, p.ink);
        } else {
            oval(&mut canvas, x - 7.5, y - 1.0, 15.0, 13.0, p.ink);
            oval(&mut canvas, x - 6.0, y, 12.0, 10.0, p.eyes);
            let pupil = x + gaze_x * 2.5;
            oval(&mut canvas, pupil - 1.6, y + 1.8 + gaze_y, 3.2, 6.8, p.ink);
        }
        oval(&mut canvas, x + eye * 8.0 - 3.0, y + 13.0, 6.0, 3.0, p.ear);
    }

    triangle(
        &mut canvas,
        [
            (face_x - 4.0, face_y + 40.0),
            (face_x + 4.0, face_y + 40.0),
            (face_x, face_y + 45.0),
        ],
        p.ink,
    );
    let mut mouth = PathBuilder::new();
    mouth.move_to(face_x - 8.0, face_y + 47.0);
    mouth.quad_to(face_x - 5.0, face_y + 51.0, face_x, face_y + 46.0);
    mouth.quad_to(face_x + 5.0, face_y + 51.0, face_x + 8.0, face_y + 47.0);
    stroke(&mut canvas, &mouth.finish().unwrap(), 1.7, p.ink);
    canvas
}

fn paint([r, g, b]: Rgb) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color_rgba8(r, g, b, 255);
    p
}

fn fill(target: &mut Pixmap, path: &Path, color: Rgb) {
    target.fill_path(
        path,
        &paint(color),
        FillRule::Winding,
        Transform::identity(),
        None,
    );
}

fn oval(target: &mut Pixmap, x: f32, y: f32, w: f32, h: f32, color: Rgb) {
    fill(
        target,
        &PathBuilder::from_oval(Rect::from_xywh(x, y, w, h).unwrap()).unwrap(),
        color,
    );
}

fn triangle(target: &mut Pixmap, [a, b, c]: [(f32, f32); 3], color: Rgb) {
    let mut polygon = PathBuilder::new();
    polygon.move_to(a.0, a.1);
    polygon.line_to(b.0, b.1);
    polygon.line_to(c.0, c.1);
    polygon.close();
    fill(target, &polygon.finish().unwrap(), color);
}

fn stroke(target: &mut Pixmap, path: &Path, width: f32, color: Rgb) {
    let style = Stroke {
        width,
        line_cap: LineCap::Round,
        ..Stroke::default()
    };
    target.stroke_path(path, &paint(color), &style, Transform::identity(), None);
}
