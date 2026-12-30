//! Test-only explicit setup activation with the existing public storage API.
//! Activation records all mandatory steps once, without bypassing production
//! gates or changing schema fixtures.

use std::path::Path;

use impkeeper_core::clock::FixedClock;
use impkeeper_core::ids::DeterministicRandom;
use impkeeper_orchestrator::Orchestrator;
use impkeeper_storage::{Database, setup::SETUP_STEPS};
use serde_json::json;

/// Records every mandatory setup step and activates the record.
pub fn activate_database(db: &mut Database) {
    if db
        .setup_record()
        .expect("fixture setup record")
        .is_some_and(|record| record.activated_at.is_some())
    {
        return;
    }
    for step in SETUP_STEPS {
        db.complete_setup_step(step, &json!({}), 0)
            .expect("fixture setup step");
    }
    db.activate_setup(0).expect("fixture setup activation");
}

/// Activates the orchestrator database through the existing public API.
pub fn activate_orchestrator(orch: &mut Orchestrator) {
    activate_database(orch.database_mut());
}

/// Migrates a database file and activates its setup record, preserving any
/// existing rows and fixtures.
pub fn activate_db(path: &Path) {
    let clock = FixedClock::new(0);
    let mut random = DeterministicRandom::new(7);
    let mut db =
        Database::open_migrated(path, &clock, &mut random).expect("fixture setup database");
    activate_database(&mut db);
}
