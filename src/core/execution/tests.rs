use std::future::pending;
use std::time::{Duration, Instant};

use crate::core::messages::builtin;
use crate::core::result::RunError;

use super::phase;

#[tokio::test]
async fn a_phase_past_the_deadline_names_the_stage() {
    let messages = builtin();
    let err = phase::<(), RunError>(
        Instant::now(),
        Duration::from_secs(300),
        &messages.run.stage_upload,
        pending(),
    )
    .await
    .unwrap_err();

    assert_eq!(
        err.to_string(),
        "timed out after 300s while uploading files"
    );
}
