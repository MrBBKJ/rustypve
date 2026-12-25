//! Sieć węzła i harmonogram kopii.

use pve::{BackupJobChanges, BackupJobInput, BackupMode, JobSelection, NewBridge};
use serde_json::{Value, json};

use super::*;
use crate::types::NetworkAction;

const NODE: &str = "dom";

fn rig(timing: Timing) -> (MockServer, Arc<Core>, String, Dir) {
    let mock = MockServer::start(NODE).unwrap();
    let dir = Dir::new();
    let logs = Some(dir.0.join("logs"));
    let (core, _) = start_logged(&dir.config(), &Arc::default(), timing, logs);
    let id = add(&core, &mock, "Dom");
    wait("węzeł", || count(&core, "nodes") > 0);
    (mock, core, id, dir)
}

fn bridge() -> NewBridge {
    NewBridge {
        name: "vmbr7".into(),
        ports: None,
        address: Some("10.7.0.1/24".into()),
        vlan_aware: false,
    }
}

fn prepare(core: &Core, id: &str, action: NetworkAction) -> (String, Value) {
    let shown = core.network_prepare(id, NODE, action).ok().unwrap();
    let shown = to_value(shown).unwrap();
    (shown["id"].as_str().unwrap().into(), shown)
}

fn message<T>(result: Res<T>) -> String {
    let error = result.err().expect("oczekiwany błąd");
    error.message().to_string()
}

#[test]
fn apply_sends_only_the_shown_list_once() {
    let (mock, core, id, dir) = rig(TIMING);
    assert_eq!(
        kind(core.network_prepare(&id, NODE, NetworkAction::Apply)),
        "invalid"
    );
    core.bridge_add(&id, NODE, bridge()).ok().unwrap();
    let (confirm, shown) = prepare(&core, &id, NetworkAction::Apply);
    assert!(shown["changes"].to_string().contains("vmbr7"));
    mock.add_network_change(NODE, "+auto cudzy9");
    let sent = mock.actions().len();
    // Lista się zmieniła; potwierdzenie przepada.
    assert_eq!(kind(core.network_apply(&id, NODE, &confirm)), "confirm");
    assert_eq!(kind(core.network_apply(&id, NODE, &confirm)), "confirm");
    // Na cofnięcie nie działa potwierdzenie zastosowania.
    let (confirm, _) = prepare(&core, &id, NetworkAction::Apply);
    assert_eq!(kind(core.network_revert(&id, NODE, &confirm)), "confirm");
    assert_eq!(mock.actions().len(), sent);

    let (confirm, shown) = prepare(&core, &id, NetworkAction::Apply);
    assert!(shown["changes"].to_string().contains("cudzy9"));
    let upid = core
        .network_apply(&id, NODE, &confirm)
        .ok()
        .unwrap()
        .unwrap();
    assert_eq!(mock.actions().len(), sent + 1);
    assert_eq!(kind(core.network_apply(&id, NODE, &confirm)), "confirm");
    wait("koniec zadania", || {
        let tasks = snapshot(&core)["tasks"].clone();
        let tasks = tasks.as_array().unwrap().clone();
        tasks.iter().any(|t| {
            t["upid"] == upid
                && t["kind"] == "srvreload"
                && t["target"] == "networking"
                && t["state"]["kind"] == "ok"
        })
    });
    let status = core.network_status(&id, NODE).ok().unwrap();
    assert!(status.changes.is_empty() && status.lack.is_empty());
    // Treść zmian to plik `interfaces`: nie do logu.
    let log = std::fs::read_to_string(dir.0.join("logs").join("zygzak.log")).unwrap();
    let memory = to_value(core.app_log()).unwrap().to_string();
    for text in [log, memory] {
        assert!(!text.contains("cudzy9") && !text.contains("10.7.0.1"));
    }
}

#[test]
fn revert_expiry_and_missing_right() {
    let (mock, core, id, _dir) = rig(Timing {
        confirm_ttl: Duration::from_millis(200),
        ..TIMING
    });
    mock.add_network_change(NODE, "+auto cudzy9");
    let (confirm, _) = prepare(&core, &id, NetworkAction::Revert);
    std::thread::sleep(Duration::from_millis(250));
    assert_eq!(kind(core.network_revert(&id, NODE, &confirm)), "confirm");
    let (confirm, _) = prepare(&core, &id, NetworkAction::Revert);
    core.network_revert(&id, NODE, &confirm).ok().unwrap();
    assert!(mock.actions().iter().any(|a| a.starts_with("DELETE ")));

    let without: Vec<&str> = pve::mock::PERMISSIONS
        .into_iter()
        .filter(|p| *p != "Sys.Modify")
        .collect();
    mock.set_permissions(&without);
    let status = core.network_status(&id, NODE).ok().unwrap();
    assert_eq!(status.lack, ["Sys.Modify"]);
    assert_eq!(
        kind(core.network_prepare(&id, NODE, NetworkAction::Apply)),
        "forbidden"
    );
    assert_eq!(kind(core.job_create(&id, job())), "forbidden");
}

fn job() -> BackupJobInput {
    BackupJobInput {
        enabled: true,
        schedule: "03:00".into(),
        selection: JobSelection::Vmids { vmids: vec![100] },
        storage: "local".into(),
        mode: BackupMode::Snapshot,
        keep_last: Some(3),
    }
}

#[test]
fn jobs_are_changed_and_a_refusal_names_the_storage() {
    let (mock, core, id, _dir) = rig(TIMING);
    core.job_create(&id, job()).ok().unwrap();
    let list = to_value(core.job_list(&id).ok().unwrap()).unwrap();
    assert_eq!(list["lack"], json!([]));
    let jobs = list["jobs"].as_array().unwrap();
    let job_id = jobs.last().unwrap()["id"].as_str().unwrap().to_string();
    let off = || BackupJobChanges {
        enabled: Some(false),
        ..Default::default()
    };
    core.job_update(&id, &job_id, off(), Some(3)).ok().unwrap();
    let sent = mock.actions().len();
    for bad in ["nie-ma", "../x"] {
        assert_eq!(kind(core.job_update(&id, bad, off(), None)), "notFound");
    }
    assert_eq!(mock.actions().len(), sent);

    let without: Vec<&str> = pve::mock::PERMISSIONS
        .into_iter()
        .filter(|p| *p != "Datastore.Allocate")
        .collect();
    mock.set_permissions(&without);
    for result in [
        core.job_create(&id, job()),
        core.job_update(&id, &job_id, off(), Some(3)),
    ] {
        assert_eq!(
            message(result),
            "Brak uprawnień: Datastore.Allocate (local)"
        );
    }
}

#[test]
fn a_job_with_other_retention_than_seen_is_not_changed() {
    let (mock, core, id, _dir) = rig(TIMING);
    core.job_create(&id, job()).ok().unwrap();
    let list = to_value(core.job_list(&id).ok().unwrap()).unwrap();
    let job_id = list["jobs"].as_array().unwrap().last().unwrap()["id"].clone();
    let job_id = job_id.as_str().unwrap();
    let complex = "7f0e9c2a-5b1d-4e8f-9a3c-000000000002";
    let change = || BackupJobChanges {
        keep_last: Some(1),
        ..Default::default()
    };
    let sent = mock.actions().len();
    for (job, seen) in [(job_id, Some(7)), (job_id, None), (complex, Some(3))] {
        assert_eq!(kind(core.job_update(&id, job, change(), seen)), "conflict");
    }
    assert_eq!(mock.actions().len(), sent);
    core.job_update(&id, job_id, change(), Some(3))
        .ok()
        .unwrap();
    assert_eq!(mock.actions().len(), sent + 1);
}

#[test]
fn complex_retention_is_not_replaced() {
    let (mock, core, id, _dir) = rig(TIMING);
    let complex = "7f0e9c2a-5b1d-4e8f-9a3c-000000000002";
    let keep = BackupJobChanges {
        keep_last: Some(1),
        ..Default::default()
    };
    let sent = mock.actions().len();
    assert_eq!(kind(core.job_update(&id, complex, keep, None)), "invalid");
    assert_eq!(mock.actions().len(), sent);
    let on = BackupJobChanges {
        enabled: Some(true),
        ..Default::default()
    };
    core.job_update(&id, complex, on, None).ok().unwrap();
    assert!(!mock.params().last().unwrap().contains_key("prune-backups"));
}

#[test]
fn a_dropped_answer_is_unknown_and_nothing_is_repeated() {
    let (mock, core, id, _dir) = rig(TIMING);
    mock.add_network_change(NODE, "+auto cudzy9");
    let (confirm, _) = prepare(&core, &id, NetworkAction::Apply);
    mock.drop_after_post(true);
    let sent = mock.actions().len();
    assert_eq!(kind(core.network_apply(&id, NODE, &confirm)), "unreachable");
    assert_eq!(kind(core.network_apply(&id, NODE, &confirm)), "confirm");
    assert_eq!(kind(core.job_create(&id, job())), "unreachable");
    assert_eq!(mock.actions().len(), sent + 2);
}
