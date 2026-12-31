//! Agent commands against the real daemon: a lane without an agent is listed as none and refuses a stop.
#![cfg(unix)]

use kyra_desktop_lib::commands::agents::{agent_summary_from, stop_agent};
use kyra_desktop_lib::commands::session::{create_session, CommandError};
use kyra_desktop_lib::daemon::DaemonClient;

mod common;
use common::{sessiond_bin, sleep_spec, Cleanup};

#[test]
fn a_lane_without_an_agent_is_not_listed_and_its_stop_is_a_typed_refusal() {
    let mut cleanup = Cleanup::new();
    let client = DaemonClient::connect_or_spawn(&cleanup.home, &sessiond_bin()).expect("spawn");
    cleanup.pids.extend(client.spawned_pid());
    let info = create_session(&client, sleep_spec(), None).expect("created");
    assert_eq!(agent_summary_from(&client).expect("summary").len(), 0);
    let refused = stop_agent(&client, info.id).expect_err("sleep is no agent");
    match CommandError::from(refused) {
        CommandError::Refused { code, .. } => assert_eq!(code, "no_agent"),
        other => panic!("expected a typed refusal, got {other:?}"),
    }
}
