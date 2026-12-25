//! Testy `images.rs` na atrapie.

use std::io::Read;
use std::time::{Duration, Instant};

use sha2::{Digest as _, Sha256};

use super::*;
use crate::mock::{MockServer, PERMISSIONS, TOKEN};

const NODE: &str = "pve-dom";
use GuestKind::{Lxc, Qemu};
use ImageKind::{Iso, Vztmpl};

fn client_within(server: &MockServer, timeout: Duration) -> Client {
    let token = Token::parse(TOKEN.into()).unwrap();
    Client::within(server.address(), server.fingerprint(), token, timeout).unwrap()
}

fn start() -> (MockServer, Client) {
    let server = MockServer::start(NODE).unwrap();
    let client = client_within(&server, Duration::from_secs(15));
    (server, client)
}

fn without(server: &MockServer, privileges: &[&str]) {
    let left: Vec<&str> = PERMISSIONS
        .into_iter()
        .filter(|p| !privileges.contains(p))
        .collect();
    server.set_permissions(&left);
}

fn hex(data: &[u8]) -> String {
    Sha256::digest(data)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

#[test]
fn upload_streams_every_byte_once() {
    let (server, client) = start();
    let data: Vec<u8> = (0..5_000_000_u32).map(|i| (i % 251) as u8).collect();
    let size = data.len() as u64;
    let upid = client
        .upload(NODE, "local", Iso, "nowy.iso", size, &mut &data[..])
        .unwrap();
    assert_eq!(client.task(NODE, &upid), Ok(TaskState::Ok));
    assert_eq!(server.actions(), ["/nodes/pve-dom/storage/local/upload"]);
    let sent = &server.params()[0];
    assert_eq!((&*sent["content"], &*sent["filename"]), ("iso", "nowy.iso"));
    assert_eq!(sent["size"], size.to_string());
    assert_eq!(sent["sha256"], hex(&data));
    let images = client.images(NODE, "local", Iso).unwrap();
    assert!(images.iter().any(|i| i.volid == "local:iso/nowy.iso"));
    // Ta sama nazwa: nic nie wychodzi.
    assert_eq!(
        client.upload(NODE, "local", Iso, "nowy.iso", 1, &mut &data[..]),
        Err(Error::Exists)
    );
    assert_eq!(server.actions().len(), 1);
}

#[test]
fn upload_refused_before_sending() {
    let (server, client) = start();
    for (node, storage, kind, name) in [
        (NODE, "local", Iso, "a b.iso"),
        (NODE, "local", Iso, "x\".iso"),
        (NODE, "local", Vztmpl, "x.iso"),
        (NODE, "local/..", Iso, "x.iso"),
        ("a/b", "local", Iso, "x.iso"),
    ] {
        assert_eq!(
            client.upload(node, storage, kind, name, 1, &mut &b"x"[..]),
            Err(Error::BadResponse),
            "{name}"
        );
    }
    without(&server, &["Datastore.AllocateTemplate"]);
    assert_eq!(
        client.upload(NODE, "local", Iso, "x.iso", 1, &mut &b"x"[..]),
        Err(Error::Forbidden)
    );
    assert!(server.actions().is_empty());
}

struct Broken;

impl Read for Broken {
    fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
        Err(std::io::Error::other("przerwane"))
    }
}

#[test]
fn broken_uploads_are_not_repeated() {
    let (server, client) = start();
    let unreachable = |result| matches!(result, Err(Error::Unreachable(_)));
    // Plik krótszy niż zapowiedziany i błąd czytania.
    let short = client.upload(NODE, "local", Iso, "a.iso", 100, &mut &b"abc"[..]);
    assert!(unreachable(short));
    assert!(unreachable(client.upload(
        NODE,
        "local",
        Iso,
        "a.iso",
        100,
        &mut Broken
    )));
    // Zerwanie przez serwer w trakcie.
    server.drop_upload_after(Some(1 << 20));
    let data = vec![7; 8 << 20];
    assert!(unreachable(client.upload(
        NODE,
        "local",
        Iso,
        "a.iso",
        data.len() as u64,
        &mut &data[..]
    )));
    server.drop_upload_after(None);
    let posts = |server: &MockServer| {
        server
            .requests()
            .iter()
            .filter(|r| r.starts_with("POST "))
            .count()
    };
    assert_eq!(posts(&server), 0);
    server.drop_after_post(true);
    assert!(unreachable(client.upload(
        NODE,
        "local",
        Iso,
        "a.iso",
        3,
        &mut &b"abc"[..]
    )));
    assert_eq!(posts(&server), 1);
}

/// Serwer przestaje czytać: zapis ma swój limit, więc wysyłanie się kończy.
#[test]
fn stalled_upload_times_out() {
    let server = MockServer::start(NODE).unwrap();
    // Limit na zapis to czterokrotność.
    let client = client_within(&server, Duration::from_millis(500));
    server.stall_upload_after(1 << 20);
    let data = vec![7; 32 << 20];
    let size = data.len() as u64;
    let started = Instant::now();
    let result = client.upload(NODE, "local", Iso, "a.iso", size, &mut &data[..]);
    assert!(matches!(result, Err(Error::Unreachable(_))), "{result:?}");
    assert!(started.elapsed() < Duration::from_secs(20));
}

#[test]
fn images_on_two_nodes_and_rights() {
    let (server, client) = start();
    server.add_node("pve-dwa");
    let found = client.resources().unwrap();
    assert_eq!((found.nodes.len(), found.storages.len()), (2, 5));
    let names = |node, storage, kind| {
        let list = client.images(node, storage, kind).unwrap();
        list.into_iter().map(|i| i.name).collect::<Vec<_>>()
    };
    assert_eq!(
        names(NODE, "local", Iso),
        ["debian-13.iso", "virtio-win.iso"]
    );
    assert_eq!(names("pve-dwa", "local", Iso), ["debian-13.iso"]);
    assert_eq!(names("pve-dwa", "nas", Iso), names(NODE, "nas", Iso));
    assert_eq!(names(NODE, "nas", Vztmpl).len(), 1);

    let all = ImageRights {
        upload: true,
        network: true,
        remove: true,
    };
    let pairs = [(NODE, "local"), ("pve-dwa", "nas")];
    assert_eq!(client.image_rights(&pairs), Ok(vec![all, all]));
    without(
        &server,
        &["Sys.AccessNetwork", "Sys.Modify", "Datastore.Allocate"],
    );
    let some = ImageRights {
        upload: true,
        ..ImageRights::default()
    };
    assert_eq!(client.image_rights(&pairs), Ok(vec![some, some]));
    assert_eq!(
        client.image_delete(NODE, "local:iso/debian-13.iso"),
        Err(Error::Forbidden)
    );
    server.set_permissions(&PERMISSIONS);
    let upid = client
        .image_delete(NODE, "local:iso/debian-13.iso")
        .unwrap();
    assert!(upid.is_some());
    assert_eq!(names(NODE, "local", Iso), ["virtio-win.iso"]);
    for bad in [
        "local:backup/x",
        "local:iso/../x",
        "local:iso/a,b",
        "local:iso/",
    ] {
        assert_eq!(
            client.image_delete(NODE, bad),
            Err(Error::BadResponse),
            "{bad}"
        );
    }
}

#[test]
fn downloads_and_templates() {
    let (server, client) = start();
    let url = "https://ja:tajne-haslo@example.test/obraz.iso?klucz=sekret";
    let info = client.url_info(NODE, url).unwrap();
    assert_eq!(info.filename.as_deref(), Some("obraz.iso"));
    assert_eq!(info.size, Some(4 << 30));
    let sum = Checksum {
        algorithm: ChecksumAlgorithm::Sha256,
        value: "a".repeat(64),
    };
    client
        .download_url(NODE, "local", url, "obraz.iso", Some(&sum))
        .unwrap();
    let sent = server.params().pop().unwrap();
    assert_eq!(
        (&*sent["url"], &*sent["checksum-algorithm"]),
        (url, "sha256")
    );
    assert_eq!(
        client.download_url(NODE, "local", url, "obraz.iso", None),
        Err(Error::Exists)
    );
    for bad in [
        "ftp://x/a.iso",
        "https://",
        "https://a b/c",
        "file:///etc/passwd",
    ] {
        assert_eq!(client.url_info(NODE, bad), Err(Error::BadResponse), "{bad}");
    }
    // Treść błędu z adresem lub hasłem przepada.
    server.set_error(
        "/nodes/pve-dom/query-url-metadata",
        Some((500, "401 dla tajne-haslo")),
    );
    server.set_error(
        "/nodes/pve-dom/storage/local/download-url",
        Some((500, &format!("nie dla {url}"))),
    );
    let empty = |status| Error::Http {
        status,
        message: String::new(),
    };
    assert_eq!(client.url_info(NODE, url), Err(empty(500)));
    assert_eq!(
        client.download_url(NODE, "local", url, "inny.iso", None),
        Err(empty(500))
    );

    let catalog = client.templates(NODE).unwrap();
    assert_eq!(catalog.len(), 2);
    let template = &catalog[0].template;
    client.template_download(NODE, "local", template).unwrap();
    let list = client.images(NODE, "local", Vztmpl).unwrap();
    assert!(list.iter().any(|i| i.name == *template));
}

fn machine(system: NewSystem) -> NewMachine {
    NewMachine {
        name: "nowa".into(),
        cores: 2,
        memory: 2 << 30,
        disk: (32 << 30) - 1,
        storage: "local-zfs".into(),
        bridge: "vmbr0".into(),
        start: true,
        system,
    }
}

fn windows() -> NewMachine {
    machine(NewSystem::Qemu {
        os: VmOs::Win11,
        iso: Some("local:iso/debian-13.iso".into()),
        tpm: true,
        drivers: Some("local:iso/virtio-win.iso".into()),
    })
}

fn container() -> NewMachine {
    machine(NewSystem::Lxc {
        template: "local:vztmpl/debian-12-standard_12.7-1_amd64.tar.zst".into(),
    })
}

#[test]
fn creating_machines() {
    let (server, client) = start();
    let password = Password::parse("p&ss=1,żółć %".into()).unwrap();
    client.create(NODE, 200, &windows(), None).unwrap();
    client
        .create(NODE, 201, &container(), Some(&password))
        .unwrap();
    let sent = server.params();
    assert_eq!(sent[0]["scsi0"], "local-zfs:32");
    assert_eq!(sent[0]["boot"], "order=scsi0;ide2");
    assert_eq!(sent[0]["ide0"], "local:iso/virtio-win.iso,media=cdrom");
    assert_eq!(sent[0]["tpmstate0"], "local-zfs:1,version=v2.0");
    assert_eq!((&*sent[0]["bios"], &*sent[0]["memory"]), ("ovmf", "2048"));
    assert_eq!(sent[1]["password"], "***");
    assert_eq!(sent[1]["unprivileged"], "1");
    assert_eq!(sent[1]["rootfs"], "local-zfs:32");
    assert!(server.requests().iter().all(|r| !r.contains("p%26ss")));
    assert_eq!(client.resources().unwrap().guests.len(), 5);
    assert_eq!(
        client.drives(NODE, Qemu, 200).unwrap(),
        ["local:iso/debian-13.iso", "local:iso/virtio-win.iso"]
    );
    assert_eq!(client.drives(NODE, Lxc, 201), Ok(vec![]));

    // Bez sterowników instalator Windows dostaje SATA i e1000.
    let mut plain = windows();
    if let NewSystem::Qemu { drivers, .. } = &mut plain.system {
        *drivers = None;
    }
    client.create(NODE, 202, &plain, None).unwrap();
    let sent = server.params().pop().unwrap();
    assert_eq!(sent["sata0"], "local-zfs:32");
    assert!(sent["net0"].starts_with("e1000,"));
    assert!(!sent.contains_key("scsihw"));
}

#[test]
fn creating_checks_password_values_and_rights() {
    let (server, client) = start();
    let password = Password::parse("haslo123".into()).unwrap();
    assert_eq!(
        client.create(NODE, 200, &windows(), Some(&password)),
        Err(Error::BadPassword)
    );
    assert_eq!(
        client.create(NODE, 200, &container(), None),
        Err(Error::BadPassword)
    );
    for bad in [
        NewMachine {
            bridge: "vmbr0,tag=1".into(),
            ..windows()
        },
        NewMachine {
            storage: "a:1,b".into(),
            ..windows()
        },
        NewMachine {
            name: "a b".into(),
            ..windows()
        },
        NewMachine {
            disk: 0,
            ..windows()
        },
        machine(NewSystem::Lxc {
            template: "local:iso/x.iso".into(),
        }),
    ] {
        let secret = matches!(bad.system, NewSystem::Lxc { .. }).then_some(&password);
        assert_eq!(
            client.create(NODE, 200, &bad, secret),
            Err(Error::BadResponse)
        );
    }
    assert!(server.actions().is_empty());

    assert_eq!(client.create_lack(Qemu), Ok(vec![]));
    without(&server, &["VM.Config.HWType", "SDN.Use"]);
    assert_eq!(client.create_lack(Lxc), Ok(vec!["SDN.Use"]));
    assert_eq!(
        client.create_lack(Qemu),
        Ok(vec!["VM.Config.HWType", "SDN.Use"])
    );
    assert_eq!(
        client.create(NODE, 200, &windows(), None),
        Err(Error::Forbidden)
    );
}

#[test]
fn password_never_comes_back_in_errors() {
    let (server, client) = start();
    let secret = "Bardzo tajne hasło";
    let password = Password::parse(secret.into()).unwrap();
    // Na granicy obcięcia do 300 znaków i zakodowane jak w treści zapytania.
    let cut = format!("{}{secret}", "x".repeat(290));
    for message in [cut.as_str(), "value: Bardzo%20tajne%20has%C5%82o"] {
        server.set_error("/nodes/pve-dom/lxc", Some((400, message)));
        assert_eq!(
            client.create(NODE, 200, &container(), Some(&password)),
            Err(Error::Http {
                status: 400,
                message: String::new()
            })
        );
    }
    server.set_error("/nodes/pve-dom/lxc", None);
    server.drop_after_post(true);
    let lost = client.create(NODE, 200, &container(), Some(&password));
    assert!(matches!(lost, Err(Error::Unreachable(_))));
    assert_eq!(server.actions().len(), 3);
}

#[test]
fn not_inherited_rights_are_lacking() {
    let (server, client) = start();
    let body = serde_json::json!({"data": {
        "/vms": {"VM.Allocate": 0, "VM.Config.CPU": 1, "VM.Config.Memory": 1,
            "VM.Config.Disk": 1, "VM.Config.Network": 1, "VM.Config.Options": 1},
        "/storage/local-zfs": {"Datastore.AllocateSpace": 1},
        "/sdn/zones/localnetwork/vmbr0": {"SDN.Use": 1},
    }});
    server.answer(
        "/api2/json/access/permissions",
        crate::mock::response("200 OK", "", &body.to_string()),
    );
    assert_eq!(client.create_lack(Lxc), Ok(vec!["VM.Allocate"]));
}

#[test]
fn long_file_name_keeps_the_task() {
    let (_server, client) = start();
    let name = format!("{}.iso", "a".repeat(251));
    let url = "https://example.test/x.iso";
    let upid = client
        .download_url(NODE, "local", url, &name, None)
        .unwrap();
    assert_eq!(client.task(NODE, &upid), Ok(TaskState::Ok));
    let tasks = client.tasks(NODE).unwrap();
    assert!(tasks.iter().any(|t| t.upid == upid));
    assert!(details::is_upid(
        &format!("UPID:{NODE}:1:2:3:download:a+b~c.tar.zst:u@pve!t:"),
        NODE
    ));
}
