//! Original constructor/Logic continuation, bounded to the flat Spark controls
//! in `procedural_drawing_oracle/electric_bolt` and the retained save envelope.
// Ares simulates this Spark system itself (hooks 0x62DF05, 0x62FD60), so the
// stock control holds in a stock game only.

use super::{Particle, ParticleSystem};
use crate::rules::particle_system_type::ParticleSystemTypeId;
use crate::rules::particle_type::ParticleTypeId;
use crate::sim::world::Simulation;
use glam::IVec3;
#[test]
fn stored_system_and_child_native_ids_each_affect_authoritative_hash() {
    let mut sim = Simulation::new();
    let id = sim.substrate.allocate_stable_id();
    let mut system = ParticleSystem::test_fixture(id, ParticleSystemTypeId(0), IVec3::ZERO);
    system
        .particles
        .push(Particle::test_fixture(ParticleTypeId(0), IVec3::ZERO));
    sim.substrate.particle_systems.insert(system);
    let original = sim.state_hash();
    sim.substrate
        .particle_systems
        .get_mut(id)
        .unwrap()
        .native_unique_id = 17;
    assert_ne!(sim.state_hash(), original);
    sim.substrate
        .particle_systems
        .get_mut(id)
        .unwrap()
        .native_unique_id = 0;
    assert_eq!(sim.state_hash(), original);
    sim.substrate
        .particle_systems
        .get_mut(id)
        .unwrap()
        .particles[0]
        .native_unique_id = 17;
    assert_ne!(sim.state_hash(), original);
}
