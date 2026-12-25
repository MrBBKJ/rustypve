//! Testy `cluster.rs` na atrapie klastra.
#![cfg(not(target_os = "macos"))]

use serde_json::json;

use super::*;
use crate::mock::{MockServer, TOKEN, response};
use GuestKind::{Lxc, Qemu};

fn start() -> (Vec<MockServer>, Client) {
    let nodes = MockServer::cluster(&["a", "b", "c"]).unwrap();
    let token = Token::parse(TOKEN.into()).unwrap();
    let client = Client::new(nodes[0].address(), nodes[0].fingerprint(), token).unwrap();
    (nodes, client)
}

fn ok(data: serde_json::Value) -> Vec<u8> {
    response("200 OK", "", &json!({ "data": data }).to_string())
}

#[test]
fn members_and_certificates() {
    let (nodes, client) = start();
    let members = client.members().unwrap();
    let names: Vec<_> = members.iter().map(|m| (m.name.as_str(), m.local)).collect();
    assert_eq!(names, [("a", true), ("b", false), ("c", false)]);
    for (member, node) in members.iter().zip(&nodes) {
        let print = client.node_certificate(&member.name).unwrap();
        assert_eq!(print, node.fingerprint());
        assert_eq!(member.ip.unwrap().to_string(), node.address().host);
    }
    let other = client
        .elsewhere(nodes[1].address(), nodes[1].fingerprint())
        .unwrap();
    assert!(other.members().unwrap()[1].local);
    // Zły odcisk: nic poza TLS.
    let before = nodes[2].requested();
    let wrong = client
        .elsewhere(nodes[2].address(), nodes[1].fingerprint())
        .unwrap();
    assert!(matches!(wrong.members(), Err(Error::CertChanged { .. })));
    assert_eq!(nodes[2].requested(), before);

    nodes[2].set_reachable(false);
    assert!(!client.members().unwrap()[2].online);
    assert!(matches!(
        client.node_certificate("c"),
        Err(Error::Http { status: 595, .. })
    ));

    let single = MockServer::start("dom").unwrap();
    let token = Token::parse(TOKEN.into()).unwrap();
    let client = Client::new(single.address(), single.fingerprint(), token).unwrap();
    assert_eq!(client.members(), Ok(Vec::new()));
}

#[test]
fn hostile_cluster_answers() {
    let (nodes, client) = start();
    let mut entries = vec![json!({"type": "cluster"})];
    for (name, ip) in [
        ("../x", "10.0.0.1"),
        ("d", "zly.example.test"),
        ("e", "0.0.0.0"),
        ("f", "fd00::1"),
    ] {
        entries.push(json!({"type": "node", "name": name, "ip": ip, "online": 1}));
    }
    nodes[0].answer("/api2/json/cluster/status", ok(entries.into()));
    let found = client.members().unwrap();
    let ips: Vec<_> = found.iter().map(|m| (m.name.as_str(), m.ip)).collect();
    assert_eq!(
        ips,
        [
            ("d", None),
            ("e", None),
            ("f", Some("fd00::1".parse().unwrap()))
        ]
    );
    let path = "/api2/json/nodes/b/certificates/info";
    let print = |n: u8| Fingerprint([n; 32]).to_string();
    nodes[0].answer(
        path,
        ok(json!([{"filename": "pve-root-ca.pem", "fingerprint": print(1)}])),
    );
    assert_eq!(client.node_certificate("b"), Err(Error::BadResponse));
    nodes[0].answer(
        path,
        ok(json!([{"filename": "pve-ssl.pem", "fingerprint": print(2)},
            {"filename": "pveproxy-ssl.pem", "fingerprint": print(3)}])),
    );
    assert_eq!(client.node_certificate("b"), Ok(Fingerprint([3; 32])));
    assert_eq!(client.node_certificate("../x"), Err(Error::BadResponse));
}

#[test]
fn migration_facts() {
    let (nodes, client) = start();
    let windows = client.migration("a", Qemu, 101).unwrap();
    assert_eq!(windows.devices, ["hostpci0", "usb0"]);
    assert_eq!(windows.fixed, ["usb10"]);
    assert!(windows.cdrom && windows.paths.is_empty());
    assert!(windows.volumes.iter().all(|v| v.storage == "local-zfs"));
    assert_eq!(client.migration("b", Qemu, 201), Ok(Migration::default()));
    let files = client.migration("c", Lxc, 204).unwrap();
    assert_eq!(files.paths, ["mp0"]);
    assert_eq!(files.volumes.len(), 1);

    // PVE 8: kontener nie ma tego zapytania, reszta z konfiguracji.
    let path = "/nodes/c/lxc/204/migrate";
    nodes[0].set_error(path, Some((501, "Method not implemented")));
    assert_eq!(client.migration("c", Lxc, 204), Ok(files));
    nodes[0].set_error(path, Some((403, "")));
    assert_eq!(client.migration("c", Lxc, 204), Err(Error::Forbidden));

    nodes[0].answer(
        "/api2/json/nodes/b/qemu/201/migrate",
        ok(json!({"running": 1,
            "local_disks": [{"volid": "local:201/vm-201-cloudinit.qcow2", "cdrom": 1},
                {"volid": "local:900/base-900-disk-0.qcow2/201/vm-201-disk-0.qcow2"}],
            "mapped-resource-info": {"hostpci0": {"live-migration": 1}},
            "local_resources": ["hostpci0"],
            "not_allowed_nodes": {"a": {"unavailable_storages": ["x"]},
                "b": {"unavailable-resources": []}, "c": {"nowe": 1}}})),
    );
    let found = client.migration("b", Qemu, 201).unwrap();
    assert!(!found.cdrom && found.devices.is_empty() && found.fixed.is_empty());
    assert!(found.volumes[0].linked && found.volumes[0].qcow2);
    let blocked: Vec<_> = found
        .blocked
        .iter()
        .map(|(n, w)| (&n[..], &w[..]))
        .collect();
    assert_eq!(
        blocked,
        [
            ("a", "Brak magazynu x"),
            ("c", "Niedostępny dla tej maszyny")
        ]
    );
}

#[test]
fn migrate_sends_the_right_flags_once() {
    use MigrateMode::{Offline, Online, Restart};
    let (nodes, client) = start();
    client.migrate("c", Qemu, 203, "a", Online, true).unwrap();
    client.migrate("b", Lxc, 202, "c", Restart, false).unwrap();
    client.migrate("b", Lxc, 205, "a", Offline, false).unwrap();
    let sent: Vec<String> = nodes[0]
        .params()
        .iter()
        .map(|p| p.iter().map(|(k, v)| format!("{k}={v} ")).collect())
        .collect();
    assert_eq!(
        sent,
        [
            "online=1 target=a with-local-disks=1 ",
            "restart=1 target=c ",
            "target=a "
        ]
    );
    assert_eq!(nodes[0].node_of(202).as_deref(), Some("c"));
    assert!(client.state("c", Lxc, 202).is_ok());
    assert!(client.state("b", Lxc, 202).is_err());
    let bad = |target, mode| client.migrate("b", Qemu, 201, target, mode, false);
    assert_eq!(bad("b", Online), Err(Error::BadResponse));
    assert_eq!(bad("../a", Online), Err(Error::BadResponse));
    assert_eq!(bad("a", Restart), Err(Error::NotImplemented));
    assert_eq!(nodes[0].actions().len(), 3);
}
