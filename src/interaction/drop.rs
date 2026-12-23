use std::f32::consts::TAU;

use crate::{prelude::*, verb::Dropping};

pub(super) fn plugin(app: &mut App) {
    app.add_systems(PhysicsSchedule, drop.in_set(HandleVerbSystem::Drop));
}

/// DetachObject
fn drop(
    mut commands: Commands,
    mut q_actor: Query<(Entity, &mut AvianPickupActorState, &mut Cooldown, &Dropping)>,
    mut q_prop: Query<(&mut LinearVelocity, &mut AngularVelocity)>,
    mut w_drop_event: MessageWriter<PropDropped>,
) {
    for (actor, mut state, mut cooldown, drop) in q_actor.iter_mut() {
        commands.entity(actor).remove::<Dropping>();
        let_go(
            actor,
            drop,
            &mut state,
            &mut cooldown,
            &mut q_prop,
            &mut w_drop_event,
        );
    }
}

/// `actor` holds nothing from here on: `drop`'s prop leaves at the velocity it has, clamped. Its
/// [`Dropping`] is the caller's to take off.
pub(crate) fn let_go(
    actor: Entity,
    drop: &Dropping,
    state: &mut AvianPickupActorState,
    cooldown: &mut Cooldown,
    q_prop: &mut Query<(&mut LinearVelocity, &mut AngularVelocity)>,
    w_drop_event: &mut MessageWriter<PropDropped>,
) {
    let prop = drop.prop;
    *state = AvianPickupActorState::Idle;
    cooldown.drop();
    w_drop_event.write(PropDropped {
        actor,
        prop,
        forced: drop.forced,
    });
    // Safety: the prop is a dynamic rigid body and thus is guaranteed to have a
    // linvel and angvel.
    let Ok((mut velocity, mut angvel)) = q_prop.get_mut(prop) else {
        error!("Prop entity was deleted or in an invalid state. Ignoring.");
        return;
    };
    // HL2 uses 190 inches per second, which is 4.826 meters per second.
    // let's round that to 5 m/s.
    const HL2_NORM_SPEED: f32 = 5.0;
    const MAX_DROP_LINEAR_SPEED: f32 = HL2_NORM_SPEED * 1.5;
    const MAX_DROP_ANGULAR_SPEED: f32 = TAU * 2.0;
    velocity.0 = velocity.clamp_length_max(MAX_DROP_LINEAR_SPEED);
    angvel.0 = angvel.clamp_length_max(MAX_DROP_ANGULAR_SPEED);
}
