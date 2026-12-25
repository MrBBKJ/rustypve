use std::net::TcpListener;
use std::time::Instant;

use serde_json::json;

use super::*;
use crate::mock::{MockServer, TOKEN, response};

const VERSION: &str = "/api2/json/version";
const PERMISSIONS: &str = "/api2/json/access/permissions";
const RESOURCES: &str = "/api2/json/cluster/resources";

fn token(text: &str) -> Token {
    Token::parse(text.into()).unwrap()
}

fn client(server: &MockServer) -> Client {
    Client::new(server.address(), server.fingerprint(), token(TOKEN)).unwrap()
}

fn start() -> MockServer {
    MockServer::start("pve-dom").unwrap()
}

fn ok(data: serde_json::Value) -> Vec<u8> {
    response("200 OK", "", &json!({ "data": data }).to_string())
}

#[test]
fn probe_sends_no_http() {
    let server = start();
    assert_eq!(probe(&server.address()), Ok(server.fingerprint()));
    assert!(server.requests().is_empty());
}

#[test]
fn reads_over_one_connection() {
    let server = start();
    let client = client(&server);
    let version = client.version().unwrap();
    assert_eq!(version.version, "9.1.2");
    assert_eq!(client.missing_permissions(&version), Ok(vec![]));
    let found = client.resources().unwrap();
    assert_eq!(found.nodes.len(), 1);
    assert!(found.nodes[0].online);
    let guests: Vec<_> = found
        .guests
        .iter()
        .map(|g| (g.vmid, g.kind, g.status, g.template))
        .collect();
    assert_eq!(
        guests,
        [
            (100, GuestKind::Lxc, GuestStatus::Stopped, false),
            (101, GuestKind::Qemu, GuestStatus::Running, false),
            (900, GuestKind::Qemu, GuestStatus::Stopped, true),
        ]
    );
    assert_eq!(server.accepted(), 1);
    let header = format!("PVEAPIToken={TOKEN}");
    assert!(server.requests().iter().all(|r| r.contains(&header)));

    // Serwer zamknął bezczynne połączenie: następne zapytanie otwiera nowe.
    server.drop_connections();
    std::thread::sleep(Duration::from_millis(100));
    client.version().unwrap();
    assert_eq!(server.accepted(), 2);
}

#[test]
fn a_dropped_request_is_repeated_once() {
    let server = start();
    let client = client(&server);
    server.hang_up_on(1);
    client.version().unwrap();
    assert_eq!(server.requests().len(), 2);
    server.hang_up_on(usize::MAX);
    assert_eq!(
        client.version(),
        Err(Error::Unreachable("połączenie przerwane".into()))
    );
    assert_eq!(server.requests().len(), 4);
}

#[test]
fn renewed_certificate_gets_nothing() {
    let server = start();
    let pinned = server.fingerprint();
    let client = client(&server);
    client.version().unwrap();
    server.renew_certificate();
    let seen = server.fingerprint();
    assert_ne!(seen, pinned);
    for _ in 0..2 {
        assert_eq!(client.version(), Err(Error::CertChanged { pinned, seen }));
    }
    assert_eq!(server.requests().len(), 1);
    // Potem zwykła awaria to nadal awaria, nie zmiana certyfikatu.
    server.set_reachable(false);
    assert!(matches!(client.version(), Err(Error::Unreachable(_))));
    assert_eq!(
        probe_within(&server.address(), Duration::from_secs(2)).ok(),
        None
    );
}

#[test]
fn the_certificate_without_its_key_gets_nothing() {
    let server = start();
    server.use_wrong_key();
    assert!(matches!(
        client(&server).version(),
        Err(Error::Unreachable(_))
    ));
    assert!(server.requests().is_empty());
}

#[test]
fn one_server_down_leaves_the_other() {
    let (home, office) = (start(), MockServer::start("pve-biuro").unwrap());
    assert_ne!(home.fingerprint(), office.fingerprint());
    let (a, b) = (client(&home), client(&office));
    a.resources().unwrap();
    home.set_reachable(false);
    assert!(matches!(a.resources(), Err(Error::Unreachable(_))));
    assert_eq!(b.resources().unwrap().nodes[0].name, "pve-biuro");
    home.set_reachable(true);
    a.resources().unwrap();

    // Przypięty certyfikat jednego nie pasuje do drugiego.
    let crossed = Client::new(office.address(), home.fingerprint(), token(TOKEN)).unwrap();
    assert!(matches!(crossed.version(), Err(Error::CertChanged { .. })));
}

#[test]
fn nothing_listens() {
    let port = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let address: Address = format!("127.0.0.1:{port}").parse().unwrap();
    assert!(matches!(probe(&address), Err(Error::Unreachable(_))));
}

#[test]
fn silent_server_times_out() {
    // Port przyjmuje TCP, ale nikt nie odpowiada.
    let silent = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = silent.local_addr().unwrap().port();
    let address: Address = format!("127.0.0.1:{port}").parse().unwrap();
    let started = Instant::now();
    assert_eq!(
        probe_within(&address, Duration::from_millis(500)),
        Err(Error::Unreachable("przekroczony czas".into()))
    );
    assert!(started.elapsed() < Duration::from_secs(5));
}

#[test]
fn refused_and_broken_answers() {
    let server = start();
    let other = start();
    let wrong = Client::new(
        server.address(),
        server.fingerprint(),
        token("zygzak@pve!test=zly"),
    )
    .unwrap();
    assert_eq!(wrong.version(), Err(Error::Unauthorized));

    let client = client(&server);
    let get = |answer: Vec<u8>| {
        server.answer(VERSION, answer);
        let error = client.version().unwrap_err();
        let secret = TOKEN.split_once('=').unwrap().1;
        assert!(!format!("{error} {error:?}").contains(secret));
        error
    };
    assert_eq!(get(response("403 Forbidden", "", "")), Error::Forbidden);
    assert_eq!(
        get(response(
            "500 x",
            "",
            &json!({"message": "zle\u{202e}\n cos"}).to_string()
        )),
        Error::Http {
            status: 500,
            message: "zle cos".into()
        }
    );
    assert_eq!(
        get(response(
            "500 x",
            "",
            &json!({"message": TOKEN}).to_string()
        )),
        Error::Http {
            status: 500,
            message: String::new()
        }
    );
    let to = format!("Location: https://{}{VERSION}\r\n", other.address());
    assert!(matches!(
        get(response("302 Found", &to, "")),
        Error::Http { status: 302, .. }
    ));
    assert_eq!(other.accepted(), 0);
    assert_eq!(get(response("200 OK", "", "<html>")), Error::BadResponse);
    assert_eq!(get(response("200 OK", "", "{}")), Error::BadResponse);
    let long = format!(r#"{{"data":{{}}}}{}"#, " ".repeat(http::MAX_BODY as usize));
    assert_eq!(get(response("200 OK", "", &long)), Error::BadResponse);
}

#[test]
fn missing_permissions_by_version() {
    let server = start();
    let client = client(&server);
    let missing = |data, version: &str| {
        server.answer(PERMISSIONS, ok(data));
        let version = Version {
            version: version.into(),
        };
        client
            .missing_permissions(&version)
            .unwrap()
            .into_iter()
            // Uprawnienia do zarządzania: osobno niżej.
            .filter(|m| !m.optional || m.privilege == "Sys.Syslog")
            .map(|m| format!("{} {}", m.privilege, m.path))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        missing(json!({}), "9.1.2"),
        [
            "VM.Audit /vms",
            "Sys.Audit /nodes",
            "Datastore.Audit /storage",
            "VM.GuestAgent.Audit /vms",
            "SDN.Audit /sdn/zones/localnetwork",
            "Sys.Syslog /nodes"
        ]
    );
    let root = json!({"/": {"VM.Audit": 1, "Sys.Audit": 1, "Datastore.Audit": 1,
        "VM.Monitor": 1, "SDN.Audit": 1, "Sys.Syslog": 1}});
    assert!(missing(root.clone(), "8.4.1").is_empty());
    assert_eq!(missing(root, "9.0"), ["VM.GuestAgent.Audit /vms"]);
    // Bliższy wpis zastępuje `/`; bez dziedziczenia nie sięga do maszyn.
    let data = json!({
        "/": {"VM.Audit": 1, "Sys.Audit": 1, "Datastore.Audit": 1, "VM.GuestAgent.Audit": 1,
            "SDN.Audit": 1, "Sys.Syslog": 1},
        "/vms": {"VM.GuestAgent.Audit": 1},
        "/nodes": {"Sys.Audit": 0},
    });
    // `/nodes` ma własny wpis bez `Sys.Syslog`.
    assert_eq!(
        missing(data, "9.1"),
        ["VM.Audit /vms", "Sys.Audit /nodes", "Sys.Syslog /nodes"]
    );
    // Nadanie wyżej w drzewie; `SDN.Use` też wystarcza.
    for privilege in ["SDN.Audit", "SDN.Use"] {
        let data = json!({"/sdn": {privilege: 1}});
        assert!(!missing(data, "9.1").iter().any(|m| m.starts_with("SDN")));
    }
}

#[test]
fn hostile_resources() {
    let server = start();
    let client = client(&server);
    let long = "n".repeat(500);
    server.answer(
        RESOURCES,
        ok(json!([
            {"type": "qemu", "vmid": 102, "node": "a/../b", "name": "path"},
            {"type": "qemu", "vmid": 0, "node": "pve"},
            {"type": "node", "node": "..", "status": "online"},
            {"type": "node", "node": "pve", "status": "offline"},
            {"type": "lxc", "vmid": 103, "node": "pve", "status": "unknown"},
            {"type": "qemu", "vmid": 101, "node": "pve", "name": format!("a\u{1b}\u{2066}{long}"),
             "cpu": 7.5, "maxcpu": "4", "mem": 1.5, "lock": "backup"},
            "text",
        ])),
    );
    let found = client.resources().unwrap();
    assert_eq!(found.nodes.len(), 1);
    assert!(!found.nodes[0].online);
    let [first, second] = &found.guests[..] else {
        panic!("{:?}", found.guests);
    };
    assert_eq!(first.name, format!("a{}", &long[..127]));
    assert_eq!((first.cpu, first.cpus, first.mem), (1.0, 4, 1));
    assert_eq!(first.lock.as_deref(), Some("backup"));
    assert_eq!(
        (second.name.as_str(), second.status),
        ("103", GuestStatus::Unknown)
    );
}

fn get_path(path: &str) -> String {
    format!("/api2/json/nodes/pve-dom{path}")
}

#[test]
fn storages_on_the_list() {
    let server = start();
    let found = client(&server).resources().unwrap();
    let names: Vec<_> = found.storages.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, ["local", "local-zfs", "nas"]);
    let zfs = &found.storages[1];
    assert_eq!(zfs.content, ["images", "rootdir"]);
    assert_eq!((zfs.used, zfs.total), (310 << 30, 900 << 30));
    assert!(zfs.active && !zfs.shared && found.storages[2].shared);

    server.answer(
        RESOURCES,
        ok(json!([
            {"type": "storage", "node": "a/b", "storage": "x"},
            {"type": "storage", "node": "pve", "storage": "\u{202e}"},
            {"type": "storage", "node": "pve", "storage": "s\n", "status": "unknown",
             "shared": 1, "content": ",iso, ", "disk": "5"},
            {"type": "storage", "node": "pve", "storage": "s"},
        ])),
    );
    let found = client(&server).resources().unwrap();
    let [only] = &found.storages[..] else {
        panic!("{:?}", found.storages);
    };
    assert_eq!(
        (only.name.as_str(), only.used, only.active),
        ("s", 5, false)
    );
    assert_eq!(only.content, ["iso"]);
}

#[test]
fn all_hardware_without_secrets() {
    let show = |data: serde_json::Value, kind| -> Vec<(String, String)> {
        let found = crate::details::config(&data, kind).unwrap().hardware;
        found.into_iter().map(|h| (h.key, h.value)).collect()
    };
    let vm = json!({
        "name": "x", "tags": "a", "digest": "d", "boot": "order=scsi0", "ipconfig0": "ip=dhcp",
        "cipassword": "TAJNE", "sshkeys": "TAJNE", "args": "TAJNE", "ciuser": "TAJNE",
        "description": "TAJNE", "cicustom": "TAJNE", "hookscript": "TAJNE",
        "vmstate-x": "a", "nowy-password": "TAJNE", "nowe3": "a=1,token=TAJNE",
        "scsi10": "a:d10,size=1G", "scsi2": "a:d2,size=1G",
        "virtio0": "file=rbd:p/o:id=admin:key=TAJNE==:mon=x,size=2G",
        "sata1": "iscsi://ja%TAJNE@host/lun,size=1G", "ide0": "a:vm-1-cloudinit,media=cdrom",
        "ide2": "none,media=cdrom", "efidisk0": "a:d0,pre-enrolled-keys=1", "tpmstate0": "a:d1",
        "unused0": "a:d9", "net1": "e1000=BC:24:11:00:01:02,bridge=vmbr1",
        "usb0": "host=046d:c52b,usb3=1", "usb10": "spice", "usb2": "mapping=pen",
        "hostpci0": "0000:01:00.0,pcie=1", "serial0": "socket", "parallel0": "/dev/parport0",
        "audio0": "device=AC97", "rng0": "source=/dev/urandom", "cores": 4, "memory": "2048",
        "bios": "ovmf", "machine": "q35", "zagniezdzone": {"a": "TAJNE"},
    });
    let found = show(vm, GuestKind::Qemu);
    let keys: Vec<&str> = found.iter().map(|(key, _)| key.as_str()).collect();
    assert_eq!(
        keys,
        [
            "cpu",
            "cores",
            "memory",
            "bios",
            "efidisk0",
            "tpmstate0",
            "machine",
            "vga",
            "scsihw",
            "scsi2",
            "scsi10",
            "virtio0",
            "sata1",
            "ide0",
            "ide2",
            "unused0",
            "net1",
            "usb0",
            "usb2",
            "usb10",
            "hostpci0",
            "serial0",
            "parallel0",
            "audio0",
            "rng0",
            "nowe3",
            "nowy-password"
        ]
    );
    let value = |key: &str| found.iter().find(|h| h.0 == key).unwrap().1.as_str();
    assert_eq!(value("cores"), "4");
    assert_eq!(value("vga"), "");
    assert_eq!(value("usb0"), "host=046d:c52b,usb3=1");
    assert_eq!(value("efidisk0"), "a:d0,pre-enrolled-keys=1");
    assert_eq!(value("virtio0"), "file=•••,size=2G");
    assert_eq!(value("sata1"), "•••,size=1G");
    assert_eq!(value("nowe3"), "a=1,token=•••");
    assert!(!format!("{found:?}").contains("TAJNE"));

    let ct = json!({
        "hostname": "x", "arch": "amd64", "memory": 512, "swap": 0, "rootfs": "a:s,size=8G",
        "mp10": "/a,mp=/b", "mp2": "a:s2,mp=/c", "net0": "name=eth0", "dev0": "/dev/ttyUSB0",
        "lxc": [["lxc.environment", "TAJNE"]], "env": "HASLO=TAJNE", "features": "nesting=1",
    });
    let found = show(ct, GuestKind::Lxc);
    let keys: Vec<&str> = found.iter().map(|(key, _)| key.as_str()).collect();
    assert_eq!(
        keys,
        [
            "memory", "swap", "arch", "rootfs", "mp2", "mp10", "net0", "dev0"
        ]
    );
    assert!(!format!("{found:?}").contains("TAJNE"));
}

#[test]
fn machine_page() {
    let server = start();
    let client = client(&server);
    let vm = client.config("pve-dom", GuestKind::Qemu, 101).unwrap();
    assert_eq!(vm.ostype.as_deref(), Some("win11"));
    assert_eq!((vm.cores, vm.memory), (4, 8 << 30));
    assert!(vm.onboot && vm.agent && vm.tpm && !vm.protection);
    assert_eq!(
        vm.disks,
        [Disk {
            key: "scsi0".into(),
            storage: "local-zfs".into(),
            size: Some(64 << 30)
        }]
    );
    assert_eq!(vm.nets[0].bridge.as_deref(), Some("vmbr0"));
    assert_eq!(vm.nets[0].mac.as_deref(), Some("BC:24:11:00:01:01"));
    assert_eq!(
        vm.cdrom.unwrap().volid.as_deref(),
        Some("local:iso/virtio-win.iso")
    );
    let ct = client.config("pve-dom", GuestKind::Lxc, 100).unwrap();
    assert_eq!((ct.cores, ct.memory, ct.agent), (1, 512 << 20, false));
    assert_eq!(ct.disks[0].key, "rootfs");
    assert_eq!(ct.nets[0].mac.as_deref(), Some("BC:24:11:00:01:00"));
    assert_eq!(ct.cdrom, None);
    let template = client.config("pve-dom", GuestKind::Qemu, 900).unwrap();
    assert_eq!(template.cdrom.unwrap().volid, None);

    let state = client.state("pve-dom", GuestKind::Qemu, 101).unwrap();
    assert_eq!((state.status, state.paused), (GuestStatus::Running, false));
    let history = client.history("pve-dom", GuestKind::Qemu, 101).unwrap();
    assert_eq!(history.len(), 60);
    assert!(history.is_sorted_by_key(|p| p.time) && history[0].cpu.is_some());
    let node = client.node_history("pve-dom").unwrap();
    assert_eq!((node.len(), node[0].maxmem), (60, Some(32 << 30)));
    assert!(node[0].cpu.is_some() && node[0].mem.is_some());
    let off = client.history("pve-dom", GuestKind::Lxc, 100).unwrap();
    assert!(off.iter().all(|p| p.cpu.is_none() && p.mem.is_none()));

    let agent = client.agent("pve-dom", GuestKind::Qemu, 101).unwrap();
    assert_eq!(
        agent,
        Some(GuestAgent {
            os_name: Some("Windows 11 Pro".into()),
            ips: vec!["192.0.2.21".into()]
        })
    );
    assert_eq!(client.agent("pve-dom", GuestKind::Qemu, 900), Ok(None));
    assert_eq!(client.agent("pve-dom", GuestKind::Lxc, 100), Ok(None));
    server.answer(&get_path("/lxc/100/interfaces"), ok(json!(null)));
    assert_eq!(client.agent("pve-dom", GuestKind::Lxc, 100), Ok(None));
    server.answer(
        &get_path("/lxc/100/interfaces"),
        ok(json!([
            {"name": "eth0", "inet": "10.0.0.2/24", "inet6": "fe80::1/64"},
            {"name": "eth1", "ip-addresses": [{"ip-address": "fd00::2"},
                {"ip-address": "10.0.0.2"}, {"ip-address": "zle"}]},
        ])),
    );
    let agent = client
        .agent("pve-dom", GuestKind::Lxc, 100)
        .unwrap()
        .unwrap();
    assert_eq!(agent.ips, ["10.0.0.2", "fd00::2"]);

    assert!(matches!(
        client.config("pve-dom", GuestKind::Qemu, 555),
        Err(Error::Http { status: 500, .. })
    ));
}

#[test]
fn network_and_tasks() {
    let server = start();
    let client = client(&server);
    let bridges = client.bridges("pve-dom").unwrap();
    assert_eq!(bridges.len(), 2);
    assert_eq!(bridges[0].address.as_deref(), Some("192.0.2.5/24"));
    assert_eq!(bridges[0].ports.as_deref(), Some("eno1"));
    assert!(bridges[0].active && !bridges[1].active && bridges[1].ports.is_none());

    let tasks = client.tasks("pve-dom").unwrap();
    let kinds: Vec<_> = tasks.iter().map(|t| t.kind.as_str()).collect();
    assert_eq!(kinds, ["vzdump", "qmstart", "vzstart", "vzdump"]);
    assert_eq!((&tasks[0].state, tasks[0].end), (&TaskState::Running, None));
    assert_eq!(tasks[1].state, TaskState::Ok);
    assert!(matches!(tasks[2].state, TaskState::Failed { .. }));
    assert!(matches!(tasks[3].state, TaskState::Warnings { .. }));
    assert_eq!(tasks[3].target, None);

    server.answer(
        &get_path("/tasks?source=all&limit=300"),
        ok(json!([
            {"upid": "a", "type": "qmstop", "starttime": 1},
            {"upid": "b", "type": "qmstop", "starttime": 5, "status": "RUNNING"},
            {"upid": "b", "type": "qmstop", "starttime": 5, "endtime": 6, "status": "OK"},
            {"upid": "c", "type": "termproxy", "starttime": 9},
            {"type": "bez upid"},
        ])),
    );
    let tasks = client.tasks("pve-dom").unwrap();
    let found: Vec<_> = tasks.iter().map(|t| (t.upid.as_str(), &t.state)).collect();
    assert_eq!(found, [("b", &TaskState::Ok), ("a", &TaskState::Running)]);

    // Powtórki, które nie sąsiadują po sortowaniu.
    server.answer(
        &get_path("/tasks?source=all&limit=300"),
        ok(json!([
            {"upid": "a", "type": "qmstop", "starttime": 9},
            {"upid": "b", "type": "qmstop", "starttime": 5},
            {"upid": "a", "type": "qmstop", "starttime": 1, "endtime": 2, "status": "OK"},
        ])),
    );
    let tasks = client.tasks("pve-dom").unwrap();
    let found: Vec<_> = tasks.iter().map(|t| (t.upid.as_str(), &t.state)).collect();
    assert_eq!(found, [("b", &TaskState::Running), ("a", &TaskState::Ok)]);
    // Po złączeniu węzłów.
    let mut both = tasks.clone();
    both.extend(tasks.iter().map(|t| Task {
        node: "drugi".into(),
        state: TaskState::Running,
        ..t.clone()
    }));
    crate::unique_tasks(&mut both);
    assert_eq!(both, tasks);
    server.answer(
        &get_path("/network"),
        ok(json!([{"type": "bridge", "iface": "vmbr0"}, {"type": "bridge", "iface": "vmbr0"}])),
    );
    assert_eq!(client.bridges("pve-dom").unwrap().len(), 1);
}

#[test]
fn bad_node_or_number_sends_nothing() {
    let server = start();
    let client = client(&server);
    for node in ["", "..", "a/b", "a?x", "-a", "a b"] {
        assert_eq!(client.bridges(node), Err(Error::BadResponse), "{node}");
        assert_eq!(client.tasks(node), Err(Error::BadResponse));
        assert!(client.config(node, GuestKind::Qemu, 101).is_err());
    }
    assert!(client.state("pve-dom", GuestKind::Qemu, 0).is_err());
    assert!(server.requests().is_empty());
}

#[test]
fn hostile_details() {
    let server = start();
    let client = client(&server);
    let long = "x".repeat(1000);
    let mut config = json!({"ostype": format!("\u{202e}{long}"), "memory": "current=1024",
        "sockets": 100_000, "cores": 100_000, "agent": "enabled=1,fstrim_cloned_disks=1",
        "ide0": "local:vm-1-cloudinit,media=cdrom", "scsi1": "/dev/sda,size=2T",
        "scsi0": "file=a\u{1b}:b,size=zle", "ide1": "cloudinit:iso/debian-cloudinit.iso,media=cdrom",
        "netx": "bridge=a", "net0": 5});
    for i in 1..200 {
        config[format!("net{i}")] = json!(format!("bridge={long},hwaddr=zle"));
    }
    server.answer(&get_path("/qemu/101/config"), ok(config));
    let found = client.config("pve-dom", GuestKind::Qemu, 101).unwrap();
    assert_eq!(found.ostype.unwrap().len(), 32);
    assert_eq!((found.cores, found.memory), (u32::MAX, 1 << 30));
    assert!(found.agent);
    assert_eq!(
        found.cdrom.unwrap().volid.as_deref(),
        Some("cloudinit:iso/debian-cloudinit.iso")
    );
    let disks: Vec<_> = found
        .disks
        .iter()
        .map(|d| (d.storage.as_str(), d.size))
        .collect();
    assert_eq!(disks, [("a", None), ("", Some(2 << 40))]);
    assert_eq!((found.nets.len(), found.nets[1].key.as_str()), (64, "net2"));
    assert_eq!(found.nets[0].bridge.as_ref().unwrap().len(), 32);
    assert_eq!(found.nets[0].mac, None);

    server.answer(
        &get_path("/qemu/101/rrddata?timeframe=hour&cf=AVERAGE"),
        ok(json!([{"time": 120, "cpu": 9}, {"time": 60}, {"cpu": 1}, "x"])),
    );
    let points = client.history("pve-dom", GuestKind::Qemu, 101).unwrap();
    assert_eq!(
        points.iter().map(|p| (p.time, p.cpu)).collect::<Vec<_>>(),
        [(60, None), (120, Some(1.0))]
    );

    for path in [
        "/qemu/101/status/current",
        "/network",
        "/tasks?source=all&limit=300",
    ] {
        server.answer(&get_path(path), ok(json!("tekst")));
    }
    assert_eq!(
        client.state("pve-dom", GuestKind::Qemu, 101),
        Err(Error::BadResponse)
    );
    assert_eq!(client.bridges("pve-dom"), Err(Error::BadResponse));
    assert_eq!(client.tasks("pve-dom"), Err(Error::BadResponse));
}

#[test]
fn mock_permissions_and_errors() {
    let server = start();
    let client = client(&server);
    let version = client.version().unwrap();
    server.set_permissions(&["VM.Audit"]);
    let missing = client.missing_permissions(&version).unwrap();
    assert_eq!(missing.iter().filter(|m| !m.optional).count(), 4);
    // Syslog, 14 od zasilania i zarządzania, 3 od obrazów i Sys.Modify: nie blokują oglądania.
    assert_eq!(missing.iter().filter(|m| m.optional).count(), 20);
    assert_eq!(client.bridges("pve-dom"), Ok(vec![]));
    let found = client.resources().unwrap();
    assert_eq!((found.guests.len(), found.storages.len()), (3, 0));
    assert_eq!(found.nodes[0].maxmem, 0);
    assert_eq!(client.tasks("pve-dom"), Ok(vec![]));
    assert_eq!(
        client.agent("pve-dom", GuestKind::Qemu, 101),
        Err(Error::Forbidden)
    );
    server.set_permissions(&[]);
    assert!(client.resources().unwrap().guests.is_empty());
    assert_eq!(
        client.config("pve-dom", GuestKind::Qemu, 101),
        Err(Error::Forbidden)
    );
    server.set_permissions(&crate::mock::PERMISSIONS);
    assert_eq!(client.missing_permissions(&version), Ok(vec![]));

    server.set_error("/nodes/pve-dom/tasks", Some((595, "brak trasy")));
    assert_eq!(
        client.tasks("pve-dom"),
        Err(Error::Http {
            status: 595,
            message: "brak trasy".into()
        })
    );
    server.set_error("/nodes/pve-dom/tasks", None);
    assert!(!client.tasks("pve-dom").unwrap().is_empty());
    // Sam `get-osinfo` może zawieść.
    server.set_error(
        "/nodes/pve-dom/qemu/101/agent/get-osinfo",
        Some((500, "nieznane polecenie")),
    );
    let agent = client
        .agent("pve-dom", GuestKind::Qemu, 101)
        .unwrap()
        .unwrap();
    assert_eq!((agent.os_name, agent.ips.len()), (None, 1));
}

#[test]
fn actions_change_the_machine() {
    use GuestKind::{Lxc, Qemu};
    use PowerAction::{Reboot, Resume, Shutdown, Start, Stop, Suspend};
    let server = start();
    let client = client(&server);
    let state = || client.state("pve-dom", Qemu, 101).unwrap();
    // Stare połączenie z puli, zamknięte przez serwer, nie psuje akcji.
    client.version().unwrap();
    server.drop_connections();
    std::thread::sleep(Duration::from_millis(100));
    let upid = client.power("pve-dom", Qemu, 101, Suspend).unwrap();
    assert!(state().paused);
    assert_eq!(client.task("pve-dom", &upid), Ok(TaskState::Ok));
    client.power("pve-dom", Qemu, 101, Resume).unwrap();
    assert!(!state().paused);
    client.power("pve-dom", Qemu, 101, Reboot).unwrap();
    client.power("pve-dom", Qemu, 101, Shutdown).unwrap();
    assert_eq!(state().status, GuestStatus::Stopped);
    client.power("pve-dom", Lxc, 100, Start).unwrap();
    let guests = client.resources().unwrap().guests;
    assert_eq!(guests[0].status, GuestStatus::Running);
    assert_eq!(guests[1].status, GuestStatus::Stopped);
    client.power("pve-dom", Lxc, 100, Stop).unwrap();
    assert_eq!(
        server.actions(),
        [
            "qemu/101/status/suspend",
            "qemu/101/status/resume",
            "qemu/101/status/reboot",
            "qemu/101/status/shutdown",
            "lxc/100/status/start",
            "lxc/100/status/stop",
        ]
        .map(|p| format!("/nodes/pve-dom/{p}"))
    );
    assert!(
        server
            .requests()
            .last()
            .unwrap()
            .ends_with("\r\n\r\noverrule-shutdown=1")
    );
    assert_eq!(client.tasks("pve-dom").unwrap().len(), 10);
}

#[test]
fn a_dropped_action_is_not_repeated() {
    let server = start();
    let client = client(&server);
    server.drop_after_post(true);
    assert_eq!(
        client.power("pve-dom", GuestKind::Qemu, 101, PowerAction::Stop),
        Err(Error::Unreachable("połączenie przerwane".into()))
    );
    assert_eq!(server.actions().len(), 1);
    assert_eq!(server.requests().len(), 1);
    assert!(
        client
            .tasks("pve-dom")
            .unwrap()
            .iter()
            .any(|t| t.kind == "qmstop")
    );
}

#[test]
fn long_and_failed_tasks() {
    let server = start();
    let client = client(&server);
    let found = |upid: &str| {
        let tasks = client.tasks("pve-dom").unwrap();
        tasks.into_iter().find(|t| t.upid == upid).unwrap().state
    };
    server.hold_tasks(true);
    server.set_task_result(Some("VM quit/powerdown failed"));
    let upid = client
        .power("pve-dom", GuestKind::Qemu, 101, PowerAction::Shutdown)
        .unwrap();
    assert_eq!(client.task("pve-dom", &upid), Ok(TaskState::Running));
    assert_eq!(found(&upid), TaskState::Running);
    let first = client.task_log("pve-dom", &upid, 0).unwrap();
    assert_eq!((first.lines.len(), first.next), (1, 1));
    let none = client.task_log("pve-dom", &upid, 1).unwrap();
    assert_eq!((none.lines.len(), none.next), (0, 1));

    server.hold_tasks(false);
    let failed = TaskState::Failed {
        message: "VM quit/powerdown failed".into(),
    };
    assert_eq!(client.task("pve-dom", &upid), Ok(failed.clone()));
    assert_eq!(found(&upid), failed);
    let rest = client.task_log("pve-dom", &upid, 1).unwrap();
    assert_eq!(rest.lines, ["TASK ERROR: VM quit/powerdown failed"]);
    assert_eq!(rest.next, 2);
    // Nieudane zadanie nie zmienia stanu.
    let state = client.state("pve-dom", GuestKind::Qemu, 101).unwrap();
    assert_eq!(state.status, GuestStatus::Running);

    // Pusty dziennik jako sztuczna linia Proxmoxa.
    let path = format!("/tasks/{upid}/log?start=0&limit=500");
    server.answer(&get_path(&path), ok(json!([{"n": 1, "t": "no content"}])));
    let empty = client.task_log("pve-dom", &upid, 0).unwrap();
    assert_eq!((empty.lines.len(), empty.next), (0, 0));
    server.answer(
        &get_path(&path),
        ok(json!([{"n": 1, "t": "a\u{1b}\u{202e}"}, {}])),
    );
    let log = client.task_log("pve-dom", &upid, 0).unwrap();
    assert_eq!((log.lines, log.next), (vec!["a".into(), String::new()], 2));
}

#[test]
fn refused_actions_carry_the_reason() {
    let server = start();
    let client = client(&server);
    let start = || client.power("pve-dom", GuestKind::Qemu, 101, PowerAction::Start);
    let path = "/nodes/pve-dom/qemu/101/status/start";
    server.set_error(path, Some((500, "VM is locked (backup)\n")));
    assert_eq!(
        start(),
        Err(Error::Http {
            status: 500,
            message: "VM is locked (backup)".into()
        })
    );
    server.set_error(path, None);
    let body = json!({"message": "Parameter verification failed.\n",
        "errors": {"vmid": "zly\n"}});
    server.answer(
        &format!("/api2/json{path}"),
        response("400 x", "", &body.to_string()),
    );
    assert_eq!(
        start(),
        Err(Error::Http {
            status: 400,
            message: "Parameter verification failed.; vmid: zly".into()
        })
    );
    server.answer(&format!("/api2/json{path}"), ok(json!("UPID:../x")));
    assert_eq!(start(), Err(Error::BadResponse));
    server.set_permissions(&["VM.Audit"]);
    assert_eq!(
        client.power("pve-dom", GuestKind::Qemu, 101, PowerAction::Stop),
        Err(Error::Forbidden)
    );
}

#[test]
fn bad_action_or_task_sends_nothing() {
    let server = start();
    let client = client(&server);
    for action in [PowerAction::Suspend, PowerAction::Resume] {
        assert_eq!(
            client.power("pve-dom", GuestKind::Lxc, 100, action),
            Err(Error::NotImplemented)
        );
    }
    let start = PowerAction::Start;
    assert!(client.power("a/b", GuestKind::Qemu, 101, start).is_err());
    assert!(client.power("pve-dom", GuestKind::Qemu, 0, start).is_err());
    let good = "UPID:pve-dom:0000AB12:00ABCDEF:65000000:qmstart:101:zygzak@pve!test:";
    assert!(details::is_upid(good, "pve-dom"));
    assert!(details::is_upid(&good.replace(":101:", "::"), "pve-dom"));
    for bad in [
        good.replace("pve-dom", "inny"),
        good.replace("101", "../x"),
        good.replace("101", "a?b"),
        good.replace("101", "%2F"),
        good.replace("101", "a b"),
        good.replace("101", "ą"),
        good.replace("0000AB12", "zz"),
        good.trim_end_matches(':').into(),
        "UPID".into(),
    ] {
        assert_eq!(
            client.task("pve-dom", &bad),
            Err(Error::BadResponse),
            "{bad}"
        );
        assert!(client.task_log("pve-dom", &bad, 0).is_err());
    }
    assert!(server.requests().is_empty());
}

#[test]
fn power_rights_follow_the_nearest_entry() {
    let server = start();
    let client = client(&server);
    let allowed = |data| {
        server.answer(PERMISSIONS, ok(data));
        let rights = client.power_rights().unwrap();
        [101, 102].map(|vmid| rights.allows(vmid))
    };
    let power = "VM.PowerMgmt";
    assert_eq!(allowed(json!({})), [false, false]);
    assert_eq!(allowed(json!({"/": {power: 1}})), [true, true]);
    assert_eq!(allowed(json!({"/": {power: 0}})), [false, false]);
    assert_eq!(
        allowed(json!({"/": {power: 1}, "/vms": {}})),
        [false, false]
    );
    assert_eq!(allowed(json!({"/vms/101": {power: 0}})), [true, false]);
    assert_eq!(
        allowed(json!({"/vms": {power: 1}, "/vms/101": {"VM.Audit": 1}})),
        [false, true]
    );
    assert!(!PowerRights::default().allows(101));
}

const JOURNAL: &str = "/api2/json/nodes/pve-dom/journal";

#[test]
fn journal_follows_the_cursor() {
    let server = start();
    let client = client(&server);
    let first = client.journal("pve-dom", None).unwrap();
    assert_eq!((first.lines.len(), first.reset), (3, true));
    let cursor = first.cursor.unwrap();
    let same = client.journal("pve-dom", Some(&cursor)).unwrap();
    assert_eq!((same.lines.len(), same.reset), (0, false));
    assert_eq!(same.cursor.as_deref(), Some(cursor.as_str()));
    server.log_line("nowa\tlinia\ndalej\u{1b}\u{202e} \"x\"");
    let next = client.journal("pve-dom", Some(&cursor)).unwrap();
    assert_eq!(next.lines, ["nowa linia dalej \"x\""]);
    assert!(!next.reset);
    assert_ne!(next.cursor.unwrap(), cursor);
    let requests = server.requests();
    assert!(requests[0].starts_with(&format!("GET {JOURNAL}?lastentries=500 ")));
    assert!(requests[1].starts_with(&format!("GET {JOURNAL}?startcursor=s%3D0123")));
    assert!(!requests[1].split(' ').nth(1).unwrap().contains(';'));
}

#[test]
fn journal_needs_the_right_and_valid_input() {
    let server = start();
    let client = client(&server);
    for cursor in ["", "s=1&lastentries=9", "s=1 x", &"a".repeat(300)] {
        assert_eq!(
            client.journal("pve-dom", Some(cursor)),
            Err(Error::BadResponse)
        );
    }
    assert_eq!(client.journal("../x", None), Err(Error::BadResponse));
    assert!(server.requests().is_empty());
    server.set_permissions(&["VM.Audit", "Sys.Audit"]);
    assert_eq!(client.journal("pve-dom", None), Err(Error::Forbidden));
    assert_eq!(
        client.journal("pve-dom", Some("s=1")),
        Err(Error::Forbidden)
    );
    assert_eq!(server.requests().len(), 2);
}

#[test]
fn journal_gives_the_newest_when_it_cannot_continue() {
    let server = start();
    let client = client(&server);
    let cursor = client.journal("pve-dom", None).unwrap().cursor.unwrap();

    // Ponad limit linii.
    for i in 0..1001 {
        server.log_line(&format!("linia {i}"));
    }
    let many = client.journal("pve-dom", Some(&cursor)).unwrap();
    assert_eq!((many.lines.len(), many.reset), (1000, true));
    assert_eq!(many.lines[999], "linia 1000");

    // Ponad limit treści: drugie zapytanie o ostatnie linie.
    let big = "a".repeat(3 << 20);
    for _ in 0..3 {
        server.log_line(&big);
    }
    for i in 0..500 {
        server.log_line(&format!("po {i}"));
    }
    let huge = client.journal("pve-dom", Some(&cursor)).unwrap();
    assert_eq!((huge.lines.len(), huge.reset), (500, true));
    assert_eq!(huge.lines[499], "po 499");

    // Kursor nieznany atrapie, jak po rotacji.
    let gone = client.journal("pve-dom", Some("s=ff")).unwrap();
    assert_eq!((gone.lines.len(), gone.reset), (500, true));

    // Błąd czytnika i kursor, którego już nie ma.
    let query = format!("{JOURNAL}?startcursor=s%3D1");
    for body in [
        r#"{"data":[],"error":"x","success":0}"#,
        r#"{"data":["s=2","obca","s=3"],"success":1}"#,
    ] {
        server.answer(&query, mock::streamed(body.as_bytes()));
        let found = client.journal("pve-dom", Some("s=1")).unwrap();
        assert_eq!((found.lines.len(), found.reset), (500, true));
    }
}

#[test]
fn hostile_journal() {
    let server = start();
    let client = client(&server);
    let query = format!("{JOURNAL}?lastentries=500");
    let answer = |body: &[u8]| {
        server.answer(&query, mock::streamed(body));
        client.journal("pve-dom", None)
    };
    let found = answer(b"{\"data\":[\"s=1\",\"a\xffb\",\"s=2\"],\"success\":1}").unwrap();
    assert_eq!(found.lines, ["a\u{fffd}b"]);
    let empty = answer(br#"{"data":[],"success":1}"#).unwrap();
    assert_eq!((empty.cursor, empty.reset), (None, true));
    for bad in [
        r#"{"data":["s=1"],"success":1}"#,
        r#"{"data":["s=1","x","a b"],"success":1}"#,
        r#"{"data":["linia","x","s=1"],"success":1}"#,
        r#"{"data":["s=1",7,"s=2"],"success":1}"#,
        r#"{"data":[],"success":0}"#,
        "nie json",
    ] {
        assert_eq!(answer(bad.as_bytes()), Err(Error::BadResponse), "{bad}");
    }
}

/// Limity treści liczą bajty po rozpakowaniu: mała odpowiedź gzip nie rozrośnie się w pamięci.
#[test]
fn gzip_limits_count_unpacked_bytes() {
    let server = start();
    let client = client(&server);
    // Poprawna treść dopełniona do `size`; po spakowaniu mieści się w obu limitach.
    let gzip = |status: &str, json: &str, size: u64| {
        let body = format!("{json}{}", " ".repeat(size as usize - json.len()));
        let mut packed = mock::streamed(body.as_bytes());
        assert!(packed.len() < 64 * 1024);
        let line = packed.iter().position(|&b| b == b'\r').unwrap();
        packed.splice(..line, format!("HTTP/1.1 {status}").into_bytes());
        server.answer(VERSION, packed);
        client.version()
    };

    let ok = r#"{"data":{"version":"9.1.2"}}"#;
    assert!(gzip("200 OK", ok, (8 << 20) - 1).is_ok());
    assert_eq!(gzip("200 OK", ok, (8 << 20) + 1), Err(Error::BadResponse));

    // Pod kodem błędu status zostaje, a treść ponad 64 KiB przepada.
    let failed = r#"{"data":null,"message":"boom"}"#;
    for (size, message) in [((64 << 10) - 1, "boom"), ((64 << 10) + 1, "")] {
        assert_eq!(
            gzip("500 x", failed, size),
            Err(Error::Http {
                status: 500,
                message: message.into()
            })
        );
    }
}
