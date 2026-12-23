use crate::prelude::*;
use std::f32::consts::TAU;

pub(super) fn plugin(_app: &mut App) {}

#[derive(Debug, Copy, Clone, Component)]
pub(crate) struct ShadowParams {
    /// Target position of the held prop, in its environment's frame
    pub(crate) target_position: Vec3,
    /// Target rotation of the held prop, in its environment's frame
    pub(crate) target_rotation: Quat,
    pub(crate) max_angular: f32,
    pub(crate) max_speed: f32,
    /// Put the prop at the target this step instead of driving it there
    pub(crate) place: bool,
}

impl Default for ShadowParams {
    fn default() -> Self {
        Self {
            target_position: Vec3::ZERO,
            target_rotation: Quat::IDENTITY,
            // the following two are tuned by hand
            max_angular: TAU * 2.0,
            max_speed: 10.0,
            place: false,
        }
    }
}

/// Cache for accumulating errors when holding an object.
/// When this reaches a critical value, the object will be dropped.
#[derive(Debug, Copy, Clone, Component)]
pub(crate) struct HoldError {
    /// Time until error starts accumulating
    pub(crate) error_time: f32,
    /// The distance between the object and the target position
    pub(crate) error: f32,
    /// The hold began since the last step
    pub(crate) began: bool,
}

impl HoldError {
    pub(crate) fn reset(&mut self) {
        *self = Self::default();
    }
}

impl Default for HoldError {
    fn default() -> Self {
        Self {
            // 1 second until error starts accumulating
            error_time: -1.0,
            error: 0.0,
            began: true,
        }
    }
}
