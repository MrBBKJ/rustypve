//! Klaster trzech węzłów: zapasowe adresy i przenoszenie maszyn. Atrapa: na `a` maszyny 100,
//! 101 i 900, na `b` 201, 202 i 205, na `c` 203 i 204.

use pve::PowerAction as A;
use pve::mock::PERMISSIONS;
use serde_json::{Value, json};

use super::*;
use crate::types::{DangerAction as D, MachineRef, SshSettings, SshTarget};

struct Rig {
    nodes: Vec<MockServer>,
    core: Arc<Core>,
    id: String,
    dir: Dir,
    ring: Arc<Ring>,
}

fn rig() -> Rig {
    let nodes = MockServer::cluster(&["a", "b", "c"]).unwrap();
    let (dir, ring) = (Dir::new(), Arc::default());
    let (core, _) = start(&dir.config(), &ring);
    let id = add(&core, &nodes[0], "Biuro");
    wait("maszyny", || machines(&core) == 8);
    let r = Rig {
        nodes,
        core,
        id,
        dir,
        ring,
    };
    wait("zapasowe adresy", || r.peers().len() == 2);
    r
}

fn stored(dir: &Dir) -> Value {
    let text = std::fs::read(dir.config()).unwrap_or_default();
    let config: Value = serde_json::from_slice(&text).unwrap_or_default();
    config["servers"][0]["cluster"].clone()
}

impl Rig {
    fn peers(&self) -> Vec<Value> {
        let found = stored(&self.dir)["nodes"].clone();
        found.as_array().cloned().unwrap_or_default()
    }

    fn status(&self) -> Value {
        let snapshot = to_value(self.core.snapshot().ok().unwrap()).unwrap();
        snapshot["servers"][0].clone()
    }

    fn via(&self, node: Value) -> bool {
        let status = self.status();
        status["via"] == node && status["state"]["kind"] == "online"
    }

    fn target(&self, vmid: u32) -> MachineRef {
        MachineRef {
            server_id: self.id.clone(),
            vmid,
        }
    }

    fn machine(&self, vmid: u32) -> Value {
        let snapshot = to_value(self.core.snapshot().ok().unwrap()).unwrap();
        let list = snapshot["machines"].as_array().unwrap();
        list.iter().find(|m| m["vmid"] == vmid).unwrap().clone()
    }

    fn movable(&self, vmid: u32) {
        wait(&format!("{vmid}: migrate"), || {
            let manage = self.machine(vmid)["manage"].clone();
            manage
                .as_array()
                .is_some_and(|l| l.contains(&json!("migrate")))
        });
    }

    fn requested(&self) -> Vec<usize> {
        self.nodes.iter().map(MockServer::requested).collect()
    }
}

/// Kończy pętle, jak wyjście z aplikacji.
fn stop(core: &Core) {
    lock(&core.state).servers.clear();
    std::thread::sleep(Duration::from_millis(50));
}

fn to(target: &str, running: bool) -> D {
    D::MachineMigrate {
        target: target.into(),
        running,
    }
}

fn message<T>(result: Res<T>) -> String {
    result.err().expect("oczekiwany błąd").message().into()
}

#[test]
fn another_node_takes_over_and_nothing_is_lost() {
    let r = rig();
    // Na zapasowe adresy nic nie idzie, dopóki pierwszy odpowiada.
    assert_eq!(r.requested()[1..], [0, 0]);
    r.nodes[0].hold_tasks(true);
    let upid = r
        .core
        .power(A::Start, vec![r.target(205)], None)
        .ok()
        .unwrap()
        .remove(0)
        .upid
        .unwrap();
    r.movable(201);
    let confirm = r
        .core
        .danger_prepare(to("c", true), r.target(201))
        .ok()
        .unwrap();

    r.nodes[0].set_reachable(false);
    wait("inny węzeł", || r.via(json!("b")));
    assert_eq!(r.requested()[2], 0);
    // Zadanie i potwierdzenie sprzed zmiany dalej obowiązują.
    r.nodes[1].hold_tasks(false);
    wait("koniec zadania", || {
        let snapshot = to_value(r.core.snapshot().ok().unwrap()).unwrap();
        let tasks = snapshot["tasks"].as_array().unwrap();
        tasks
            .iter()
            .any(|t| t["upid"] == upid.as_str() && t["state"]["kind"] == "ok")
    });
    wait("uruchomiona", || r.machine(205)["status"] == "running");
    r.core
        .danger_run(to("c", true), r.target(201), confirm.id)
        .ok()
        .unwrap();
    wait("przeniesiona", || r.machine(201)["node"] == "c");
    // Maszyny padniętego węzła zostają na liście.
    assert_eq!(machines(&r.core), 8);
    assert!(r.machine(101).get("manage").is_none());
    let refused = r.core.danger_prepare(to("b", true), r.target(101));
    assert!(refused.is_err());
    // SSH: własny adres węzła, niezależnie od drogi połączenia.
    for (node, host) in [("a", "127.0.0.1"), ("b", "127.0.0.2"), ("c", "127.0.0.3")] {
        let target = SshTarget::Node {
            server_id: r.id.clone(),
            node: node.into(),
        };
        let profile = to_value(r.core.ssh_profile(target).ok().unwrap()).unwrap();
        assert_eq!(profile["hosts"][0], host);
    }

    // Drugi pada, trzeci przejmuje; po powrocie pierwszego i stracie trzeciego znów pierwszy.
    r.nodes[1].set_reachable(false);
    wait("trzeci węzeł", || r.via(json!("c")));
    r.nodes[0].set_reachable(true);
    r.nodes[2].set_reachable(false);
    wait("adres serwera", || r.via(Value::Null));
}

#[test]
fn restart_with_the_first_node_down() {
    let r = rig();
    r.nodes[0].set_reachable(false);
    stop(&r.core);
    let (core, _) = start(&r.dir.config(), &r.ring);
    wait("online", || is(&core, &r.id, "online"));
    assert_eq!(machines(&core), 8);
    let file = std::fs::read_to_string(r.dir.config()).unwrap();
    assert!(!file.contains(TOKEN) && !file.contains("00000000-0000-0000-0000-000000000000"));
}

#[test]
fn a_node_with_another_certificate_gets_no_request() {
    let r = rig();
    r.nodes[0].set_reachable(false);
    wait("inny węzeł", || r.via(json!("b")));
    let before = r.requested()[2];
    // Odcisk `c` nieznany: `b` pada, zanim ktokolwiek go odczyta.
    r.nodes[2].set_reachable(false);
    std::thread::sleep(Duration::from_millis(50));
    r.nodes[1].set_reachable(false);
    wait("offline", || is(&r.core, &r.id, "offline"));
    r.nodes[2].renew_certificate();
    r.nodes[2].set_reachable(true);
    wait("w logu", || {
        r.core
            .app_log()
            .iter()
            .any(|e| e.message.contains("Węzeł c: Certyfikat"))
    });
    assert!(is(&r.core, &r.id, "offline"));
    assert_eq!(r.requested()[2], before);
    // I nie da się go przypiąć adresowi serwera.
    let print = r.nodes[2].fingerprint().to_string();
    assert_eq!(kind(r.core.accept_cert(&r.id, &print)), "invalid");
}

#[test]
fn changed_nodes_in_the_file_get_no_request() {
    for tamper in ["address", "fingerprint", "seal"] {
        let r = rig();
        let (rig_id, token) = (r.id.clone(), TOKEN);
        stop(&r.core);
        let evil = MockServer::start("zly").unwrap();
        let mut config = config::load(&r.dir.config()).unwrap();
        let entry = &mut config.servers[0];
        let (address, print) = (entry.address.parse().unwrap(), entry.fingerprint);
        let cluster = entry.cluster.as_mut().unwrap();
        assert!(secrets::sealed(token, &rig_id, &address, print, cluster));
        match tamper {
            "address" => {
                cluster.nodes[0].address = evil.address().to_string();
                cluster.nodes[0].fingerprint = evil.fingerprint();
            }
            "fingerprint" => cluster.nodes[0].fingerprint = evil.fingerprint(),
            _ => {
                let other = "zly@pve!x=00000000-0000-0000-0000-000000000001";
                cluster.nodes[0].address = evil.address().to_string();
                cluster.nodes[0].fingerprint = evil.fingerprint();
                cluster.seal = secrets::sign(other, &rig_id, &address, print, cluster);
            }
        }
        config::save(&r.dir.config(), &config).unwrap();
        r.nodes[0].set_reachable(false);
        let (core, _) = start(&r.dir.config(), &r.ring);
        wait("offline", || is(&core, &rig_id, "offline"));
        std::thread::sleep(Duration::from_millis(200));
        assert!(is(&core, &rig_id, "offline"));
        assert_eq!(evil.requested(), 0, "{tamper}");
        assert_eq!(r.nodes[1].requested(), 0, "{tamper}");
        // Powrót: lista pobrana od nowa.
        r.nodes[0].set_reachable(true);
        wait("online", || is(&core, &rig_id, "online"));
        let good = r.nodes[1].fingerprint().to_string();
        wait("nowa lista", || {
            stored(&r.dir)["nodes"][0]["fingerprint"] == good.as_str()
        });
    }
}

#[test]
fn changed_certificate_stops_despite_other_nodes() {
    let r = rig();
    r.nodes[0].renew_certificate();
    wait("certyfikat", || is(&r.core, &r.id, "certChanged"));
    assert_eq!(r.requested()[1..], [0, 0]);
    let new = r.nodes[0].fingerprint().to_string();
    r.core.accept_cert(&r.id, &new).ok().unwrap();
    wait("online", || r.via(Value::Null));

    // Zmiana, gdy łączy inny węzeł: stop po jego stracie.
    wait("zapasowe adresy", || r.peers().len() == 2);
    r.nodes[0].set_reachable(false);
    wait("inny węzeł", || r.via(json!("b")));
    r.nodes[0].renew_certificate();
    r.nodes[0].set_reachable(true);
    let before = r.requested()[2];
    r.nodes[1].set_reachable(false);
    wait("certyfikat", || is(&r.core, &r.id, "certChanged"));
    assert_eq!(r.requested()[2], before);
    let new = r.nodes[0].fingerprint().to_string();
    r.core.accept_cert(&r.id, &new).ok().unwrap();
    wait("online", || r.via(Value::Null));
}

#[test]
fn a_change_with_unknown_result_is_sent_once() {
    let r = rig();
    r.nodes[0].drop_after_post(true);
    let result = r
        .core
        .power(A::Start, vec![r.target(205)], None)
        .ok()
        .unwrap();
    assert!(matches!(
        result[0].error,
        Some(CmdError::Unreachable { .. })
    ));
    r.nodes[0].set_reachable(false);
    wait("inny węzeł", || r.via(json!("b")));
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(r.nodes[0].actions(), ["/nodes/b/lxc/205/status/start"]);
}

#[test]
fn migration_modes_and_confirmation() {
    let r = rig();
    for (vmid, target, running, mode, disks, sent) in [
        (
            201,
            "c",
            true,
            "online",
            0,
            json!({"online": "1", "target": "c"}),
        ),
        (
            203,
            "a",
            true,
            "online",
            1,
            json!({"online": "1", "target": "a", "with-local-disks": "1"}),
        ),
        (
            202,
            "a",
            true,
            "restart",
            0,
            json!({"restart": "1", "target": "a"}),
        ),
        (205, "c", false, "offline", 1, json!({"target": "c"})),
    ] {
        r.movable(vmid);
        let action = to(target, running);
        let asked = r.core.danger_prepare(action.clone(), r.target(vmid));
        let asked = to_value(asked.ok().unwrap()).unwrap();
        assert_eq!(asked["migration"], json!({"mode": mode, "disks": disks}));
        let id = asked["id"].as_str().unwrap().to_string();
        // Potwierdzenie na inny węzeł nie działa i zużywa się.
        if vmid == 201 {
            let other = to("a", true);
            let refused = r.core.danger_run(other, r.target(vmid), id.clone());
            assert_eq!(kind(refused), "confirm");
            let refused = r.core.danger_run(action.clone(), r.target(vmid), id);
            assert_eq!(kind(refused), "confirm");
            let again = r.core.danger_prepare(action.clone(), r.target(vmid));
            let id = again.ok().unwrap().id;
            r.core.danger_run(action, r.target(vmid), id).ok().unwrap();
        } else {
            r.core.danger_run(action, r.target(vmid), id).ok().unwrap();
        }
        assert_eq!(json!(r.nodes[0].params().last().unwrap()), sent);
        wait("przeniesiona", || r.machine(vmid)["node"] == target);
    }
    assert_eq!(r.nodes[0].actions().len(), 4);
    let history = r.core.server_history(&r.id).ok().unwrap();
    assert_eq!(history.nodes.len(), 3);
    assert_eq!(history.all.len(), 60);
}

#[test]
fn migration_is_refused_when_it_would_fail() {
    let r = rig();
    r.movable(101);
    let options = |vmid| to_value(r.core.migrate_options(&r.id, vmid).ok().unwrap()).unwrap();
    assert_eq!(
        options(101)["reason"],
        "Urządzenia serwera: hostpci0, usb0, usb10"
    );
    assert_eq!(options(204)["reason"], "Dysk spoza magazynu: mp0");
    r.nodes[0].add_snapshot(203, "przed");
    assert_eq!(options(203)["reason"], "Snapshoty na dysku lokalnym");
    r.nodes[0].set_config(201, "ide2", "local:iso/debian-13.iso,media=cdrom");
    assert_eq!(options(201)["reason"], "Płyta z magazynu lokalnego");
    // Kontener na ZFS przenosi się razem ze snapshotami.
    r.nodes[0].add_snapshot(205, "przed");
    assert_eq!(
        options(205),
        json!({"running": false, "reason": null, "nodes": [
            {"node": "a", "reason": null}, {"node": "c", "reason": null}]})
    );
    let prepare = |vmid, target: &str, running| {
        message(
            r.core
                .danger_prepare(to(target, running), r.target(vmid))
                .map(|_| ()),
        )
    };
    assert_eq!(prepare(204, "a", false), "Dysk spoza magazynu: mp0");
    assert_eq!(prepare(202, "b", true), "Nie ma takiego węzła");
    assert_eq!(prepare(202, "x", true), "Nie ma takiego węzła");
    assert_eq!(prepare(202, "a", false), "Stan maszyny się zmienił");
    assert_eq!(
        message(r.core.migrate_options(&r.id, 900)),
        "Akcja niedostępna"
    );

    // Kontener ruszył po potwierdzeniu: bez restartu, o którym nie było mowy.
    let id = r.core.danger_prepare(to("a", false), r.target(205));
    let id = id.ok().unwrap().id;
    r.nodes[0].set_running(205, true);
    let refused = r.core.danger_run(to("a", false), r.target(205), id);
    assert_eq!(message(refused), "Stan maszyny się zmienił");

    r.nodes[2].set_reachable(false);
    wait("c nie odpowiada", || {
        options(202)["nodes"][1] == json!({"node": "c", "reason": "Nie odpowiada"})
    });
    assert!(r.nodes[0].actions().is_empty());
}

#[test]
fn migration_needs_the_right_and_a_cluster() {
    let r = rig();
    r.movable(201);
    let left: Vec<&str> = PERMISSIONS
        .into_iter()
        .filter(|p| *p != "VM.Migrate")
        .collect();
    r.nodes[0].set_permissions(&left);
    let (dir, ring) = (Dir::new(), Arc::default());
    let (core, _) = start(&dir.config(), &ring);
    let id = add(&core, &r.nodes[0], "Bez prawa");
    let target = |vmid| MachineRef {
        server_id: id.clone(),
        vmid,
    };
    wait("maszyny", || machines(&core) == 8);
    let snapshot = to_value(core.snapshot().ok().unwrap()).unwrap();
    let machine = snapshot["machines"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["vmid"] == 201)
        .unwrap();
    assert_eq!(machine["lack"]["migrate"], json!(["VM.Migrate"]));
    let refused = core.danger_prepare(to("c", true), target(201));
    assert_eq!(kind(refused.map(|_| ())), "forbidden");

    // Jeden węzeł: ani akcji, ani braku.
    let single = MockServer::start("dom").unwrap();
    single.set_permissions(&left);
    let alone = add(&core, &single, "Dom");
    wait("maszyny", || machines(&core) == 11);
    let snapshot = to_value(core.snapshot().ok().unwrap()).unwrap();
    for machine in snapshot["machines"].as_array().unwrap() {
        if machine["serverId"] == alone.as_str() {
            assert!(machine["lack"].get("migrate").is_none());
        }
    }
    assert!(r.nodes[0].actions().is_empty());
}

#[test]
fn ha_only_queues_the_move() {
    let r = rig();
    r.nodes[0].set_ha(201);
    r.movable(201);
    let id = r.core.danger_prepare(to("c", true), r.target(201));
    let upid = r
        .core
        .danger_run(to("c", true), r.target(201), id.ok().unwrap().id)
        .ok()
        .unwrap()
        .unwrap();
    assert!(upid.contains(":hamigrate:"));
    r.movable(201);
    assert_eq!(r.machine(201)["node"], "b");
    r.nodes[0].run_ha();
    wait("przeniesiona", || r.machine(201)["node"] == "c");
}

#[test]
fn migration_is_refused_when_local_disks_change() {
    let r = rig();
    r.movable(201);
    let prepare = || {
        let asked = r.core.danger_prepare(to("c", true), r.target(201));
        asked.ok().unwrap()
    };
    let confirm = prepare();
    assert_eq!(confirm.migration.unwrap().disks, 0);
    r.nodes[0].set_config(201, "scsi1", "local-zfs:vm-201-disk-1,size=1G");
    let refused = r
        .core
        .danger_run(to("c", true), r.target(201), confirm.id.clone());
    assert_eq!(message(refused), "Dyski maszyny się zmieniły");
    let again = r.core.danger_run(to("c", true), r.target(201), confirm.id);
    assert_eq!(kind(again), "confirm");
    assert!(r.nodes[0].actions().is_empty());

    let confirm = prepare();
    assert_eq!(confirm.migration.unwrap().disks, 1);
    r.core
        .danger_run(to("c", true), r.target(201), confirm.id)
        .ok()
        .unwrap();
    assert_eq!(r.nodes[0].actions().len(), 1);
}

#[test]
fn addresses_from_a_replaced_connection_are_dropped() {
    let r = rig();
    let (current, generation) = {
        let state = lock(&r.core.state);
        let server = &state.servers[0];
        (server.client.clone().unwrap(), server.generation)
    };
    let other = current.elsewhere(r.nodes[1].address(), r.nodes[1].fingerprint());
    // `b` podaje siebie jako własny węzeł.
    r.core.learn(&Arc::new(other.unwrap()), &r.id, generation);
    assert_eq!(stored(&r.dir)["home"], "a");
    // Pobranie z obowiązującego połączenia dalej działa.
    lock(&r.core.state).servers[0].cluster = None;
    r.core.learn(&current, &r.id, generation);
    let state = lock(&r.core.state);
    assert_eq!(state.servers[0].cluster.as_ref().unwrap().home, "a");
}

#[test]
fn new_server_address_forgets_hosts_of_the_old_cluster() {
    let r = rig();
    for (node, host) in [("b", "127.0.0.2"), ("c", "typed.invalid")] {
        let target = SshTarget::Node {
            server_id: r.id.clone(),
            node: node.into(),
        };
        let settings = SshSettings {
            host: host.into(),
            port: 22,
            user: "root".into(),
        };
        r.core.ssh_save(target, settings).ok().unwrap();
    }
    let hosts = || {
        let config = config::load(&r.dir.config()).unwrap();
        let state = lock(&r.core.state);
        [&config.servers[0].remote, &state.servers[0].remote]
            .map(|remote| ["node:b", "node:c"].map(|key| remote[key].ssh_host.clone()))
    };
    let typed = Some("typed.invalid".to_owned());
    let change = |mock: &MockServer| {
        let changes = ServerUpdate {
            address: Some(mock.address().to_string()),
            fingerprint: Some(mock.fingerprint().to_string()),
            token: Some(TOKEN.into()),
            ..super::update()
        };
        r.core.update(&r.id, changes).ok().unwrap();
    };
    // Nowy token pod tym samym adresem: hosty zostają.
    change(&r.nodes[0]);
    let kept = [Some("127.0.0.2".to_owned()), typed.clone()];
    assert_eq!(hosts(), [kept.clone(), kept]);
    wait("zapasowe adresy", || r.peers().len() == 2);

    // Inny serwer z węzłem `b`, na tym samym hoście z innym portem.
    let other = MockServer::start("b").unwrap();
    change(&other);
    assert_eq!(hosts(), [[None, typed.clone()], [None, typed]]);
}
