//! Testy `manage.rs` na atrapie.

use serde_json::json;

use super::*;
use crate::mock::{MockServer, PERMISSIONS, TOKEN, response};

const NODE: &str = "pve-dom";
use GuestKind::{Lxc, Qemu};

fn start() -> (MockServer, Client) {
    let server = MockServer::start(NODE).unwrap();
    let token = Token::parse(TOKEN.into()).unwrap();
    let client = Client::new(server.address(), server.fingerprint(), token).unwrap();
    (server, client)
}

fn ok(data: serde_json::Value) -> Vec<u8> {
    response("200 OK", "", &json!({ "data": data }).to_string())
}

fn without(server: &MockServer, privileges: &[&str]) {
    let left: Vec<&str> = PERMISSIONS
        .into_iter()
        .filter(|p| !privileges.contains(p))
        .collect();
    server.set_permissions(&left);
}

#[test]
fn snapshots_life() {
    let (server, client) = start();
    let upid = client
        .snapshot_create(NODE, Qemu, 101, "nowy", "a&b=c\ndalej", true)
        .unwrap();
    assert_eq!(client.task(NODE, &upid), Ok(TaskState::Ok));
    let list = client.snapshots(NODE, Qemu, 101).unwrap();
    let names: Vec<_> = list.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, ["nowy", "przed-aktualizacja"]);
    assert_eq!(list[0].description, "a&b=c dalej");
    assert!(list[0].vmstate);
    client.snapshot_rollback(NODE, Qemu, 101, "nowy").unwrap();
    client.snapshot_delete(NODE, Qemu, 101, "nowy").unwrap();
    assert_eq!(client.snapshots(NODE, Qemu, 101).unwrap().len(), 1);
    client
        .snapshot_create(NODE, Lxc, 100, "ct", "", true)
        .unwrap();
    let sent = server.params();
    assert!(!sent.last().unwrap().contains_key("vmstate"));
    assert_eq!(
        server.actions()[..3],
        [
            "/nodes/pve-dom/qemu/101/snapshot",
            "/nodes/pve-dom/qemu/101/snapshot/nowy/rollback",
            "DELETE /nodes/pve-dom/qemu/101/snapshot/nowy",
        ]
    );
}

#[test]
fn backups_and_restore() {
    let (server, client) = start();
    let list = client.backups(NODE, "nas").unwrap();
    assert_eq!(list.len(), 3);
    assert!(list[0].time >= list[1].time);
    assert!(list.iter().any(|b| b.protected));
    client.backup_create(NODE, 100, "local").unwrap();
    let sent = &server.params()[0];
    assert_eq!(sent["remove"], "0");
    assert_eq!(sent["mode"], "snapshot");
    let made = client.backups(NODE, "local").unwrap();
    assert_eq!((made[0].vmid, made[0].kind), (100, Lxc));

    let volid = made[0].volid.clone();
    client
        .restore(NODE, Lxc, 100, &volid, Some("local-zfs"))
        .unwrap();
    let sent = server.params()[1].clone();
    assert_eq!(sent["ostemplate"], volid);
    assert_eq!(sent["storage"], "local-zfs");
    assert_eq!((&*sent["restore"], &*sent["force"]), ("1", "1"));

    assert!(client.backup_delete(NODE, &volid).unwrap().is_some());
    assert!(client.backups(NODE, "local").unwrap().is_empty());
    assert_eq!(
        server.actions()[2],
        format!("DELETE /nodes/pve-dom/storage/local/content/{volid}")
    );
    let raw = server.requests();
    assert!(raw.iter().any(|r| r.contains("/content/local%3Abackup%2F")));

    // Bez prawa lista jest po cichu pusta.
    without(&server, &["VM.Backup", "Datastore.Allocate"]);
    assert_eq!(client.backups(NODE, "nas"), Ok(vec![]));
}

#[test]
fn configuration_and_conflict() {
    let (server, client) = start();
    let before = client.edit_config(NODE, Qemu, 101).unwrap();
    assert!(before.pending.is_empty());
    let changes = ConfigChanges {
        cores: Some(2),
        memory: Some(4096 << 20),
        agent: Some(false),
        nets: vec![NetBridge {
            key: "net0".into(),
            bridge: "vmbr1".into(),
        }],
        cdrom: Some(CdromChange { volid: None }),
        ..ConfigChanges::default()
    };
    let upid = client
        .configure(NODE, Qemu, 101, &before.digest, &changes)
        .unwrap();
    assert!(upid.is_some());
    let sent = &server.params()[0];
    assert_eq!(sent["sockets"], "1");
    assert_eq!(sent["memory"], "4096");
    assert_eq!(sent["agent"], "0");
    assert_eq!(sent["ide2"], "none,media=cdrom");
    assert_eq!(
        sent["net0"],
        "virtio=BC:24:11:00:01:01,bridge=vmbr1,firewall=1"
    );
    let after = client.edit_config(NODE, Qemu, 101).unwrap();
    assert_ne!(after.digest, before.digest);
    assert_eq!(after.config.cores, 2);
    assert!(after.pending.contains(&"memory".into()));

    // Stary `digest`: nic nie wychodzi.
    assert_eq!(
        client.configure(NODE, Qemu, 101, &before.digest, &changes),
        Err(Error::Conflict)
    );
    assert_eq!(
        client.resize(NODE, Qemu, 101, "scsi0", 100 << 30, &before.digest),
        Err(Error::Conflict)
    );
    assert_eq!(server.actions().len(), 1);
    client
        .resize(NODE, Qemu, 101, "scsi0", 100 << 30, &after.digest)
        .unwrap();
    let disks = client.config(NODE, Qemu, 101).unwrap().disks;
    assert!(disks.iter().any(|d| d.size == Some(100 << 30)));

    // Kontener: bez zadania; 0 rdzeni to usunięcie limitu.
    let digest = client.edit_config(NODE, Lxc, 100).unwrap().digest;
    let changes = ConfigChanges {
        cores: Some(0),
        onboot: Some(false),
        ..ConfigChanges::default()
    };
    assert_eq!(
        client.configure(NODE, Lxc, 100, &digest, &changes),
        Ok(None)
    );
    assert_eq!(server.params()[2]["delete"], "cores");
    assert_eq!(client.config(NODE, Lxc, 100).unwrap().cores, 0);
}

#[test]
fn conflict_from_proxmox_itself() {
    let (server, client) = start();
    let changes = ConfigChanges {
        onboot: Some(true),
        ..ConfigChanges::default()
    };
    // Zmiana między odczytem a zapisem: odczyt się zgadza, odmawia dopiero zapis.
    for message in [
        "checksum mismatch (file change by other user?)",
        "checksum missmatch (file change by other user?)",
        "detected modified configuration - file changed by other user? Try again.",
    ] {
        let digest = client.edit_config(NODE, Qemu, 101).unwrap().digest;
        server.set_error("/nodes/pve-dom/qemu/101/resize", Some((500, message)));
        assert_eq!(
            client.resize(NODE, Qemu, 101, "scsi0", 1 << 40, &digest),
            Err(Error::Conflict)
        );
        // `configure` czyta i pisze pod tą samą ścieżką: błąd tylko dla zapisu.
        let path = "/api2/json/nodes/pve-dom/qemu/101/config";
        server.answer_change(path, 500, message);
        assert_eq!(
            client.configure(NODE, Qemu, 101, &digest, &changes),
            Err(Error::Conflict)
        );
    }
}

#[test]
fn protection_and_storage_rights() {
    let (server, client) = start();
    for (on, ok) in [(true, false), (false, true)] {
        let digest = client.edit_config(NODE, Lxc, 100).unwrap().digest;
        let changes = ConfigChanges {
            protection: Some(on),
            ..ConfigChanges::default()
        };
        client.configure(NODE, Lxc, 100, &digest, &changes).unwrap();
        if !ok {
            assert!(client.delete_guest(NODE, Lxc, 100).is_err());
        }
    }
    without(&server, &["SDN.Use", "Datastore.AllocateSpace"]);
    assert_eq!(
        client.clone_guest(NODE, Lxc, 100, 102, "x"),
        Err(Error::Forbidden)
    );
    let digest = client.edit_config(NODE, Qemu, 101).unwrap().digest;
    let net = ConfigChanges {
        nets: vec![NetBridge {
            key: "net0".into(),
            bridge: "vmbr1".into(),
        }],
        ..ConfigChanges::default()
    };
    assert_eq!(
        client.configure(NODE, Qemu, 101, &digest, &net),
        Err(Error::Forbidden)
    );
    // VM: brak prawa do magazynu widać dopiero w zadaniu.
    let upid = client
        .resize(NODE, Qemu, 101, "scsi0", 1 << 40, &digest)
        .unwrap()
        .unwrap();
    assert!(matches!(
        client.task(NODE, &upid),
        Ok(TaskState::Failed { .. })
    ));
    client.delete_guest(NODE, Lxc, 100).unwrap();
}

#[test]
fn drives_tpm_and_balloon() {
    let (server, client) = start();
    let path = "/api2/json/nodes/pve-dom/qemu/101/config";
    let digest = "b".repeat(40);
    server.answer(
        path,
        ok(
            json!({"digest": digest, "balloon": 4096, "tpmstate0": "s:x",
            "ide2": "local-zfs:vm-101-cloudinit,media=cdrom",
            "agent": "enabled=1,fstrim_cloned_disks=1"}),
        ),
    );
    let try_it = |changes| client.configure(NODE, Qemu, 101, &digest, &changes);
    let insert = Some(CdromChange {
        volid: Some("local:iso/x.iso".into()),
    });
    let occupied = ConfigChanges {
        cdrom: insert,
        ..ConfigChanges::default()
    };
    assert_eq!(try_it(occupied), Err(Error::Occupied));
    let tpm = ConfigChanges {
        add_tpm: Some("local-zfs".into()),
        ..ConfigChanges::default()
    };
    assert_eq!(try_it(tpm), Err(Error::BadResponse));
    let net = ConfigChanges {
        nets: vec![NetBridge {
            key: "net7".into(),
            bridge: "vmbr0".into(),
        }],
        ..ConfigChanges::default()
    };
    assert_eq!(try_it(net), Err(Error::BadResponse));
    // Nie ma napędu: nie ma czego wysuwać.
    let eject = ConfigChanges {
        cdrom: Some(CdromChange { volid: None }),
        ..ConfigChanges::default()
    };
    assert_eq!(try_it(eject), Ok(None));
    assert!(server.actions().is_empty());
    // Stała odpowiedź także na POST, stąd `BadResponse` po wysłaniu.
    let smaller = ConfigChanges {
        memory: Some(2048 << 20),
        agent: Some(false),
        ..ConfigChanges::default()
    };
    assert_eq!(try_it(smaller), Err(Error::BadResponse));
    let sent = server.requests().pop().unwrap();
    assert!(sent.contains("balloon=2048"), "{sent}");
    assert!(sent.contains("agent=enabled%3D0%2Cfstrim_cloned_disks%3D1"));
}

#[test]
fn clone_template_delete() {
    let (server, client) = start();
    let newid = client.next_id().unwrap();
    assert_eq!(newid, 102);
    client
        .clone_guest(NODE, Lxc, 100, newid, "dns-kopia")
        .unwrap();
    assert_eq!(server.params()[0]["hostname"], "dns-kopia");
    assert_eq!(server.params()[0]["full"], "1");
    assert_eq!(client.make_template(NODE, Lxc, newid), Ok(None));
    client.delete_guest(NODE, Lxc, newid).unwrap();
    assert_eq!(client.resources().unwrap().guests.len(), 3);
    // Działającej nie da się usunąć.
    assert!(matches!(
        client.delete_guest(NODE, Qemu, 101),
        Err(Error::Http { status: 500, .. })
    ));
    assert_eq!(
        client.isos(NODE, "local").unwrap(),
        ["local:iso/debian-13.iso", "local:iso/virtio-win.iso"]
    );
}

#[test]
fn rights_and_refusals() {
    let (server, client) = start();
    let all = client.machine_rights(101).unwrap();
    assert!(all.snapshot && all.backup && all.cdrom && all.allocate && all.hwtype);
    without(&server, &["VM.Snapshot", "VM.Allocate"]);
    let some = client.machine_rights(101).unwrap();
    assert!(!some.snapshot && some.rollback && !some.allocate);
    assert_eq!(
        client.snapshot_create(NODE, Qemu, 101, "xx", "", false),
        Err(Error::Forbidden)
    );
    assert_eq!(client.delete_guest(NODE, Lxc, 100), Err(Error::Forbidden));
    client
        .snapshot_rollback(NODE, Qemu, 101, "przed-aktualizacja")
        .unwrap();
    server.answer(
        "/api2/json/access/permissions",
        ok(json!({"/vms": {"VM.Backup": 1, "VM.Clone": 0}, "/vms/7": {"VM.Clone": 0}})),
    );
    assert!(client.machine_rights(101).unwrap().backup);
    assert!(!client.machine_rights(101).unwrap().clone);
    let own = client.machine_rights(7).unwrap();
    assert!(own.clone && !own.backup);
}

#[test]
fn changes_are_sent_once() {
    let (server, client) = start();
    let digest = client.edit_config(NODE, Lxc, 100).unwrap().digest;
    server.drop_after_post(true);
    let changes = ConfigChanges {
        onboot: Some(false),
        ..ConfigChanges::default()
    };
    let lost = |e: Result<(), Error>| assert!(matches!(e, Err(Error::Unreachable(_))), "{e:?}");
    lost(client.backup_create(NODE, 101, "nas").map(drop));
    lost(
        client
            .configure(NODE, Lxc, 100, &digest, &changes)
            .map(drop),
    );
    lost(client.delete_guest(NODE, Lxc, 100).map(drop));
    assert_eq!(server.actions().len(), 3);
}

#[test]
fn bad_arguments_send_nothing() {
    let (server, client) = start();
    let bad = Err(Error::BadResponse);
    for name in ["current", "a", "1x", "a b", "a/b", &"a".repeat(41)] {
        assert_eq!(client.snapshot_delete(NODE, Qemu, 101, name), bad, "{name}");
    }
    for volid in [
        "nas",
        "nas:iso/x.iso",
        "nas:backup/a,b",
        "nas:backup/../x",
        "n/s:backup/x",
        "nas:backup/x\n",
    ] {
        assert_eq!(
            client.backup_delete(NODE, volid).map(drop),
            Err(Error::BadResponse)
        );
        assert_eq!(client.restore(NODE, Qemu, 101, volid, None), bad, "{volid}");
    }
    assert_eq!(
        client.backup_create(NODE, 101, "a?x").map(drop),
        Err(Error::BadResponse)
    );
    for name in ["", "-a", "a_b", "a,full=0"] {
        assert_eq!(client.clone_guest(NODE, Qemu, 101, 102, name), bad);
    }
    assert_eq!(client.clone_guest(NODE, Qemu, 101, 101, "ok"), bad);
    let digest = "c".repeat(40);
    assert_eq!(
        client.resize(NODE, Qemu, 101, "net0", 1, &digest).map(drop),
        Err(Error::BadResponse)
    );
    let net = |key: &str, bridge: &str| ConfigChanges {
        nets: vec![NetBridge {
            key: key.into(),
            bridge: bridge.into(),
        }],
        ..ConfigChanges::default()
    };
    for changes in [
        net("net0", "vmbr0,tag=1"),
        net("scsi0", "vmbr0"),
        ConfigChanges {
            cores: Some(0),
            ..ConfigChanges::default()
        },
        ConfigChanges {
            add_tpm: Some("a:1".into()),
            ..ConfigChanges::default()
        },
    ] {
        assert_eq!(
            client
                .configure(NODE, Qemu, 101, &digest, &changes)
                .map(drop),
            Err(Error::BadResponse),
            "{changes:?}"
        );
    }
    for volid in ["local-zfs:cloudinit", "local-zfs:vm-101-disk-1"] {
        let cd = ConfigChanges {
            cdrom: Some(CdromChange {
                volid: Some(volid.into()),
            }),
            ..ConfigChanges::default()
        };
        assert_eq!(
            client.configure(NODE, Qemu, 101, &digest, &cd).map(drop),
            Err(Error::BadResponse),
            "{volid}"
        );
    }
    let agent = ConfigChanges {
        agent: Some(true),
        ..ConfigChanges::default()
    };
    assert_eq!(
        client.configure(NODE, Lxc, 100, &digest, &agent).map(drop),
        Err(Error::BadResponse)
    );
    let none = ConfigChanges::default();
    assert_eq!(client.configure(NODE, Qemu, 101, &digest, &none), Ok(None));
    assert!(server.requests().is_empty());
}
