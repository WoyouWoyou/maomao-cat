use std::f64::consts::FRAC_PI_4;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Pose {
    Idle,
    Left,
    Right,
    Mouse,
    Up,
    UpRight,
    LookRight,
    DownRight,
    Down,
    DownLeft,
    LookLeft,
    UpLeft,
    Resting,
}

impl Pose {
    pub(crate) fn gaze(dx: f64, dy: f64) -> Self {
        if dx.hypot(dy) < 40.0 {
            return Self::Idle;
        }
        const DIRECTIONS: [Pose; 8] = [
            Pose::LookRight,
            Pose::UpRight,
            Pose::Up,
            Pose::UpLeft,
            Pose::LookLeft,
            Pose::DownLeft,
            Pose::Down,
            Pose::DownRight,
        ];
        let octant = (dy.atan2(dx) / FRAC_PI_4).round() as i32;
        DIRECTIONS[octant.rem_euclid(8) as usize]
    }
}
