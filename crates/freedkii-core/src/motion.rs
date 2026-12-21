//! Recovered sub-tile motion helpers (`0x46DA70`, `0x46E650`, `0x4C70C0`).
//!
//! Creature positions are 12.12 fixed point (`0x1000` per tile), matching
//! `creature+0x1a` and `creature+0x1e`. The path model keeps a route of
//! tile waypoints, a 12.12 position and the remaining 16.16 route length;
//! `0x4C64B0`/`0x4C6F70` plan the route and `0x4CB600` derives progress.

/// Fixed-point units per tile in 12.12 positions.
pub const TILE_SCALE: i32 = 0x1000;
/// Cutoff applied to the scaled squared distance in `0x46DA70`.
pub const ARRIVAL_SQUARED_SCALED: i64 = 0x200;
/// Progress value `0x4CB600` returns when a move has finished.
pub const MOTION_PROGRESS_DONE: u32 = 0x10000;
/// Bit 0 of `creature+0xf0`, toggled by `0x46DA70` while moving.
pub const MOTION_STOP_BIT: u8 = 0x01;

/// Whether `0x48eaf0` reports action-state byte `4` for `action_id`.
///
/// The 29-byte-stride table at `0x6cf09c` is runtime initialized. The
/// parsed constructor stores write state byte `4` only for action ids
/// `0x13` and `0x15`; the remaining rows stay zero or undecoded. This
/// helper exposes the recovered writes for handler `06`'s early accept.
pub fn action_state_is_four(action_id: u8) -> bool {
    matches!(action_id, 0x13 | 0x15)
}

/// A 12.12 world position, the layout of `creature+0x1a`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct SubTilePoint {
    /// X position in 12.12 fixed point.
    pub x: i32,
    /// Y position in 12.12 fixed point.
    pub y: i32,
    /// Z position in 12.12 fixed point.
    pub z: i32,
}

impl SubTilePoint {
    /// The centre of `at` in 12.12 world units.
    pub const fn from_tile(at: (i32, i32)) -> SubTilePoint {
        SubTilePoint {
            x: at.0.wrapping_mul(TILE_SCALE),
            y: at.1.wrapping_mul(TILE_SCALE),
            z: 0,
        }
    }

    /// The containing tile, by arithmetic shift as in `0x4AA140`.
    pub const fn tile(self) -> (i32, i32) {
        (self.x >> 12, self.y >> 12)
    }
}

/// The scaled squared x/y distance computed by `0x46DA70`.
///
/// The original takes the absolute x and y deltas, multiplies each by
/// itself into a 64-bit product, shifts each right by 12, and adds them.
pub fn arrival_distance(from: SubTilePoint, to: SubTilePoint) -> i64 {
    let dx = i64::from(from.x) - i64::from(to.x);
    let dy = i64::from(from.y) - i64::from(to.y);
    ((dx * dx) >> 12) + ((dy * dy) >> 12)
}

/// Whether `from` is inside `0x46DA70`'s `0x200` arrival threshold.
pub fn arrives_46da70(from: SubTilePoint, to: SubTilePoint) -> bool {
    arrival_distance(from, to) < ARRIVAL_SQUARED_SCALED
}

/// Apply `0x46DA70`'s stop-bit update to `creature+0xf0`.
///
/// Below the threshold the original clears bit 0 and records that it
/// reached the target at `creature+0x3da`; otherwise it toggles bit 0.
/// The `+0x3da` marker has no port field and is left to the caller.
pub fn adjust_stop_bit_46da70(from: SubTilePoint, to: SubTilePoint, flags: u8) -> u8 {
    if arrives_46da70(from, to) {
        flags & !MOTION_STOP_BIT
    } else {
        flags ^ MOTION_STOP_BIT
    }
}

/// The 2048-entry sine table at `0x6B59E8`, indexed by an 11-bit yaw.
///
/// Entry `i` is `floor(sin(i * pi / 1024) * 65536)` truncated toward
/// zero, matching the shipped dwords for all 2048 indices.
pub fn sin_angle_6b59e8(yaw: u16) -> i32 {
    let index = usize::from(yaw & 0x7ff) as f64;
    let radians = index * std::f64::consts::PI / 1024.0;
    (radians.sin() * 65536.0) as i32
}

/// The cosine table at `0x6B61E8`, the same table shifted by `0x200`.
pub fn cos_angle_6b61e8(yaw: u16) -> i32 {
    sin_angle_6b59e8(yaw.wrapping_add(0x200))
}

/// The kind-2 handler `08` stand-off point behind a target.
///
/// The step is `0x2000` in 12.12 units, or `0x400` for the short step.
/// The original subtracts the scaled sine from x and adds the scaled
/// cosine to y, placing the point behind a target facing `yaw`.
pub fn chase_standoff_point(
    target: SubTilePoint,
    yaw: u16,
    short_step: bool,
) -> SubTilePoint {
    let step = if short_step { 0x400i64 } else { 0x2000i64 };
    let sine =
        (step * i64::from(sin_angle_6b59e8(yaw))) >> 16;
    let cosine =
        (step * i64::from(cos_angle_6b61e8(yaw))) >> 16;
    SubTilePoint {
        x: target.x.wrapping_sub(sine as i32),
        y: target.y.wrapping_add(cosine as i32),
        z: target.z,
    }
}

/// The `creature+0x3e5` word update performed by `0x4C70C0`.
///
/// Flags bit 1 lands in creature bit 17, bit 2 in bit 18, and bit 7 in
/// bit 19; the rest of the word is preserved. The high flag bits 3..6
/// become the argument to `0x4CBB10` and are not part of this word.
pub fn apply_motion_flags_4c70c0(current: u32, flags: u16) -> u32 {
    let flags = u32::from(flags);
    let bits = (((flags & 0x6) << 4) | (flags & 0x80)) << 12;
    (current & 0xfff1_ffff) | bits
}

/// The progress value returned by `0x4CB600` (`jmp` target of `0x4CBC50`).
///
/// A set `+0x10e` bit 6 (`0x40`) or a zero route total reports
/// [`MOTION_PROGRESS_DONE`] at once. Otherwise the original divides the
/// remaining 16.16 distance by the total in 16.16 and subtracts that
/// quotient from `0x10000`.
pub fn motion_progress_4cb600(done: bool, total: i32, remaining: i32) -> u32 {
    if done || total == 0 {
        return MOTION_PROGRESS_DONE;
    }
    let quotient = ((i64::from(remaining) << 16) / i64::from(total)) as i32;
    MOTION_PROGRESS_DONE.wrapping_sub(quotient as u32)
}

/// One full route planned by the `0x4C64B0`/`0x4C6F70` path search.
///
/// Waypoints exclude the starting tile and include the destination tile.
/// `total` and `remaining` are 16.16 tile lengths, matching the dwords at
/// `+0xFA`, `+0xFE` and `+0x102`; `position` is the moving 12.12 point at
/// `entity+0x1a`/`+0x1e`.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct MotionRoute {
    /// Waypoints in tile coordinates, excluding the start.
    pub waypoints: Vec<(i32, i32)>,
    /// Current 12.12 position.
    pub position: SubTilePoint,
    /// Index of the waypoint the mover is heading for.
    pub next: usize,
    /// Total route length in 16.16 tiles.
    pub total: i32,
    /// Remaining route length in 16.16 tiles.
    pub remaining: i32,
    /// Whether the final waypoint has been reached.
    pub done: bool,
}

impl MotionRoute {
    /// Plan a route from `from` through `waypoints`.
    pub fn new(
        from: SubTilePoint,
        waypoints: Vec<(i32, i32)>,
    ) -> MotionRoute {
        let tiles = waypoints.len() as i32;
        let total = tiles.saturating_mul(TILE_SCALE).wrapping_shl(4);
        MotionRoute {
            waypoints,
            position: from,
            next: 0,
            total,
            remaining: total,
            done: tiles == 0,
        }
    }

    /// The `0x4CB600` progress value for the current remaining length.
    pub fn progress(&self) -> u32 {
        motion_progress_4cb600(
            self.done,
            self.total,
            self.remaining,
        )
    }

    /// Advance the 12.12 position by `velocity` units this tick.
    ///
    /// The mover consumes the remaining distance to each waypoint centre
    /// and carries the excess into the next segment, the way the sub-tile
    /// motion update does. `position` stops short of the final centre when
    /// the tick's velocity runs out; arriving marks `done`.
    pub fn advance(&mut self, velocity: i32) -> bool {
        if self.done {
            return false;
        }
        let mut budget = i64::from(velocity.max(0));
        let mut remaining_total = i64::from(self.remaining);
        let mut changed = false;
        while budget > 0 && !self.done {
            let Some(&(wx, wy)) = self.waypoints.get(self.next) else {
                self.done = true;
                self.remaining = 0;
                break;
            };
            let target = SubTilePoint::from_tile((wx, wy));
            let dx = i64::from(target.x - self.position.x);
            let dy = i64::from(target.y - self.position.y);
            let dist = dx.abs() + dy.abs();
            if dist <= budget {
                self.position = target;
                budget -= dist;
                self.next += 1;
                let leg16 = ((dist as i32).max(0).wrapping_mul(16))
                    as i64;
                remaining_total =
                    (remaining_total - leg16).max(0);
                changed = true;
                if self.next >= self.waypoints.len() {
                    self.done = true;
                    self.remaining = 0;
                    break;
                }
            } else if dist > 0 {
                let step_x = dx.signum() * budget.min(dx.abs());
                let step_y = dy.signum() * budget.min(dy.abs());
                self.position.x += step_x as i32;
                self.position.y += step_y as i32;
                remaining_total =
                    (remaining_total - (budget << 4)).max(0);
                budget = 0;
                changed = true;
            } else {
                self.next += 1;
            }
        }
        self.remaining =
            remaining_total.clamp(0, i64::from(self.total)) as i32;
        changed
    }
}

/// Velocity in 12.12 units per tick for a move cooldown in ticks.
///
/// A zero cooldown is a one-tile step this tick. Positive cooldowns spread
/// one tile across that many ticks, at least one 12.12 unit per tick.
pub fn velocity_for_move_cooldown(cooldown: u32) -> i32 {
    if cooldown == 0 {
        TILE_SCALE
    } else {
        (TILE_SCALE / cooldown as i32).max(1)
    }
}

/// The four dwords `0x4CBAD0` stores at `entity+0x84`..`+0x90`.
///
/// The original shifts every argument left by 4 on the way in, and
/// `0x4CBC20`/`0x4CBBF0` shift the fields right by 4 on the way out, so
/// the endpoints keep their 12.12 values while stored at 16.16.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct MotionEndpoints {
    /// First endpoint x (`+0x84`, 16.16).
    pub from_x16: i32,
    /// First endpoint y (`+0x88`, 16.16).
    pub from_y16: i32,
    /// Second endpoint x (`+0x8c`, 16.16).
    pub to_x16: i32,
    /// Second endpoint y (`+0x90`, 16.16).
    pub to_y16: i32,
}

impl MotionEndpoints {
    /// The `0x4CBAD0` write of `from` with a zero second endpoint.
    pub const fn commit_4cbad0(from: SubTilePoint) -> MotionEndpoints {
        MotionEndpoints {
            from_x16: from.x.wrapping_shl(4),
            from_y16: from.y.wrapping_shl(4),
            to_x16: 0,
            to_y16: 0,
        }
    }

    /// The first endpoint as read back by `0x4CBBF0`.
    pub const fn first_4cbbf0(self) -> (i32, i32) {
        (self.from_x16 >> 4, self.from_y16 >> 4)
    }

    /// The second endpoint as read back by `0x4CBC20`.
    pub const fn second_4cbc20(self) -> (i32, i32) {
        (self.to_x16 >> 4, self.to_y16 >> 4)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arrival_threshold_matches_46da70_scaling() {
        let origin = SubTilePoint::default();
        // Two axes at 0x400 each produce 0x100 + 0x100 == 0x200, which
        // is not below the threshold.
        let edge = SubTilePoint { x: 0x400, y: 0x400, z: 0 };
        assert_eq!(arrival_distance(origin, edge), 0x200);
        assert!(!arrives_46da70(origin, edge));
        let inside = SubTilePoint { x: 0x3ff, y: 0x3ff, z: 0 };
        assert!(arrives_46da70(origin, inside));
        assert_eq!(SubTilePoint::from_tile((3, 4)).tile(), (3, 4));
        assert_eq!(SubTilePoint::from_tile((3, 4)).x, 3 * TILE_SCALE);
    }

    #[test]
    fn stop_bit_clears_on_arrival_and_toggles_while_moving() {
        let origin = SubTilePoint::default();
        let near = SubTilePoint { x: 0x3ff, y: 0, z: 0 };
        let far = SubTilePoint { x: TILE_SCALE, y: 0, z: 0 };
        assert_eq!(adjust_stop_bit_46da70(origin, near, 0x03), 0x02);
        assert_eq!(adjust_stop_bit_46da70(origin, far, 0x02), 0x03);
        assert_eq!(adjust_stop_bit_46da70(origin, far, 0x03), 0x02);
    }

    #[test]
    fn commit_flags_and_progress_follow_4c70c0_4cb600() {
        assert_eq!(apply_motion_flags_4c70c0(0xffff_ffff, 0), 0xfff1_ffff);
        assert_eq!(apply_motion_flags_4c70c0(0, 0x02), 0x0002_0000);
        assert_eq!(apply_motion_flags_4c70c0(0, 0x04), 0x0004_0000);
        assert_eq!(apply_motion_flags_4c70c0(0, 0x80), 0x0008_0000);
        assert_eq!(motion_progress_4cb600(true, 10, 10), 0x10000);
        assert_eq!(motion_progress_4cb600(false, 0, 0), 0x10000);
        assert_eq!(motion_progress_4cb600(false, 100, 100), 0);
        assert_eq!(motion_progress_4cb600(false, 100, 50), 0x8000);
        let point = SubTilePoint { x: 3 * TILE_SCALE, y: -2, z: 7 };
        let endpoints = MotionEndpoints::commit_4cbad0(point);
        assert_eq!(endpoints.first_4cbbf0(), (point.x, point.y));
        assert_eq!(endpoints.second_4cbc20(), (0, 0));
    }

    #[test]
    fn route_advance_uses_velocity_and_builds_progress() {
        let start = SubTilePoint::from_tile((0, 0));
        let mut route = MotionRoute::new(
            start,
            vec![(1, 0), (2, 0)],
        );
        assert_eq!(route.total, 2 * TILE_SCALE * 16);
        assert_eq!(route.progress(), 0);
        assert!(route.advance(0x800));
        assert_eq!(route.position.x, 0x800);
        assert_eq!(route.progress(), 0x4000);
        assert!(route.advance(0x800));
        assert_eq!(route.next, 1);
        assert_eq!(route.progress(), 0x8000);
        assert!(route.advance(0x1000));
        assert!(route.done);
        assert_eq!(route.progress(), MOTION_PROGRESS_DONE);
        assert_eq!(route.remaining, 0);
        assert_eq!(velocity_for_move_cooldown(0), TILE_SCALE);
        assert_eq!(velocity_for_move_cooldown(4), 0x400);
        assert_eq!(velocity_for_move_cooldown(99), 41);
    }
}
