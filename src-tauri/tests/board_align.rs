// SPDX-License-Identifier: GPL-3.0-or-later
//! Board alignment: the mounting matrix against boards described by where
//! their axes point in the vehicle, the two-pose solve from known
//! mountings back to the same four values, the stillness capture, the
//! range checks, and the step-by-step session on simulated frames.

use oxideck::align_session::{AlignSession, AlignStage, POSE_TIMEOUT_US};
use oxideck::board_align::*;
use oxideck::telemetry::{LinkState, TelemetryFrame};

const FORWARD: Vec3 = [1.0, 0.0, 0.0];
const BACK: Vec3 = [-1.0, 0.0, 0.0];
const RIGHT: Vec3 = [0.0, 1.0, 0.0];
const LEFT: Vec3 = [0.0, -1.0, 0.0];
const DOWN: Vec3 = [0.0, 0.0, 1.0];
const UP: Vec3 = [0.0, 0.0, -1.0];

fn mounted(rot: i32, roll_deg: f32, pitch_deg: f32, yaw_deg: f32) -> BoardMounting {
    BoardMounting {
        rot,
        roll_deg,
        pitch_deg,
        yaw_deg,
    }
}

fn close(a: Vec3, b: Vec3, tol: f64) -> bool {
    a.iter().zip(b).all(|(x, y)| (x - y).abs() < tol)
}

/// What a board reads of a vehicle-frame vector, the board given by its
/// forward, right and down axes in the vehicle frame.
fn board_reads(axes: [Vec3; 3], v: Vec3) -> Vec3 {
    let d = |a: Vec3| a[0] * v[0] + a[1] * v[1] + a[2] * v[2];
    [d(axes[0]), d(axes[1]), d(axes[2])]
}

/// The mounting takes what such a board reads back to the vehicle frame.
fn levels(m: &BoardMounting, axes: [Vec3; 3]) -> bool {
    [FORWARD, RIGHT, DOWN, [0.3, -0.5, 0.8]]
        .iter()
        .all(|&v| close(mul_vec(&m.matrix(), board_reads(axes, v)), v, 1e-9))
}

// ---------- the matrix, as the book defines it ----------

#[test]
fn flat_is_the_identity() {
    assert_eq!(BoardMounting::FLAT.matrix(), IDENTITY);
}

#[test]
fn each_coarse_code_is_the_board_the_book_names() {
    // (code, the board's forward, right, down in the vehicle)
    let boards = [
        (0, [FORWARD, RIGHT, DOWN]),
        (1, [RIGHT, BACK, DOWN]),   // arrow to the right
        (2, [BACK, LEFT, DOWN]),    // arrow backward
        (3, [LEFT, FORWARD, DOWN]), // arrow to the left
        (4, [BACK, RIGHT, UP]),     // upside down, arrow backward
        (6, [FORWARD, LEFT, UP]),   // upside down, arrow forward
    ];
    for (code, axes) in boards {
        assert!(levels(&mounted(code, 0.0, 0.0, 0.0), axes), "code {code}");
    }
}

#[test]
fn every_mounting_is_a_proper_rotation() {
    for rot in 0..=ROT_MAX {
        let m = mounted(rot, 33.0, -71.0, 140.0).matrix();
        let p = mul(&m, &transpose(&m));
        for (i, r) in p.iter().enumerate() {
            for (j, x) in r.iter().enumerate() {
                assert!(
                    (x - if i == j { 1.0 } else { 0.0 }).abs() < 1e-12,
                    "rot {rot}"
                );
            }
        }
        let det = m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1])
            - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0])
            + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0]);
        assert!((det - 1.0).abs() < 1e-12, "rot {rot}: det {det}");
    }
}

#[test]
fn fine_offsets_level_boards_tilted_by_them() {
    // Rolled +90: its right points down, its down points left.
    assert!(levels(&mounted(0, 90.0, 0.0, 0.0), [FORWARD, DOWN, LEFT]));
    // Pitched +90: its arrow points up, its down forward.
    assert!(levels(&mounted(0, 0.0, 90.0, 0.0), [UP, RIGHT, FORWARD]));
    // Yawed +90: its arrow points right.
    assert!(levels(&mounted(0, 0.0, 0.0, 90.0), [RIGHT, BACK, DOWN]));
}

#[test]
fn fine_offsets_compose_yaw_after_pitch_after_roll_after_the_coarse_turn() {
    let v = [1.0, 2.0, 3.0];
    let all = mounted(1, 20.0, -35.0, 50.0).matrix();
    let r = mounted(0, 20.0, 0.0, 0.0).matrix();
    let p = mounted(0, 0.0, -35.0, 0.0).matrix();
    let y = mounted(0, 0.0, 0.0, 50.0).matrix();
    let want = mul_vec(&y, mul_vec(&p, mul_vec(&r, coarse(1, v))));
    assert!(close(mul_vec(&all, v), want, 1e-12));
}

#[test]
fn the_vehicle_s_own_limits_apply_to_the_matrix() {
    // Not a number counts as zero; beyond half a turn is held there;
    // an unknown code is cw0.
    assert_eq!(mounted(0, f32::NAN, f32::INFINITY, 0.0).matrix(), IDENTITY);
    assert_eq!(
        mounted(0, 500.0, 0.0, -1.0e9).matrix(),
        mounted(0, 180.0, 0.0, -180.0).matrix()
    );
    for bad in [-1, 8, 255, i32::MIN, i32::MAX] {
        assert_eq!(mounted(bad, 0.0, 0.0, 0.0).matrix(), IDENTITY, "{bad}");
    }
}

// ---------- range checks and clamping ----------

#[test]
fn values_typed_by_hand_are_checked() {
    assert_eq!(
        BoardMounting::checked(6.0, -180.0, 180.0, 12.5),
        Ok(mounted(6, -180.0, 180.0, 12.5))
    );
    for (rot, why) in [
        (8.0, "BRD_ROT"),
        (-1.0, "BRD_ROT"),
        (1.5, "BRD_ROT"),
        (f64::NAN, "BRD_ROT"),
    ] {
        let e = BoardMounting::checked(rot, 0.0, 0.0, 0.0).unwrap_err();
        assert!(e.starts_with(why), "{rot}: {e}");
    }
    let e = BoardMounting::checked(0.0, 180.5, 0.0, 0.0).unwrap_err();
    assert!(e.starts_with("BRD_ROLL_OFF"), "{e}");
    let e = BoardMounting::checked(0.0, 0.0, -181.0, 0.0).unwrap_err();
    assert!(e.starts_with("BRD_PITCH_OFF"), "{e}");
    let e = BoardMounting::checked(0.0, 0.0, 0.0, f64::INFINITY).unwrap_err();
    assert!(e.starts_with("BRD_YAW_OFF"), "{e}");
}

#[test]
fn values_are_clamped_as_the_vehicle_does() {
    assert_eq!(clamp_offset(181.0), 180.0);
    assert_eq!(clamp_offset(-1.0e9), -180.0);
    assert_eq!(clamp_offset(f64::NAN), 0.0);
    assert_eq!(clamp_offset(-42.5), -42.5);
    assert_eq!(
        mounted(9, 200.0, f32::NAN, -300.0).clamped(),
        mounted(0, 180.0, 0.0, -180.0)
    );
    assert_eq!(
        mounted(7, 1.0, 2.0, 3.0).clamped(),
        mounted(7, 1.0, 2.0, 3.0)
    );
}

#[test]
fn the_current_values_come_from_the_parameters() {
    let p = |n: &str| match n {
        "BRD_ROT" => Some(6.0),
        "BRD_ROLL_OFF" => Some(1.5),
        "BRD_PITCH_OFF" => Some(-2.0),
        "BRD_YAW_OFF" => Some(0.0),
        _ => None,
    };
    assert_eq!(
        BoardMounting::from_params(p),
        Some(mounted(6, 1.5, -2.0, 0.0))
    );
    assert_eq!(
        BoardMounting::from_params(|n| if n == "BRD_YAW_OFF" { None } else { Some(0.0) }),
        None
    );
    assert_eq!(mounted(6, 1.5, -2.0, 0.0).values(), [6.0, 1.5, -2.0, 0.0]);
    assert_eq!(mounted(6, 0.0, 0.0, 0.0).rotation_name(), "cw180_flip");
}

// ---------- the two-pose solve ----------

/// The roll and pitch `ATTITUDE` shows for a vehicle whose down is
/// `down_vehicle` (in the vehicle frame), the board truly mounted as
/// `truth`, the vehicle using `in_use`.
fn attitude(truth: &BoardMounting, in_use: &BoardMounting, down_vehicle: Vec3) -> (f64, f64) {
    let board = mul_vec(&transpose(&truth.matrix()), down_vehicle);
    attitude_from_down(mul_vec(&in_use.matrix(), board))
}

fn seen_down(truth: &BoardMounting, in_use: &BoardMounting, down_vehicle: Vec3) -> Vec3 {
    let (r, p) = attitude(truth, in_use, down_vehicle);
    down_from_attitude(r, p)
}

fn nose_up(deg: f64) -> Vec3 {
    let a = deg.to_radians();
    [-a.sin(), 0.0, a.cos()]
}

fn same_values(a: &BoardMounting, b: &BoardMounting) -> bool {
    a.rot == b.rot
        && (a.roll_deg - b.roll_deg).abs() < 0.01
        && (a.pitch_deg - b.pitch_deg).abs() < 0.01
        && (a.yaw_deg - b.yaw_deg).abs() < 0.01
}

#[test]
fn two_poses_give_back_the_four_values_of_a_known_mounting() {
    let truths = [
        mounted(0, 0.0, 0.0, 0.0),
        mounted(0, 3.0, -4.0, 12.0),
        mounted(1, 0.0, 0.0, 0.0),  // arrow to the right: 90 degrees of yaw
        mounted(3, 0.0, 0.0, -5.0), // arrow to the left
        mounted(6, 0.0, 0.0, 0.0),  // upside down, arrow forward
        mounted(4, 2.0, -3.0, 0.0), // upside down, arrow backward
        mounted(1, 4.0, -7.0, 12.0),
        mounted(3, -10.0, 5.0, -20.0),
        mounted(7, 1.0, 1.0, 30.0),
    ];
    let starts = [
        BoardMounting::FLAT,
        mounted(2, 0.0, 0.0, 0.0),
        mounted(5, 3.0, 8.0, -15.0),
    ];
    for truth in &truths {
        for start in &starts {
            for lift in [20.0, 35.0, 60.0] {
                let d1 = seen_down(truth, start, DOWN);
                let d2 = seen_down(truth, start, nose_up(lift));
                let s = two_pose(start, d1, d2).expect("solves");
                assert!(
                    same_values(&s.mounting, truth),
                    "truth {truth:?} from {start:?}, nose {lift}: found {:?}",
                    s.mounting
                );
                assert!((s.pose_angle_deg - lift).abs() < 0.01);
            }
        }
    }
}

#[test]
fn a_90_degree_yaw_offset_comes_back_as_the_coarse_turn() {
    // The same board: written as cw90, not as 90 degrees of offset.
    let truth = mounted(0, 0.0, 0.0, 90.0);
    let d1 = seen_down(&truth, &BoardMounting::FLAT, DOWN);
    let d2 = seen_down(&truth, &BoardMounting::FLAT, nose_up(30.0));
    let s = two_pose(&BoardMounting::FLAT, d1, d2).unwrap();
    assert!(
        same_values(&s.mounting, &mounted(1, 0.0, 0.0, 0.0)),
        "{:?}",
        s.mounting
    );
    // The nose is 90 degrees from the forward in use: the user confirms.
    assert!((s.forward_change_deg - 90.0).abs() < 0.01);
    assert!(s.confirm_forward);
}

#[test]
fn an_upside_down_board_does_not_ask_about_the_forward() {
    let truth = mounted(6, 0.0, 0.0, 0.0);
    let d1 = seen_down(&truth, &BoardMounting::FLAT, DOWN);
    let d2 = seen_down(&truth, &BoardMounting::FLAT, nose_up(30.0));
    let s = two_pose(&BoardMounting::FLAT, d1, d2).unwrap();
    assert!(same_values(&s.mounting, &truth));
    assert!(s.forward_change_deg < 0.01 && !s.confirm_forward);
}

#[test]
fn an_already_right_setting_is_kept() {
    let truth = mounted(1, 4.0, -7.0, 12.0);
    let d1 = seen_down(&truth, &truth, DOWN);
    let d2 = seen_down(&truth, &truth, nose_up(30.0));
    let s = two_pose(&truth, d1, d2).unwrap();
    assert!(same_values(&s.mounting, &truth), "{:?}", s.mounting);
    assert!(s.forward_change_deg < 0.01);
}

#[test]
fn poses_too_close_are_refused() {
    let d1 = seen_down(&BoardMounting::FLAT, &BoardMounting::FLAT, DOWN);
    let d2 = seen_down(&BoardMounting::FLAT, &BoardMounting::FLAT, nose_up(10.0));
    let e = two_pose(&BoardMounting::FLAT, d1, d2).unwrap_err();
    assert_eq!(e, "Raise the nose more (at least 15 degrees)");
    assert!(two_pose(&BoardMounting::FLAT, d1, d1).is_err());
}

#[test]
fn level_only_keeps_the_forward_and_levels_the_board() {
    let truth = mounted(6, 4.0, -3.0, 0.0);
    let start = mounted(6, 0.0, 0.0, 0.0);
    let d1 = seen_down(&truth, &start, DOWN);
    let s = level_only(&start, d1).unwrap();
    assert_eq!(s.mounting.rot, 6);
    let read = mul_vec(&transpose(&truth.matrix()), DOWN);
    assert!(close(mul_vec(&s.mounting.matrix(), read), DOWN, 1e-6));
    assert!(!s.confirm_forward);
}

// ---------- the stillness capture ----------

const TICK_US: u64 = 33_333;

#[test]
fn a_still_second_is_averaged() {
    let mut c = StillCapture::default();
    let mut got = None;
    for i in 0..40u64 {
        // +-0.1 degrees of noise around roll 2, pitch -3.
        let n = if i % 2 == 0 { 0.1f32 } else { -0.1 };
        let r = (2.0f32 + n).to_radians();
        let p = (-3.0f32 - n).to_radians();
        if let Some(d) = c.push(i * TICK_US, r, p, [0.01, -0.01, 0.0]) {
            got = Some((i, d));
            break;
        }
    }
    let (i, d) = got.expect("still");
    assert_eq!(
        i * TICK_US / STILL_WINDOW_US,
        1,
        "after one second, at tick {i}"
    );
    let (r, p) = attitude_from_down(d);
    assert!((r.to_degrees() - 2.0).abs() < 0.05 && (p.to_degrees() + 3.0).abs() < 0.05);
}

#[test]
fn an_upside_down_roll_around_180_averages_right() {
    let mut c = StillCapture::default();
    let mut got = None;
    for i in 0..40u64 {
        // Roll flips between +179.9 and -179.9 degrees.
        let r: f32 = if i % 2 == 0 { 179.9 } else { -179.9 };
        if let Some(d) = c.push(i * TICK_US, r.to_radians(), 0.0, [0.0; 3]) {
            got = Some(d);
            break;
        }
    }
    let d = got.expect("still despite the sign of roll");
    assert!(close(d, [0.0, 0.0, -1.0], 1e-6), "{d:?}");
}

#[test]
fn motion_or_spread_restarts_the_second() {
    let mut c = StillCapture::default();
    // A rate over the limit half way: no result before a full second after it.
    for i in 0..60u64 {
        let rate = if i == 15 { 0.06 } else { 0.0 };
        let d = c.push(i * TICK_US, 0.0, 0.0, [0.0, rate, 0.0]);
        if d.is_some() {
            assert!(i * TICK_US >= 15 * TICK_US + STILL_WINDOW_US, "tick {i}");
            break;
        }
    }
    // A slow drift of 1 degree per second never passes.
    let mut c = StillCapture::default();
    for i in 0..200u64 {
        let p = (i as f32 * TICK_US as f32 / 1e6).to_radians();
        assert!(c.push(i * TICK_US, 0.0, p, [0.0; 3]).is_none());
    }
    // Not a number restarts too.
    let mut c = StillCapture::default();
    c.push(0, 0.0, 0.0, [0.0; 3]);
    c.push(TICK_US, f32::NAN, 0.0, [0.0; 3]);
    assert_eq!(c.progress(), 0.0);
}

// ---------- the session on simulated frames ----------

/// A connected vehicle, disarmed, its board truly `truth`, using
/// `in_use`, standing with its down along `down_vehicle`.
struct Sim {
    f: TelemetryFrame,
    truth: BoardMounting,
    in_use: BoardMounting,
    down: Vec3,
}

impl Sim {
    fn new(truth: BoardMounting, in_use: BoardMounting) -> Self {
        let mut f = TelemetryFrame::grounded("mavlink-udp");
        f.link = LinkState::Connected;
        f.time_us = 10_000_000;
        let mut s = Self {
            f,
            truth,
            in_use,
            down: DOWN,
        };
        s.attitude();
        s
    }
    fn attitude(&mut self) {
        let (r, p) = attitude(&self.truth, &self.in_use, self.down);
        self.f.roll_rad = r as f32;
        self.f.pitch_rad = p as f32;
        self.f.rate_rps = [0.0; 3];
        self.f.attitude_us = self.f.time_us;
    }
    /// Runs `s` seconds of ticks, each with a fresh ATTITUDE.
    fn run(&mut self, a: &mut AlignSession, s: f64) {
        for _ in 0..(s * 1e6 / TICK_US as f64) as u64 {
            self.f.time_us += TICK_US;
            self.attitude();
            a.feed(&self.f);
        }
    }
}

#[test]
fn the_session_finds_an_upside_down_board_in_two_poses() {
    let truth = mounted(6, 2.0, -1.0, 0.0);
    let mut sim = Sim::new(truth, BoardMounting::FLAT);
    let mut a = AlignSession::new();
    a.start(&sim.f, Some(BoardMounting::FLAT)).unwrap();
    assert_eq!(a.stage(), AlignStage::Pose1);
    sim.run(&mut a, 1.2);
    assert_eq!(a.stage(), AlignStage::WaitPose2);
    sim.down = nose_up(30.0);
    a.pose2(&sim.f).unwrap();
    sim.run(&mut a, 1.2);
    let st = a.status();
    assert_eq!(st.stage, AlignStage::Solved, "{}", st.message);
    let found = st.solution.unwrap().mounting;
    // ATTITUDE is single precision: within a few hundredths of a degree.
    assert_eq!(found.rot, 6);
    for (f, t) in [
        (found.roll_deg, 2.0),
        (found.pitch_deg, -1.0),
        (found.yaw_deg, 0.0),
    ] {
        assert!((f - t).abs() < 0.05, "{found:?}");
    }
}

#[test]
fn the_session_asks_for_more_nose_and_takes_pose_2_again() {
    let mut sim = Sim::new(BoardMounting::FLAT, BoardMounting::FLAT);
    let mut a = AlignSession::new();
    a.start(&sim.f, Some(BoardMounting::FLAT)).unwrap();
    sim.run(&mut a, 1.2);
    sim.down = nose_up(8.0);
    a.pose2(&sim.f).unwrap();
    sim.run(&mut a, 1.2);
    let st = a.status();
    assert_eq!(st.stage, AlignStage::WaitPose2);
    assert_eq!(st.message, "Raise the nose more (at least 15 degrees)");
    sim.down = nose_up(25.0);
    a.pose2(&sim.f).unwrap();
    sim.run(&mut a, 1.2);
    assert_eq!(a.stage(), AlignStage::Solved);
}

#[test]
fn the_session_stops_on_its_preconditions() {
    let mut sim = Sim::new(BoardMounting::FLAT, BoardMounting::FLAT);
    let mut a = AlignSession::new();
    // The current values are needed.
    assert!(a.start(&sim.f, None).is_err());
    // Armed.
    sim.f.armed = true;
    assert_eq!(
        a.start(&sim.f, Some(BoardMounting::FLAT)).unwrap_err(),
        "Disarm first"
    );
    sim.f.armed = false;
    // ATTITUDE stopped arriving.
    a.start(&sim.f, Some(BoardMounting::FLAT)).unwrap();
    sim.f.time_us += 600_000;
    a.feed(&sim.f);
    let st = a.status();
    assert_eq!(
        (st.stage, st.message.as_str()),
        (AlignStage::Failed, "No attitude from the vehicle")
    );
    // Armed during a pose.
    sim.attitude();
    a.start(&sim.f, Some(BoardMounting::FLAT)).unwrap();
    sim.f.armed = true;
    a.feed(&sim.f);
    assert_eq!(a.status().message, "Disarm first");
}

#[test]
fn the_session_gives_up_on_a_moving_vehicle() {
    let mut sim = Sim::new(BoardMounting::FLAT, BoardMounting::FLAT);
    let mut a = AlignSession::new();
    a.start(&sim.f, Some(BoardMounting::FLAT)).unwrap();
    let ticks = POSE_TIMEOUT_US / TICK_US + 2;
    for _ in 0..ticks {
        sim.f.time_us += TICK_US;
        sim.attitude();
        sim.f.rate_rps = [0.0, 0.2, 0.0];
        a.feed(&sim.f);
    }
    let st = a.status();
    assert_eq!(
        (st.stage, st.message.as_str()),
        (AlignStage::Failed, "Motion during pose 1")
    );
}

#[test]
fn level_only_from_the_session() {
    let truth = mounted(0, 3.0, -4.0, 0.0);
    let mut sim = Sim::new(truth, BoardMounting::FLAT);
    let mut a = AlignSession::new();
    assert!(a.level_only().is_err());
    a.start(&sim.f, Some(BoardMounting::FLAT)).unwrap();
    sim.run(&mut a, 1.2);
    a.level_only().unwrap();
    let m = a.status().solution.unwrap().mounting;
    let read = mul_vec(&transpose(&truth.matrix()), DOWN);
    assert!(close(mul_vec(&m.matrix(), read), DOWN, 1e-5), "{m:?}");
    a.cancel();
    assert_eq!(a.stage(), AlignStage::Idle);
}
