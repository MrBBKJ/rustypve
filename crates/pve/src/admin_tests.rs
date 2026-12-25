use serde_json::{Value, json};

use crate::mock::{MockServer, PERMISSIONS, TOKEN, response};
use crate::{
    BackupJobChanges, BackupJobInput, BackupMode, Client, Error, JobSelection, NewBridge, Token,
    valid_bridge, valid_job, valid_job_changes,
};

const NODE: &str = "pve";
const NETWORK: &str = "/api2/json/nodes/pve/network";
const BACKUP: &str = "/api2/json/cluster/backup";
const POOL_JOB: &str = "7f0e9c2a-5b1d-4e8f-9a3c-000000000002";
const VMID_JOB: &str = "backup-1a2b3c4d-0001";

fn start() -> (MockServer, Client) {
    let server = MockServer::start(NODE).unwrap();
    let token = Token::parse(TOKEN.into()).unwrap();
    let client = Client::new(server.address(), server.fingerprint(), token).unwrap();
    (server, client)
}

fn without(server: &MockServer, removed: &[&str]) {
    let left: Vec<&str> = PERMISSIONS
        .into_iter()
        .filter(|p| !removed.contains(p))
        .collect();
    server.set_permissions(&left);
}

fn ok(body: &Value) -> Vec<u8> {
    response("200 OK", "", &body.to_string())
}

fn bridge() -> NewBridge {
    NewBridge {
        name: "vmbr7".into(),
        ports: Some("eno2 eno3.10".into()),
        address: Some("10.0.7.1/24".into()),
        vlan_aware: true,
    }
}

fn input() -> BackupJobInput {
    BackupJobInput {
        enabled: false,
        schedule: "mon..fri */2:00".into(),
        selection: JobSelection::All { exclude: vec![900] },
        storage: "nas".into(),
        mode: BackupMode::Snapshot,
        keep_last: Some(5),
    }
}

fn select(selection: JobSelection) -> BackupJobChanges {
    BackupJobChanges {
        selection: Some(selection),
        ..Default::default()
    }
}

#[test]
fn network_cycle() {
    let (server, client) = start();
    assert_eq!(client.network_changes(NODE), Ok(None));
    client.bridge_add(NODE, &bridge()).unwrap();
    let sent = &server.params()[0];
    for (key, value) in [
        ("iface", "vmbr7"),
        ("type", "bridge"),
        ("autostart", "1"),
        ("bridge_ports", "eno2 eno3.10"),
        ("cidr", "10.0.7.1/24"),
        ("bridge_vlan_aware", "1"),
    ] {
        assert_eq!(sent[key], value);
    }
    let listed = |client: &Client| client.bridges(NODE).unwrap().len();
    assert_eq!(listed(&client), 3);
    assert!(client.network_changes(NODE).unwrap().is_some());
    client.network_revert(NODE).unwrap();
    assert_eq!(client.network_changes(NODE), Ok(None));
    assert_eq!(listed(&client), 2);

    client.bridge_add(NODE, &bridge()).unwrap();
    server.set_task_result(Some("ifreload failed"));
    let upid = client.network_apply(NODE).unwrap().unwrap();
    assert!(upid.contains(":srvreload:networking:"));
    assert_eq!(client.network_changes(NODE), Ok(None));
    assert_eq!(listed(&client), 3);
    assert_eq!(
        server.actions()[2..],
        ["/nodes/pve/network", "PUT /nodes/pve/network"]
    );
}

#[test]
fn changes_are_whole() {
    let (server, client) = start();
    let line = "+\ta\r\u{202e}b";
    server.add_network_change(NODE, line);
    server.add_network_change(NODE, "");
    let changes = client.network_changes(NODE).unwrap().unwrap();
    assert!(changes.raw.ends_with(&format!("{line}\n\n")));
    assert_eq!(
        changes.lines[changes.lines.len() - 2..],
        ["+ a\u{FFFD}\u{FFFD}b", ""]
    );

    for diff in ["x".repeat(1001), "x\n".repeat(2001), "x\n".repeat(40_000)] {
        server.answer(NETWORK, ok(&json!({"data": [], "changes": diff})));
        assert_eq!(client.network_changes(NODE), Err(Error::TooLarge));
    }
    server.answer(NETWORK, ok(&json!({"data": [], "changes": ""})));
    assert_eq!(client.network_changes(NODE), Ok(None));
    for bad in [
        json!({"data": [], "changes": 1}),
        json!({"data": [], "changes": null}),
        json!({"data": null}),
    ] {
        server.answer(NETWORK, ok(&bad));
        assert_eq!(client.network_changes(NODE), Err(Error::BadResponse));
    }
}

#[test]
fn bad_arguments_send_nothing() {
    let (server, client) = start();
    let bad_bridge = |change: fn(&mut NewBridge)| {
        let mut bad = bridge();
        change(&mut bad);
        assert!(!valid_bridge(&bad), "{bad:?}");
        assert_eq!(client.bridge_add(NODE, &bad), Err(Error::BadResponse));
    };
    bad_bridge(|b| b.name = "vmbr4095".into());
    bad_bridge(|b| b.name = "vmbr01".into());
    bad_bridge(|b| b.name = "br0".into());
    bad_bridge(|b| b.ports = Some(String::new()));
    bad_bridge(|b| b.ports = Some("eno1 eno1".into()));
    bad_bridge(|b| b.ports = Some("eno1,eno2".into()));
    bad_bridge(|b| b.address = Some("10.0.0.1".into()));
    bad_bridge(|b| b.address = Some("10.0.0.1/7".into()));
    bad_bridge(|b| b.address = Some("fe80::1/64".into()));

    let bad_job = |change: fn(&mut BackupJobInput)| {
        let mut bad = input();
        change(&mut bad);
        assert!(!valid_job(&bad), "{bad:?}");
        assert_eq!(client.job_create(&bad), Err(Error::BadResponse));
    };
    bad_job(|j| j.schedule = " ".into());
    bad_job(|j| j.schedule = "02:00\n".into());
    bad_job(|j| j.storage = "a/b".into());
    bad_job(|j| j.keep_last = Some(0));
    bad_job(|j| j.selection = JobSelection::Vmids { vmids: vec![] });
    bad_job(|j| j.selection = JobSelection::Vmids { vmids: vec![1, 1] });
    bad_job(|j| j.selection = JobSelection::All { exclude: vec![0] });
    bad_job(|j| j.selection = JobSelection::Pool { pool: "a".into() });

    let pool = select(JobSelection::Pool { pool: "a".into() });
    assert!(!valid_job_changes(&pool));
    assert_eq!(client.job_update(VMID_JOB, &pool), Err(Error::BadResponse));
    for id in ["", "..", "a/b", "a?b"] {
        let changes = BackupJobChanges::default();
        assert_eq!(client.job_update(id, &changes), Err(Error::BadResponse));
    }
    assert!(valid_job_changes(&BackupJobChanges::default()));
    client.job_update(VMID_JOB, &Default::default()).unwrap();
    for node in ["..", "a/b"] {
        assert_eq!(client.network_apply(node), Err(Error::BadResponse));
        assert_eq!(client.network_revert(node), Err(Error::BadResponse));
        assert_eq!(client.network_changes(node), Err(Error::BadResponse));
    }
    assert!(server.requests().is_empty());
}

#[test]
fn jobs_read() {
    let (server, client) = start();
    let jobs = client.jobs().unwrap();
    assert_eq!(
        jobs[0].selection,
        Some(JobSelection::Vmids {
            vmids: vec![100, 101]
        })
    );
    assert_eq!(jobs[0].keep_last, Some(3));
    assert!(jobs[0].enabled && jobs[0].next_run.is_some());
    assert_eq!(
        jobs[1].selection,
        Some(JobSelection::Pool {
            pool: "biuro".into()
        })
    );
    assert_eq!(
        jobs[1].retention.as_deref(),
        Some("keep-last=3,keep-daily=7")
    );
    assert_eq!(jobs[1].keep_last, None);
    assert!(!jobs[1].enabled);

    server.answer(
        BACKUP,
        ok(&json!({"data": [
            {"id": "a:1", "all": 1, "exclude": "100;101", "prune-backups": "keep-last=2"},
            {"id": "b", "vmid": "100,x"},
            {"id": "../c"},
        ]})),
    );
    let jobs = client.jobs().unwrap();
    assert_eq!(jobs.len(), 2);
    assert!(jobs[0].enabled);
    assert_eq!(
        jobs[0].selection,
        Some(JobSelection::All {
            exclude: vec![100, 101]
        })
    );
    assert_eq!(jobs[0].keep_last, Some(2));
    assert_eq!(jobs[1].selection, None);
}

#[test]
fn jobs_write() {
    let (server, client) = start();
    client.job_create(&input()).unwrap();
    let sent = &server.params()[0];
    assert_eq!(sent["enabled"], "0");
    assert_eq!(sent["compress"], "zstd");
    let created = client.jobs().unwrap().pop().unwrap();
    assert_eq!(created.selection, Some(input().selection));
    assert_eq!(created.schedule.as_deref(), Some("mon..fri */2:00"));
    assert_eq!((created.keep_last, created.enabled), (Some(5), false));

    let find = |id: &str| client.jobs().unwrap().into_iter().find(|j| j.id == id);
    // Pól spoza zmiany nie rusza.
    let before = find(POOL_JOB).unwrap();
    let enable = BackupJobChanges {
        enabled: Some(true),
        ..Default::default()
    };
    client.job_update(POOL_JOB, &enable).unwrap();
    let sent = server.params().pop().unwrap();
    assert!(sent.len() == 1 && sent["enabled"] == "1", "{sent:?}");
    let after = find(POOL_JOB).unwrap();
    assert!(after.enabled);
    assert_eq!(
        (after.selection, after.retention, after.node),
        (before.selection, before.retention, before.node)
    );

    for selection in [
        JobSelection::All { exclude: vec![100] },
        JobSelection::All { exclude: vec![] },
        JobSelection::Vmids { vmids: vec![101] },
        JobSelection::All { exclude: vec![] },
    ] {
        client
            .job_update(POOL_JOB, &select(selection.clone()))
            .unwrap();
        assert_eq!(find(POOL_JOB).unwrap().selection, Some(selection));
    }
}

#[test]
fn changes_are_sent_once() {
    let (server, client) = start();
    server.drop_after_post(true);
    let lost = |result: Result<(), Error>| {
        assert!(matches!(result, Err(Error::Unreachable(_))), "{result:?}");
    };
    lost(client.bridge_add(NODE, &bridge()));
    lost(client.network_apply(NODE).map(drop));
    lost(client.network_revert(NODE));
    lost(client.job_create(&input()));
    lost(client.job_update(VMID_JOB, &select(JobSelection::All { exclude: vec![] })));
    assert_eq!(server.actions().len(), 5);
}

#[test]
fn rights() {
    let (server, client) = start();
    let version = client.version().unwrap();
    let rights = client.admin_rights().unwrap();
    assert!(rights.network(NODE) && rights.schedule());

    without(&server, &["Sys.Modify"]);
    let rights = client.admin_rights().unwrap();
    assert!(!rights.network(NODE) && !rights.schedule());
    let missing = client.missing_permissions(&version).unwrap();
    assert_eq!(missing.len(), 1);
    assert!(missing[0].optional && missing[0].privilege == "Sys.Modify");
    assert_eq!(client.network_apply(NODE), Err(Error::Forbidden));
    assert_eq!(client.job_create(&input()), Err(Error::Forbidden));

    without(&server, &["Datastore.Allocate"]);
    let enable = BackupJobChanges {
        enabled: Some(true),
        ..Default::default()
    };
    assert_eq!(client.job_update(VMID_JOB, &enable), Err(Error::Forbidden));

    without(&server, &["Sys.Audit"]);
    assert_eq!(client.jobs(), Err(Error::Forbidden));

    // Tylko węzeł; wpis na ścieżce liczy się także z 0.
    let paths = json!({"data": {"/nodes/pve": {"Sys.Modify": 0}}});
    server.answer("/api2/json/access/permissions", ok(&paths));
    let rights = client.admin_rights().unwrap();
    assert!(rights.network(NODE) && !rights.network("inny") && !rights.schedule());
}
