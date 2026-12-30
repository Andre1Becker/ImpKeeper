//! Test-only explicit setup activation with the existing public storage API.
//! Activation records all mandatory steps once, without bypassing production
//! gates or changing schema fixtures.

use impkeeper_storage::{Database, setup::SETUP_STEPS};
use serde_json::json;

/// Records every mandatory setup step and activates the record.
pub fn activate_setup(db: &mut Database) {
    let record = db.setup_record().expect("fixture setup record");
    if record
        .as_ref()
        .is_some_and(|record| record.activated_at.is_some())
    {
        return;
    }
    for step in SETUP_STEPS {
        if record
            .as_ref()
            .is_some_and(|record| record.step(step).is_some())
        {
            continue;
        }
        db.complete_setup_step(step, &json!({}), 0)
            .expect("fixture setup step");
    }
    db.activate_setup(0).expect("fixture setup activation");
}
