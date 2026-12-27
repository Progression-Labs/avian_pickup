use super::{HoldSystem, prelude::*};
use crate::{
    frame::ActorFrames,
    math::rigid_body_compound_collider,
    prelude::*,
    prop::PrePickupRotation,
    verb::{Holding, SetVerb, Verb},
};

pub(super) fn plugin(app: &mut App) {
    app.add_systems(
        PhysicsSchedule,
        (set_targets, hold_at_once)
            .chain()
            .in_set(HoldSystem::SetTargets),
    );
}

/// Puts a prop that asks for it ([`HoldAtOnce`]) where it is held, at rest.
fn hold_at_once(
    mut q_actor: Query<(&ShadowParams, &Holding, &mut HoldError)>,
    mut q_prop: Query<
        (
            &mut HoldAtOnce,
            &mut Position,
            &mut Rotation,
            &mut LinearVelocity,
            &mut AngularVelocity,
        ),
        With<HoldPose>,
    >,
) {
    for (shadow, holding, mut hold_error) in &mut q_actor {
        let Ok((mut at_once, mut position, mut rotation, mut linear, mut angular)) =
            q_prop.get_mut(holding.0)
        else {
            continue;
        };
        if !at_once.0 {
            continue;
        }
        at_once.0 = false;
        position.0 = shadow.target_position;
        rotation.0 = shadow.target_rotation;
        linear.0 = Vec3::ZERO;
        angular.0 = Vec3::ZERO;
        hold_error.reset();
    }
}

/// A cast that gets no further than this (m) started touching what it hit.
const TOUCHING: f32 = 1.0e-4;

/// CGrabController::UpdateObject
fn set_targets(
    mut commands: Commands,
    spatial_query: SpatialQuery,
    frames: ActorFrames,
    mut q_actor: Query<(
        Entity,
        &AvianPickupActor,
        &HoldError,
        &mut ShadowParams,
        &Holding,
    )>,
    mut q_prop: Query<(
        &Position,
        &Rotation,
        &ComputedCenterOfMass,
        Option<&RigidBodyColliders>,
        Option<&PrePickupRotation>,
        Option<&PreferredPickupRotation>,
        Option<&PreferredPickupDistanceOverride>,
        Option<&PitchRangeOverride>,
        Option<&HoldPose>,
    )>,

    q_collider: Query<(&Position, &Rotation, &Collider, Option<&CollisionLayers>)>,
) {
    let max_error = 0.3048; // 12 inches in the source engine
    for (actor, config, hold_error, mut shadow, holding) in q_actor.iter_mut() {
        let prop = holding.0;
        if hold_error.error > max_error {
            commands
                .entity(actor)
                .queue(SetVerb::new(Verb::Drop { prop, forced: true }));
            continue;
        }
        // The target is in the actor's environment's frame, which is the prop's too: a prop
        // left in another environment (the actor crossed out of its own without it) is let go.
        let Some((environment, actor_transform)) = frames.get(actor) else {
            continue;
        };
        if frames.environment_of(prop) != Some(environment) {
            commands
                .entity(actor)
                .queue(SetVerb::new(Verb::Drop { prop, forced: true }));
            continue;
        }
        let spatial_query = spatial_query.in_environment(environment);

        let Ok((
            prop_position,
            prop_rotation,
            prop_center_of_mass,
            rigid_body_colliders,
            pre_pickup_rotation,
            preferred_rotation,
            preferred_distance,
            clamp_pitch,
            hold_pose,
        )) = q_prop.get_mut(prop)
        else {
            error!("Prop entity was deleted or in an invalid state. Ignoring.");
            continue;
        };
        let prop_transform =
            Transform::from_translation(prop_position.0).with_rotation(prop_rotation.0);
        let pitch_range = clamp_pitch
            .map(|c| &c.0)
            .unwrap_or(&config.hold.pitch_range);
        let (actor_yaw, actor_pitch, actor_roll) = actor_transform.rotation.to_euler(EulerRot::YXZ);
        let actor_to_prop_pitch = actor_pitch.clamp(*pitch_range.start(), *pitch_range.end());
        let clamped_rotation =
            Quat::from_euler(EulerRot::YXZ, actor_yaw, actor_to_prop_pitch, actor_roll);
        let forward = Transform::from_rotation(clamped_rotation).forward();
        // We can't cast a ray wrt an entire rigid body out of the box,
        // so we manually collect all colliders in the hierarchy and
        // construct a compound collider.
        let Some(colliders) = rigid_body_colliders else {
            error!("Held prop does not have rigid body colliders. Ignoring.");
            continue;
        };
        let prop_collider = rigid_body_compound_collider(
            &prop_transform,
            colliders.iter(),
            &q_collider,
            &config.prop_filter,
        );
        let Some(prop_collider) = prop_collider else {
            error!("Held prop does not have a collider in its hierarchy. Ignoring.");
            continue;
        };
        if let Some(HoldPose(pose)) = hold_pose {
            // A pose of the prop's own in the actor's frame: there, unless something stands
            // between the actor and that place. The way out is to the side first and then
            // ahead, so a prop with no room ahead (an actor right up against a wall) is drawn
            // back beside the actor and not into it: into the eye, where the actor is a view.
            let target = actor_transform * *pose;
            shadow.target_rotation = target.rotation;
            let obstacles = obstacles_but(&config.obstacle_filter, colliders.iter());
            let ahead = actor_transform.rotation * Vec3::Z * pose.translation.z;
            let aside = target.translation - ahead - actor_transform.translation;
            // A ray and the prop's extent, not its shape: beside the actor it may well touch
            // the wall ahead, which is no reason to keep it from the side.
            let beside = match Dir3::new_and_length(aside) {
                Ok((toward, length)) => {
                    let bounds = prop_collider.aabb(Vec3::ZERO, target.rotation, 0.0);
                    let far = Vec3::select(toward.cmpgt(Vec3::ZERO), bounds.max, bounds.min);
                    let extent = far.dot(*toward).max(0.0);
                    let hit = spatial_query.cast_ray(
                        actor_transform.translation,
                        toward,
                        length + extent,
                        true,
                        &obstacles,
                    );
                    let free = hit.map_or(length, |hit| (hit.distance - extent).max(0.0));
                    actor_transform.translation + toward.as_vec3() * free
                }
                Err(_) => actor_transform.translation,
            };
            shadow.target_position = match Dir3::new_and_length(ahead) {
                Ok((toward, length)) => {
                    let room = |from: Vec3, length: f32| {
                        let hit = spatial_query.cast_shape(
                            &prop_collider,
                            from,
                            target.rotation,
                            toward,
                            &ShapeCastConfig {
                                max_distance: length,
                                ignore_origin_penetration: true,
                                ..default()
                            },
                            &obstacles,
                        );
                        hit.map_or(length, |hit| hit.distance.min(length))
                    };
                    let mut free = room(beside, length);
                    if free <= TOUCHING {
                        // In what is ahead already, for as far as it reaches ahead of the actor:
                        // held there it is pressed into it. Back out of it, by no more than that
                        // reach, unless there is no room behind either.
                        let bounds = prop_collider.aabb(Vec3::ZERO, target.rotation, 0.0);
                        let far = Vec3::select(toward.cmpgt(Vec3::ZERO), bounds.max, bounds.min);
                        let reach = far.dot(*toward).max(0.0);
                        let on = room(beside - *toward * reach, reach);
                        if on > TOUCHING {
                            free = on - reach;
                        }
                    }
                    beside + toward.as_vec3() * free
                }
                Err(_) => beside,
            };
            continue;
        }
        let prop_radius_wrt_direction =
            collider_get_extent(&prop_collider, prop_transform.rotation, -forward);
        let Some(prop_radius_wrt_direction) = prop_radius_wrt_direction else {
            error!(
                "Failed to get collider extent: Parry failed to find a hit with its AABB. Ignoring prop."
            );
            continue;
        };

        let min_non_penetrating_distance = prop_radius_wrt_direction;
        let min_distance = min_non_penetrating_distance + config.hold.min_distance;
        // The 2013 code now additionally does `min_distance = (min_distance * 2) + 24
        // inches` That seems straight up bizarre, so I refuse to do that.
        let preferred_distance = preferred_distance
            .map(|d| d.0)
            .unwrap_or(config.hold.preferred_distance)
            + min_non_penetrating_distance;
        // The 2013 code does `max_distance = preferred_distance + min_distance`
        // which means that `preferred_distance` is the distance between the prop's
        // edge and the actors's edge. Expect psyche, actually `min_distance` gets
        // deduced again at some point!
        let max_distance = preferred_distance.max(min_distance);
        let Some(actor_space_rotation) = preferred_rotation
            .map(|preferred| preferred.0)
            .or_else(|| pre_pickup_rotation.map(|pre| pre.0))
        else {
            error!("Held prop does not have a preferred or pre-pickup rotation. Ignoring.");
            continue;
        };
        // orient the prop wrt the actor
        // The 2013 code uses the non-clamped code here, resulting in the prop
        // rotating when looking further up than the clamp allows.
        // Looks weird imo, so we use the clamped rotation.
        let clamped_actor_transform = actor_transform.with_rotation(clamped_rotation);
        shadow.target_rotation =
            prop_rotation_from_actor_space(actor_space_rotation, clamped_actor_transform);

        // Without some offset, the target position is pointing to the origin of the prop, which is often at its "feet".
        // This looks really weird when holding, so let's hold it at the center of mass instead.
        // Note that the following calculation is distinct from just `prop_center_of_mass.0`,
        // as that one would be the offset if the prop had no rotation.
        let global_center_of_mass = prop_transform.transform_point(prop_center_of_mass.0);
        let center_of_mass_offset = global_center_of_mass - prop_transform.translation;
        // Adjusting the actor's transform to the center of mass of the prop might
        // seem backwards, but it's mathematically identical to offsetting the result
        // of any calculation by the center of mass offset. This just does it at the "input"
        // instead of the "output" of the calculation.
        let center_of_mass_adjusted_actor_transform =
            actor_transform.translation - center_of_mass_offset;

        let terrain_hit = spatial_query.cast_shape(
            &prop_collider,
            center_of_mass_adjusted_actor_transform,
            // more stable results if we use the prop' actual rotation instead of the target rotation
            prop_transform.rotation,
            forward,
            &ShapeCastConfig {
                max_distance: f32::MAX,
                ignore_origin_penetration: false,
                ..default()
            },
            &obstacles_but(&config.obstacle_filter, colliders.iter()),
        );
        let distance = if let Some(terrain_hit) = terrain_hit {
            let toi = terrain_hit.distance;
            let fraction = toi / max_distance;
            if fraction < 0.5 {
                min_distance.min(toi)
            } else {
                max_distance.min(toi)
            }
        } else {
            max_distance
        };
        // Pretty sure we don't need to go through the CalcClosestPointOnLine song and
        // dance since we already have made sure that the prop has a sensible minimum
        // distance
        shadow.target_position =
            center_of_mass_adjusted_actor_transform + forward.as_vec3() * distance;
    }
}

/// The actor's obstacle filter, less the held prop's own colliders: added to what the filter
/// already leaves out (`with_excluded_entities` replaces the set, which let back in whatever
/// the actor had excluded: its own body, standing right where the hold starts).
fn obstacles_but(
    filter: &SpatialQueryFilter,
    colliders: impl IntoIterator<Item = Entity>,
) -> SpatialQueryFilter {
    let mut filter = filter.clone();
    filter.excluded_entities.extend(colliders);
    filter
}

/// The original code gets the support point of the collider in the direction,
/// but we can only do that for convex shapes in parry. Notably, compound shapes
/// made of convex shapes are not supported.\
/// So, we instead just cast a ray in the direction and get the hit point.
/// Since the original code multiplies the direction by the dot product of
/// the direction and the support point, it looks like the result is the same.
/// That's why we just return the TOI directly.
/// Note that we just use the AABB of the compound collider here, which is
/// not the exact convex hull, but should be close enough.
fn collider_get_extent(collider: &Collider, rotation: Quat, dir: Dir3) -> Option<f32> {
    let aabb = collider.aabb(Vec3::ZERO, Quat::IDENTITY, 0.0);
    let aabb_lengths = aabb.size();
    let aabb_collider = Collider::cuboid(aabb_lengths.x, aabb_lengths.y, aabb_lengths.z);

    const TRANSLATION: Vec3 = Vec3::ZERO;
    const RAY_ORIGIN: Vec3 = Vec3::ZERO;
    // We cast from inside the collider, so we don't care about a max TOI
    const MAX_TOI: f32 = f32::MAX;
    // Needs to be false to not just get the origin back
    const SOLID: bool = false;

    let hit = aabb_collider.cast_ray(
        TRANSLATION,
        rotation,
        RAY_ORIGIN,
        dir.into(),
        MAX_TOI,
        SOLID,
    );
    hit.map(|(toi, _normal)| toi)
}

/// TransformAnglesFromPlayerSpace
fn prop_rotation_from_actor_space(rot: Quat, actor: Transform) -> Quat {
    let actor_matrix = actor.compute_affine();
    let rot_to_actor = Transform::from_rotation(rot).compute_affine();
    let out_affine = actor_matrix * rot_to_actor;
    Quat::from_affine3a(&out_affine)
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn test_collide_get_extent() {
        let collider = Collider::capsule(0.3, 1.2);
        let rot = Quat::from_euler(EulerRot::YXZ, -0.014999974, -0.07314853, 0.);
        let dir = Vec3::new(0.014959301, -0.073083326, -0.9972137)
            .try_into()
            .unwrap();
        let extent = collider_get_extent(&collider, rot, dir).unwrap();
        assert!(extent > 0.0);
        assert!(extent < 0.6);
    }

    #[test]
    #[ignore = "Parry bug"]
    fn test_collider_get_extent_manual() {
        let collider = Collider::capsule(0.3, 1.2);
        let rotation = Quat::from_euler(EulerRot::YXZ, -0.014999974, -0.07314853, 0.);
        let dir = Vec3::new(0.014959301, -0.073083326, -0.9972137);

        const TRANSLATION: Vec3 = Vec3::ZERO;
        const ORIGIN: Vec3 = Vec3::ZERO;
        // We cast from inside the collider, so we don't care about a max TOI
        const MAX_TOI: f32 = f32::MAX;
        // Needs to be false to not just get the origin back
        const SOLID: bool = false;
        let hit = collider.cast_ray(TRANSLATION, rotation, ORIGIN, dir, MAX_TOI, SOLID);
        assert!(hit.is_some());
    }
}
