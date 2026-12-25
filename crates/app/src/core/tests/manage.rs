//! Atrapa: 101 działa (VM, TPM), 100 stoi (LXC), 900 to szablon; magazyny kopii
//! `local` i `nas`, kopie na `nas`.

use pve::{ConfigChanges, NetBridge, PowerAction as A};
use serde_json::{Value, json};

use super::*;
use crate::types::{DangerAction as D, DiskResize, MachineRef};

struct Rig {
    mock: MockServer,
    core: Arc<Core>,
    id: String,
    dir: Dir,
    ring: Arc<Ring>,
}

fn rig_with(timing: Timing) -> Rig {
    let mock = MockServer::start("dom").unwrap();
    let dir = Dir::new();
    let ring = Arc::default();
    let (core, _) = start_timed(&dir.config(), &ring, timing);
    let id = add(&core, &mock, "Dom");
    let r = Rig {
        mock,
        core,
        id,
        dir,
        ring,
    };
    r.offers(101, "clone");
    r.offers(100, "delete");
    r
}

fn rig() -> Rig {
    rig_with(TIMING)
}

impl Rig {
    fn target(&self, vmid: u32) -> MachineRef {
        MachineRef {
            server_id: self.id.clone(),
            vmid,
        }
    }

    fn manage(&self, vmid: u32) -> Value {
        machine(&self.core, vmid)["manage"].clone()
    }

    fn offers(&self, vmid: u32, action: &str) {
        wait(&format!("{vmid}: {action}"), || {
            let list = self.manage(vmid);
            list.as_array().is_some_and(|l| l.contains(&json!(action)))
        });
    }

    fn confirm(&self, action: &D, vmid: u32) -> String {
        let answer = self.core.danger_prepare(action.clone(), self.target(vmid));
        answer.ok().unwrap().id
    }

    fn run(&self, action: D, vmid: u32) -> Res<Option<String>> {
        let id = self.confirm(&action, vmid);
        self.core.danger_run(action, self.target(vmid), id)
    }

    fn volid(&self, vmid: u32, protected: bool) -> String {
        let found = self.core.backup_list(self.id.clone()).ok().unwrap();
        let backup = found
            .into_iter()
            .find(|b| b.vmid == vmid && b.protected == protected);
        backup.unwrap().volid
    }

    fn sent(&self) -> Vec<String> {
        self.mock.actions()
    }

    fn digest(&self, vmid: u32) -> String {
        let config = self.core.machine_config(self.id.clone(), vmid);
        config.ok().unwrap().digest
    }

    fn configure(
        &self,
        vmid: u32,
        digest: &str,
        changes: ConfigChanges,
        resize: &[(&str, u64)],
    ) -> Res<Option<String>> {
        let resize = resize
            .iter()
            .map(|&(disk, gib)| DiskResize {
                disk: disk.into(),
                size: gib << 30,
            })
            .collect();
        self.core
            .machine_configure(self.id.clone(), vmid, digest.into(), changes, resize)
    }
}

fn message<T>(result: Res<T>) -> String {
    result.err().expect("oczekiwany błąd").message().into()
}

#[test]
fn manage_follows_state_config_and_rights() {
    let r = rig();
    assert_eq!(
        r.manage(101),
        json!([
            "snapshot", "rollback", "backup", "restore", "cpu", "memory", "disk", "cdrom",
            "network", "options", "clone"
        ])
    );
    assert_eq!(
        r.manage(100),
        json!([
            "snapshot", "rollback", "backup", "restore", "cpu", "memory", "disk", "network",
            "options", "clone", "template", "delete"
        ])
    );
    assert_eq!(r.manage(900), json!(["options", "clone"]));
    // Trwające zadanie: nic.
    r.mock.hold_tasks(true);
    let name = "s1".to_string();
    let targets = vec![r.target(101), r.target(900)];
    let results = r
        .core
        .snap_create(targets, name, String::new(), false)
        .ok()
        .unwrap();
    assert!(results[0].upid.is_some());
    assert_eq!(
        results[1].error.as_ref().unwrap().message(),
        "Akcja niedostępna"
    );
    assert_eq!(r.manage(101), Value::Null);
    assert_eq!(
        kind(
            r.core
                .danger_prepare(D::SnapshotDelete { name: "s1".into() }, r.target(101))
        ),
        "busy"
    );
    r.mock.hold_tasks(false);
    r.offers(101, "clone");

    // Tylko odczyt: nic do zrobienia, nic nie wychodzi.
    let before = r.sent().len();
    r.mock
        .set_permissions(&["VM.Audit", "Sys.Audit", "Datastore.Audit"]);
    let mut changes = update();
    changes.token = Some(TOKEN.into());
    r.core.update(&r.id, changes).ok().unwrap();
    wait("bez praw", || {
        machine(&r.core, 101)["ostype"] == "win11" && r.manage(101) == Value::Null
    });
    assert_eq!(
        kind(r.core.danger_prepare(D::MachineDelete, r.target(100))),
        "forbidden"
    );
    // Proxmox po cichu pomija kopie: to nie jest pusta lista.
    assert_eq!(kind(r.core.backup_list(r.id.clone())), "forbidden");
    assert_eq!(r.sent().len(), before);
}

#[test]
fn confirmations_are_single_use_and_bound() {
    let r = rig();
    let snapshot = D::SnapshotDelete {
        name: "przed-aktualizacja".into(),
    };
    let run = |action: &D, vmid: u32, id: &str| {
        r.core.danger_run(action.clone(), r.target(vmid), id.into())
    };
    let other = D::SnapshotRollback {
        name: "przed-aktualizacja".into(),
    };
    // Inna akcja, inna nazwa, inna maszyna: id przepada.
    for (action, vmid) in [
        (&other, 101),
        (
            &D::SnapshotDelete {
                name: "inny".into(),
            },
            101,
        ),
        (&snapshot, 100),
    ] {
        let id = r.confirm(&snapshot, 101);
        assert_eq!(kind(run(action, vmid, &id)), "confirm");
        assert_eq!(kind(run(&snapshot, 101, &id)), "confirm");
    }
    // Potwierdzenie zasilania i groźne nie pasują do siebie.
    let id = r.confirm(&snapshot, 101);
    let targets = vec![r.target(101)];
    assert_eq!(
        kind(r.core.power(A::Stop, targets.clone(), Some(id.clone()))),
        "confirm"
    );
    assert_eq!(kind(run(&snapshot, 101, &id)), "confirm");
    let power = r.core.confirm_prepare(A::Stop, targets).ok().unwrap().id;
    assert_eq!(kind(run(&snapshot, 101, &power)), "confirm");
    assert!(r.sent().is_empty());

    let id = r.confirm(&snapshot, 101);
    assert!(run(&snapshot, 101, &id).ok().unwrap().is_some());
    assert_eq!(kind(run(&snapshot, 101, &id)), "confirm");
    assert_eq!(r.sent().len(), 1);
}

#[test]
fn restore_checks_everything_before_stopping() {
    let r = rig();
    let foreign = r.volid(100, false);
    let restore = |volid: &str| D::BackupRestore {
        volid: volid.into(),
    };
    assert_eq!(
        message(r.core.danger_prepare(restore(&foreign), r.target(101))),
        "Kopia innej maszyny"
    );
    assert!(r.sent().is_empty());

    let own = r.volid(101, false);
    assert!(r.run(restore(&own), 101).ok().unwrap().is_some());
    assert_eq!(
        r.sent(),
        ["/nodes/dom/qemu/101/status/stop", "/nodes/dom/qemu"]
    );
    r.offers(100, "restore");
    assert!(r.run(restore(&foreign), 100).is_ok());
    assert_eq!(r.sent()[2], "/nodes/dom/lxc");
    assert_eq!(r.mock.params()[2]["storage"], "local-zfs");
}

#[test]
fn a_deadline_during_the_stop_still_restores() {
    let r = rig_with(Timing {
        confirm_ttl: Duration::from_millis(1500),
        ..TIMING
    });
    let action = D::BackupRestore {
        volid: r.volid(101, false),
    };
    r.mock.hold_tasks(true);
    std::thread::scope(|scope| {
        let run = scope.spawn(|| r.run(action, 101));
        wait("stop", || r.sent().len() == 1);
        std::thread::sleep(Duration::from_millis(1800));
        r.mock.hold_tasks(false);
        assert!(run.join().unwrap().is_ok());
    });
    assert_eq!(
        r.sent(),
        ["/nodes/dom/qemu/101/status/stop", "/nodes/dom/qemu"]
    );
}

#[test]
fn a_renamed_machine_gets_nothing() {
    let r = rig();
    let snapshot = D::SnapshotRollback {
        name: "przed-aktualizacja".into(),
    };
    let id = r.confirm(&snapshot, 101);
    let targets = vec![r.target(101)];
    let power = r.core.confirm_prepare(A::Stop, targets.clone());
    let power = power.ok().unwrap().id;
    r.mock.rename_live(101, "inna");
    let result = r.core.danger_run(snapshot.clone(), r.target(101), id);
    assert_eq!(kind(result), "confirm");
    assert_eq!(
        kind(r.core.danger_prepare(snapshot, r.target(101))),
        "confirm"
    );
    r.offers(101, "snapshot");
    let results = r.core.power(A::Stop, targets, Some(power)).ok().unwrap();
    let error = results[0].error.as_ref().unwrap().message();
    assert_eq!(error, "Maszyna się zmieniła, nie wysłano");
    assert!(r.sent().is_empty());
}

#[test]
fn a_rename_during_the_stop_blocks_the_restore() {
    let r = rig();
    let action = D::BackupRestore {
        volid: r.volid(101, false),
    };
    r.mock.hold_tasks(true);
    std::thread::scope(|scope| {
        let run = scope.spawn(|| r.run(action, 101));
        wait("stop", || r.sent().len() == 1);
        r.mock.rename_live(101, "inna");
        r.mock.hold_tasks(false);
        assert!(message(run.join().unwrap()).contains("nie przywrócono"));
    });
    assert_eq!(r.sent(), ["/nodes/dom/qemu/101/status/stop"]);
}

#[test]
fn a_clone_skips_numbers_with_backups() {
    let r = rig();
    r.mock.add_backup(102, "stara");
    r.mock.add_backup(103, "");
    let content = "/nodes/dom/storage/nas/content";
    r.mock
        .set_error(content, Some((500, "storage is not online")));
    let failed = message(r.core.machine_clone(r.id.clone(), 900, "nowa".into()));
    assert!(failed.starts_with("Nie odczytano kopii z nas"), "{failed}");
    assert!(r.sent().is_empty());
    r.mock.set_error(content, None);
    r.offers(900, "clone");
    r.core
        .machine_clone(r.id.clone(), 900, "nowa".into())
        .ok()
        .unwrap();
    assert_eq!(r.mock.params()[0]["newid"], "104");
}

#[test]
fn the_confirmation_shows_the_backup() {
    let r = rig();
    r.mock.add_backup(101, "stara-maszyna");
    let found = r.core.backup_list(r.id.clone()).ok().unwrap();
    let backup = found.into_iter().find(|b| b.notes == "stara-maszyna");
    let volid = backup.unwrap().volid;
    let answer = r
        .core
        .danger_prepare(D::BackupRestore { volid }, r.target(101));
    let shown = answer.ok().unwrap().backup.unwrap();
    assert_eq!(shown.notes, "stara-maszyna");
    assert!(shown.time > 0);
}

#[test]
fn a_missing_right_is_named() {
    let r = rig();
    let without = |names: &[&str]| {
        let left: Vec<&str> = pve::mock::PERMISSIONS
            .into_iter()
            .filter(|p| !names.contains(p))
            .collect();
        r.mock.set_permissions(&left);
        let mut changes = update();
        changes.token = Some(TOKEN.into());
        r.core.update(&r.id, changes).ok().unwrap();
    };
    without(&["VM.Allocate"]);
    wait("bez VM.Allocate", || {
        machine(&r.core, 101)["lack"]["clone"] == json!(["VM.Allocate"])
    });
    assert_eq!(
        message(r.core.machine_clone(r.id.clone(), 101, "nowa".into())),
        "Brak uprawnień: VM.Allocate"
    );
    // `SDN.Use` Proxmox sprawdza przy wysłaniu (bywa nadane na sam mostek).
    without(&["SDN.Use"]);
    r.offers(101, "clone");
    assert_eq!(machine(&r.core, 101)["lack"], Value::Null);
    r.mock.set_error(
        "/nodes/dom/qemu/101/clone",
        Some((403, "Permission check failed")),
    );
    assert_eq!(
        message(r.core.machine_clone(r.id.clone(), 101, "nowa".into())),
        "Brak uprawnień: SDN.Use"
    );
}

#[test]
fn a_broken_post_is_sent_once_and_frees_the_machine() {
    let r = rig();
    r.mock.drop_after_post(true);
    let action = D::SnapshotDelete {
        name: "przed-aktualizacja".into(),
    };
    assert_eq!(kind(r.run(action, 101)), "unreachable");
    assert_eq!(r.sent().len(), 1);
    r.mock.drop_after_post(false);
    r.offers(101, "snapshot");
}

#[test]
fn configure_keeps_the_digest_rule() {
    let r = rig();
    let stale = r.digest(101);
    r.mock.touch_config(101);
    let memory = |gib: u64| ConfigChanges {
        memory: Some(gib << 30),
        ..ConfigChanges::default()
    };
    // Samo powiększenie ze starym `digest`: nic nie wychodzi.
    let none = ConfigChanges::default;
    assert_eq!(
        kind(r.configure(101, &stale, none(), &[("scsi0", 80)])),
        "conflict"
    );
    assert_eq!(kind(r.configure(101, &stale, memory(4), &[])), "conflict");
    r.offers(101, "disk");
    let digest = r.digest(101);
    assert_eq!(
        kind(r.configure(101, &digest, none(), &[("scsi0", 10)])),
        "invalid"
    );
    assert!(r.sent().iter().all(|a| !a.contains("resize")));

    let before = r.sent().len();
    let upid = r.configure(101, &digest, memory(4), &[("scsi0", 80)]);
    assert!(upid.ok().unwrap().unwrap().contains(":resize:"));
    assert_eq!(
        r.sent()[before..],
        [
            "/nodes/dom/qemu/101/config",
            "PUT /nodes/dom/qemu/101/resize"
        ]
    );
    r.offers(101, "disk");
}

#[test]
fn a_failed_disk_says_the_config_is_saved() {
    let r = rig();
    let digest = r.digest(100);
    r.mock.set_task_result(Some("brak miejsca"));
    let changes = ConfigChanges {
        nets: vec![NetBridge {
            key: "net0".into(),
            bridge: "vmbr1".into(),
        }],
        ..ConfigChanges::default()
    };
    let result = r.configure(100, &digest, changes, &[("rootfs", 16)]);
    let error = message(result);
    assert!(
        error.starts_with("Konfiguracja zapisana, dysk rootfs: brak miejsca"),
        "{error}"
    );
}

#[test]
fn a_failed_config_task_saves_nothing() {
    let r = rig();
    let digest = r.digest(101);
    r.mock.set_task_result(Some("odmowa"));
    let changes = ConfigChanges {
        memory: Some(4 << 30),
        ..ConfigChanges::default()
    };
    let error = message(r.configure(101, &digest, changes, &[("scsi0", 80)]));
    assert_eq!(error, "odmowa");
    assert_eq!(r.sent(), ["/nodes/dom/qemu/101/config"]);
}

#[test]
fn backups_storage_choice_and_delete() {
    let r = rig();
    let storage = r.core.backup_storage_get(r.id.clone()).ok().unwrap();
    assert_eq!(
        (storage.selected, storage.available),
        (None, vec!["local".to_string(), "nas".to_string()])
    );
    let results = r.core.backup_create(vec![r.target(101)]).ok().unwrap();
    let error = results[0].error.as_ref().unwrap();
    assert_eq!(error.message(), "Wybierz magazyn kopii");
    assert_eq!(
        kind(r.core.backup_storage_set(r.id.clone(), "local-zfs".into())),
        "invalid"
    );
    r.core
        .backup_storage_set(r.id.clone(), "nas".into())
        .ok()
        .unwrap();
    r.offers(101, "backup");
    let results = r.core.backup_create(vec![r.target(101)]).ok().unwrap();
    assert!(results[0].upid.is_some());
    assert_eq!(r.mock.params()[0]["storage"], "nas");
    assert_eq!(r.mock.params()[0]["notes-template"], "{{guestname}}");
    r.offers(101, "backup");

    let kept = D::BackupDelete {
        volid: r.volid(101, true),
    };
    assert_eq!(kind(r.core.danger_prepare(kept, r.target(101))), "invalid");
    let action = D::BackupDelete {
        volid: r.volid(100, false),
    };
    let upid = r.run(action, 100).ok().unwrap().unwrap();
    assert!(upid.contains(":imgdel:"));
    wait("koniec usuwania", || {
        let tasks = snapshot(&r.core)["tasks"].clone();
        let list = tasks.as_array().unwrap();
        list.iter()
            .any(|t| t["upid"] == upid && t["state"]["kind"] == "ok")
    });

    // Wybór przeżywa restart.
    let (again, _) = start(&r.dir.config(), &r.ring);
    wait("magazyny", || {
        let chosen = again.backup_storage_get(r.id.clone()).ok().unwrap();
        chosen.selected.as_deref() == Some("nas")
    });
}

#[test]
fn clone_tpm_template_and_delete() {
    let r = rig();
    assert_eq!(
        kind(r.core.machine_clone(r.id.clone(), 900, "a b".into())),
        "invalid"
    );
    r.core
        .machine_clone(r.id.clone(), 900, "nowa".into())
        .ok()
        .unwrap();
    wait("klon", || machines(&r.core) == 4);
    let vmid = 102;
    r.offers(vmid, "tpm");
    let changes = ConfigChanges {
        add_tpm: Some("local-zfs".into()),
        ..ConfigChanges::default()
    };
    let digest = r.digest(vmid);
    assert!(r.configure(vmid, &digest, changes, &[]).is_ok());
    wait("TPM", || {
        let list = r.manage(vmid);
        list.as_array().is_some_and(|l| !l.contains(&json!("tpm")))
    });
    r.offers(vmid, "template");
    assert!(r.run(D::MachineTemplate, vmid).is_ok());
    wait("szablon", || machine(&r.core, vmid)["template"] == true);

    // Blokada założona po potwierdzeniu też chroni.
    r.offers(100, "delete");
    let id = r.confirm(&D::MachineDelete, 100);
    let changes = ConfigChanges {
        protection: Some(true),
        ..ConfigChanges::default()
    };
    let digest = r.digest(100);
    r.configure(100, &digest, changes, &[]).ok().unwrap();
    let result = r.core.danger_run(D::MachineDelete, r.target(100), id);
    assert!(result.is_err());
    wait("bez usuwania", || {
        let list = r.manage(100);
        list.as_array()
            .is_some_and(|l| l.contains(&json!("options")) && !l.contains(&json!("delete")))
    });
    assert!(r.sent().iter().all(|a| !a.starts_with("DELETE")));
}
