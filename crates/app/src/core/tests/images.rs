//! Atrapa: magazyny `local` (iso, vztmpl, kopie), `local-zfs` (dyski), wspólny `nas`.

use pve::{Checksum, ChecksumAlgorithm, ImageKind, NewMachine, NewSystem, Password, VmOs};
use serde_json::{Value, json};

use super::*;
use crate::types::{Created, Upload};

const NODE: &str = "dom";
const PASSWORD: &str = "tajne-haslo-kontenera";
const ISO: &str = "local:iso/debian-13.iso";

struct Rig {
    mock: MockServer,
    core: Arc<Core>,
    seen: Seen,
    id: String,
    dir: Dir,
    logs: PathBuf,
}

fn rig_with(timing: Timing, prepare: impl FnOnce(&MockServer)) -> Rig {
    let mock = MockServer::start(NODE).unwrap();
    prepare(&mock);
    let dir = Dir::new();
    let logs = dir.0.join("logs");
    let (core, seen) = start_logged(&dir.config(), &Arc::default(), timing, Some(logs.clone()));
    let id = add(&core, &mock, "Dom");
    wait("magazyny", || count(&core, "storages") > 0);
    Rig {
        mock,
        core,
        seen,
        id,
        dir,
        logs,
    }
}

fn rig() -> Rig {
    rig_with(TIMING, |_| {})
}

fn lxc() -> NewMachine {
    NewMachine {
        name: "nowy".into(),
        cores: 1,
        memory: 1 << 30,
        disk: 8 << 30,
        storage: "local-zfs".into(),
        bridge: "vmbr0".into(),
        start: true,
        system: NewSystem::Lxc {
            template: "local:vztmpl/debian-12-standard_12.7-1_amd64.tar.zst".into(),
        },
    }
}

fn vm() -> NewMachine {
    NewMachine {
        system: NewSystem::Qemu {
            os: VmOs::L26,
            iso: Some(ISO.into()),
            tpm: false,
            drivers: None,
        },
        ..lxc()
    }
}

impl Rig {
    fn create(&self, machine: NewMachine) -> Res<Created> {
        let password = matches!(machine.system, NewSystem::Lxc { .. })
            .then(|| Password::parse(PASSWORD.into()).unwrap());
        self.core.machine_create(&self.id, NODE, machine, password)
    }

    fn upload(&self, path: &Path) -> Res<Option<Upload>> {
        let path = path.to_path_buf();
        self.core
            .image_upload(&self.id, NODE, "local", ImageKind::Iso, move || Some(path))
    }

    /// Plik rzadki: duży, a nic nie zajmuje.
    fn file(&self, name: &str, size: u64) -> PathBuf {
        std::fs::create_dir_all(&self.dir.0).unwrap();
        let path = self.dir.0.join(name);
        std::fs::File::create(&path).unwrap().set_len(size).unwrap();
        path
    }

    /// Żadne własne zadanie nie trwa (atrapa ma też cudze, wiecznie trwające).
    fn idle(&self) -> bool {
        let snapshot = to_value(self.core.snapshot().ok().unwrap()).unwrap();
        let tasks = snapshot["tasks"].as_array().unwrap();
        tasks
            .iter()
            .filter(|t| t["upid"].as_str().unwrap().contains("zygzak@pve!test"))
            .all(|t| t["state"]["kind"] != "running")
    }

    fn states(&self, id: &str) -> Vec<Value> {
        let seen = lock(&self.seen);
        let of = seen
            .iter()
            .filter(|e| e["id"] == id && e.get("sent").is_some());
        of.map(|e| e["state"].clone()).collect()
    }

    fn last(&self, id: &str) -> Value {
        wait("koniec wgrywania", || {
            self.states(id).iter().any(|s| s["kind"] != "sending")
        });
        self.states(id).pop().unwrap()
    }

    fn images(&self) -> Value {
        to_value(self.core.images_list(&self.id).ok().unwrap()).unwrap()
    }

    fn has_image(&self, volid: &str) -> bool {
        let images = self.images();
        images["images"]
            .as_array()
            .unwrap()
            .iter()
            .any(|i| i["volid"] == volid)
    }

    /// Cały log: z pamięci i z pliku.
    fn log(&self) -> String {
        self.core.log.flush();
        let file = std::fs::read_to_string(self.logs.join(crate::log::FILE)).unwrap();
        file + &serde_json::to_string(&self.core.app_log()).unwrap()
    }
}

fn message<T>(result: Res<T>) -> String {
    result.err().expect("oczekiwany błąd").message().into()
}

#[test]
fn shared_storage_is_listed_once_and_rights_are_named() {
    let without: Vec<&str> = pve::mock::PERMISSIONS
        .into_iter()
        .filter(|p| {
            ![
                "Datastore.Allocate",
                "Sys.AccessNetwork",
                // Na `/` z `Sys.Audit` też pozwala pobierać z adresu.
                "Sys.Modify",
                "VM.Config.HWType",
            ]
            .contains(p)
        })
        .collect();
    let r = rig_with(TIMING, |mock| {
        mock.add_node("drugi");
    });
    wait("drugi węzeł", || count(&r.core, "nodes") == 2);
    let list = r.images();
    let storages = list["storages"].as_array().unwrap();
    let named = |name: &str| storages.iter().filter(|s| s["storage"] == name).count();
    assert_eq!(
        (named("nas"), named("local"), named("local-zfs")),
        (1, 2, 0)
    );
    assert_eq!(list["createLack"], json!({}));
    assert_eq!(list["unread"], json!([]));

    r.mock.set_permissions(&without);
    let list = r.images();
    assert_eq!(
        list["storages"][0]["lack"],
        json!({"url": ["Sys.AccessNetwork"], "remove": ["Datastore.Allocate"]})
    );
    assert_eq!(list["createLack"], json!({"qemu": ["VM.Config.HWType"]}));
    assert_eq!(
        kind(r.core.image_delete_prepare(&r.id, NODE, ISO)),
        "forbidden"
    );
}

#[test]
fn upload_reports_progress_and_registers_the_task() {
    let r = rig();
    let path = r.file("Mój obraz.iso", 3 << 20);
    let upload = r.upload(&path).ok().unwrap().unwrap();
    assert_eq!(
        (upload.name.as_str(), upload.size),
        ("M_j_obraz.iso", 3 << 20)
    );
    let done = r.last(&upload.id);
    assert_eq!(done["kind"], "done", "{done}");
    assert_eq!(r.states(&upload.id)[0]["kind"], "sending");
    let tasks = to_value(r.core.snapshot().ok().unwrap()).unwrap()["tasks"].clone();
    assert!(
        tasks
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["upid"] == done["upid"])
    );
    wait("obraz", || r.has_image("local:iso/M_j_obraz.iso"));
    wait("koniec zadania", || r.idle());

    // Istniejącego nie nadpisuje.
    let again = r.upload(&path).ok().unwrap().unwrap();
    assert_eq!(r.last(&again.id)["kind"], "failed");

    // Zamknięte okno i złe pliki.
    let closed = r
        .core
        .image_upload(&r.id, NODE, "local", ImageKind::Iso, || None);
    assert!(closed.ok().unwrap().is_none());
    assert_eq!(kind(r.upload(&r.file("x.txt", 10))), "invalid");
    assert_eq!(kind(r.upload(&r.file("pusty.iso", 0))), "invalid");
    let missing = message(r.upload(&r.dir.0.join("brak.iso")));
    assert!(!missing.contains("brak.iso"), "{missing}");
    let elsewhere = r
        .core
        .image_upload(&r.id, NODE, "local-zfs", ImageKind::Iso, || {
            panic!("okno bez magazynu")
        });
    assert_eq!(kind(elsewhere), "invalid");
}

#[test]
fn stalled_upload_is_cancelled_at_once_and_a_dropped_one_fails() {
    let r = rig();
    let path = r.file("duzy.iso", 256 << 20);
    r.mock.stall_upload_after(1 << 20);
    let upload = r.upload(&path).ok().unwrap().unwrap();
    wait("postęp", || !r.states(&upload.id).is_empty());
    assert_eq!(kind(r.upload(&path)), "busy");
    r.core.image_upload_cancel(&upload.id).ok().unwrap();
    assert_eq!(r.states(&upload.id).pop().unwrap()["kind"], "cancelled");
    r.core.image_upload_cancel("nie ma").ok().unwrap();

    r.mock.drop_upload_after(Some(1 << 20));
    let upload = r.upload(&path).ok().unwrap().unwrap();
    assert_eq!(r.last(&upload.id)["kind"], "failed");

    // Usunięcie serwera przerywa wysyłanie.
    r.mock.stall_upload_after(1 << 20);
    let upload = r.upload(&path).ok().unwrap().unwrap();
    r.core.remove(&r.id).ok().unwrap();
    assert_eq!(r.last(&upload.id)["kind"], "cancelled");
}

#[test]
fn delete_needs_a_fresh_single_use_confirmation() {
    let r = rig();
    let prepare = || r.core.image_delete_prepare(&r.id, NODE, ISO).ok().unwrap();
    let delete = |volid: &str, id: &str| r.core.image_delete(&r.id, NODE, volid, id);
    assert_eq!(kind(delete(ISO, "zmyślone")), "confirm");
    let first = prepare();
    assert_eq!(first.server_name, "Dom");
    let other = "local:iso/virtio-win.iso";
    assert_eq!(kind(delete(other, &first.id)), "confirm");
    assert_eq!(kind(delete(ISO, &first.id)), "confirm");

    // Nowa generacja serwera.
    let old = prepare();
    let token = ServerUpdate {
        token: Some(TOKEN.into()),
        ..update()
    };
    r.core.update(&r.id, token).ok().unwrap();
    assert_eq!(kind(delete(ISO, &old.id)), "confirm");
    assert!(r.mock.actions().is_empty());

    wait("magazyny", || count(&r.core, "storages") > 0);
    let id = prepare().id;
    assert!(delete(ISO, &id).ok().unwrap().is_some());
    assert_eq!(kind(delete(ISO, &id)), "confirm");
    wait("usunięty", || !r.has_image(ISO));
    assert_eq!(
        kind(r.core.image_delete_prepare(&r.id, NODE, "nas:backup/x")),
        "invalid"
    );

    let short = Timing {
        confirm_ttl: Duration::from_millis(1),
        ..TIMING
    };
    let r = rig_with(short, |_| {});
    let id = r
        .core
        .image_delete_prepare(&r.id, NODE, ISO)
        .ok()
        .unwrap()
        .id;
    std::thread::sleep(Duration::from_millis(20));
    assert_eq!(kind(r.core.image_delete(&r.id, NODE, ISO, &id)), "confirm");
}

#[test]
fn downloads_check_arguments_and_keep_the_address_out_of_the_log() {
    let r = rig();
    let secret = "https://jan:TajneHaslo@example.test/x.iso?klucz=Sekret";
    let from = |url: &str, name: &str, sum: Option<Checksum>| {
        r.core.image_from_url(&r.id, NODE, "local", url, name, sum)
    };
    let sum = Checksum {
        algorithm: ChecksumAlgorithm::Sha256,
        value: "abc".into(),
    };
    for bad in [
        from("ftp://x/y.iso", "y.iso", None),
        from(secret, "../y.iso", None),
        from(secret, "y.txt", None),
        from(secret, "y.iso", Some(sum)),
    ] {
        assert_eq!(kind(bad), "invalid");
    }
    assert_eq!(
        kind(r.core.image_url_info(&r.id, NODE, "nie adres")),
        "invalid"
    );
    let template = r.core.template_download(&r.id, NODE, "local", "../x");
    assert_eq!(kind(template), "invalid");
    assert!(r.mock.actions().is_empty());

    r.mock
        .set_task_result(Some(&format!("wget '{secret}' failed: exit code 8")));
    let result = from(secret, "x.iso", None);
    assert!(result.is_ok());
    wait("błąd zadania w logu", || r.log().contains("exit code 8"));
    let path = "/nodes/dom/storage/local/download-url";
    r.mock
        .set_error(path, Some((500, &format!("zły adres {secret}"))));
    let result = from(secret, "z.iso", None);
    assert!(
        r.core
            .logged("Pobieranie z adresu", Some(&r.id), result)
            .is_err()
    );
    let log = r.log();
    for bad in ["TajneHaslo", "Sekret", "example.test"] {
        assert!(!log.contains(bad), "{log}");
    }

    r.mock.set_task_result(None);
    let offers = r.core.template_catalog(&r.id, NODE).ok().unwrap();
    let template = &offers[0].template;
    let upid = r.core.template_download(&r.id, NODE, "local", template);
    assert!(upid.ok().unwrap().starts_with("UPID:"));
    wait("szablon", || {
        r.has_image(&format!("local:vztmpl/{template}"))
    });
}

#[test]
fn new_machine_gets_a_number_without_machine_or_backup() {
    let r = rig();
    // Pierwszy wolny numer atrapy ma kopię po usuniętej maszynie.
    r.mock.add_backup(102, "stara");
    let created = r.create(lxc()).ok().unwrap();
    assert!(
        ![100, 101, 102, 900].contains(&created.vmid),
        "{}",
        created.vmid
    );
    wait("nowa maszyna", || machines(&r.core) == 4);
    let again = r.create(vm()).ok().unwrap();
    assert_ne!(again.vmid, created.vmid);

    // Hasło: tylko w treści zapytania, atrapa zapisuje `***`.
    assert_eq!(r.mock.params()[0]["password"], "***");
    r.core.log.flush();
    let config = std::fs::read_to_string(r.dir.config()).unwrap();
    let events = serde_json::to_string(&*lock(&r.seen)).unwrap();
    for text in [r.log(), config, events] {
        assert!(!text.contains(PASSWORD));
    }
}

#[test]
fn new_machine_is_refused_before_anything_is_sent() {
    let r = rig();
    let odd = NewMachine {
        name: "zła nazwa".into(),
        ..vm()
    };
    assert_eq!(kind(r.create(odd)), "invalid");
    let storage = NewMachine {
        storage: "local".into(),
        ..vm()
    };
    assert_eq!(kind(r.create(storage)), "invalid");
    let bare = r.core.machine_create(&r.id, NODE, lxc(), None);
    assert!(bare.is_err());

    r.mock
        .set_error("/nodes/dom/storage/nas/content", Some((500, "nfs")));
    assert_eq!(
        message(r.create(vm())),
        "Nie odczytano kopii z nas: Błąd Proxmoxa 500: nfs"
    );
    r.mock.set_error("/nodes/dom/storage/nas/content", None);
    // Zerwanie przed wysłaniem to nie „wynik nieznany”.
    r.mock.set_error("/cluster/nextid", Some((500, "nie")));
    assert_eq!(kind(r.create(vm())), "other");
    r.mock.set_error("/cluster/nextid", None);
    assert!(r.mock.actions().is_empty());

    let without: Vec<&str> = pve::mock::PERMISSIONS
        .into_iter()
        .filter(|p| *p != "VM.PowerMgmt")
        .collect();
    r.mock.set_permissions(&without);
    let token = ServerUpdate {
        token: Some(TOKEN.into()),
        ..update()
    };
    r.core.update(&r.id, token).ok().unwrap();
    wait("magazyny", || count(&r.core, "storages") > 0);
    assert_eq!(message(r.create(vm())), "Brak uprawnień: VM.PowerMgmt");
    assert!(r.mock.actions().is_empty());
}

#[test]
fn lost_answer_is_unknown_and_tasks_are_reread() {
    // Długi odstęp: bez obudzenia pętli zadania by nie przyszły.
    let slow = Timing {
        interval: Duration::from_secs(30),
        hidden: Duration::from_secs(30),
        ..TIMING
    };
    let r = rig_with(slow, |_| {});
    let tasks = || count(&r.core, "tasks");
    let before = tasks();
    r.mock.drop_after_post(true);
    assert_eq!(kind(r.create(vm())), "unreachable");
    wait("zadanie po zerwaniu", || tasks() > before);
    wait("maszyna po zerwaniu", || machines(&r.core) == 4);

    let id = r
        .core
        .image_delete_prepare(&r.id, NODE, ISO)
        .ok()
        .unwrap()
        .id;
    let before = tasks();
    assert_eq!(
        kind(r.core.image_delete(&r.id, NODE, ISO, &id)),
        "unreachable"
    );
    wait("zadanie usunięcia", || tasks() > before);
    assert_eq!(r.mock.actions().len(), 2);
}

#[test]
fn delete_lists_machines_with_the_disc_and_admits_gaps() {
    let r = rig();
    let prepare = |volid: &str| {
        let answer = r.core.image_delete_prepare(&r.id, NODE, volid);
        answer.ok().unwrap()
    };
    let disc = "local:iso/virtio-win.iso";
    let found = prepare(disc);
    assert!(found.users.iter().any(|m| m.vmid == 101) && !found.incomplete);
    r.mock
        .set_error("/nodes/dom/qemu/101/pending", Some((500, "x")));
    assert!(prepare(disc).incomplete);
    let template = prepare("local:vztmpl/debian-12-standard_12.7-1_amd64.tar.zst");
    assert!(template.users.is_empty() && !template.incomplete);

    r.mock.set_error(
        "/nodes/dom/storage/local/content/local:iso/virtio-win.iso",
        Some((403, "no")),
    );
    let id = prepare(disc).id;
    assert_eq!(
        message(r.core.image_delete(&r.id, NODE, disc, &id)),
        "Brak uprawnień: Datastore.Allocate"
    );
}

#[test]
fn shrunk_file_is_not_reported_as_a_broken_connection() {
    let r = rig();
    let path = r.file("maleje.iso", 256 << 20);
    let upload = r.upload(&path).ok().unwrap().unwrap();
    r.file("maleje.iso", 1);
    let end = r.last(&upload.id);
    assert_eq!(
        end,
        json!({"kind": "failed", "message": "Plik się zmienił w trakcie wgrywania"})
    );
}

#[test]
fn url_with_credentials_or_parameters_is_not_sent_to_proxmox() {
    let r = rig();
    r.mock
        .set_error("/nodes/dom/query-url-metadata", Some((500, "zapytanie")));
    let info = |url: &str| r.core.image_url_info(&r.id, NODE, url);
    for sent in [
        "https://example.test/x.iso",
        "http://example.test/a@b.iso#@",
    ] {
        assert!(info(sent).is_err(), "{sent}");
    }
    for kept in [
        "https://jan:haslo@example.test/x.iso",
        "http://jan@example.test",
        "https://example.test/x.iso?klucz=1",
    ] {
        let found = info(kept).ok().unwrap();
        assert_eq!((found.filename, found.size), (None, None), "{kept}");
    }
}

#[test]
fn a_file_being_created_is_reserved_until_its_task_ends() {
    let r = rig_with(TIMING, |mock| {
        mock.add_node("drugi");
    });
    wait("drugi węzeł", || count(&r.core, "nodes") == 2);
    let from = |node: &str, storage: &str, name: &str| {
        let url = "https://example.test/x.iso";
        r.core.image_from_url(&r.id, node, storage, url, name, None)
    };
    let offers = r.core.template_catalog(&r.id, NODE).ok().unwrap();
    let template = || {
        let name = &offers[0].template;
        r.core.template_download(&r.id, NODE, "local", name)
    };
    // Zadania trwają i kończą się błędem, więc pliki nie powstają.
    r.mock.hold_tasks(true);
    r.mock.set_task_result(Some("przerwane"));

    assert!(from(NODE, "local", "a.iso").is_ok());
    assert_eq!(kind(from(NODE, "local", "a.iso")), "busy");
    assert_eq!(kind(r.upload(&r.file("a.iso", 10))), "busy");
    assert!(template().is_ok());
    assert_eq!(kind(template()), "busy");

    let path = r.file("b.iso", 10);
    let upload = r.upload(&path).ok().unwrap().unwrap();
    assert_eq!(r.last(&upload.id)["kind"], "done");
    assert_eq!(kind(r.upload(&path)), "busy");
    assert_eq!(kind(from(NODE, "local", "b.iso")), "busy");

    // `local` każdy węzeł ma swój, `nas` jest wspólny.
    assert!(from("drugi", "local", "a.iso").is_ok());
    assert!(from(NODE, "nas", "c.iso").is_ok());
    assert_eq!(kind(from("drugi", "nas", "c.iso")), "busy");

    // Nieudane wysłanie nie zostawia rezerwacji.
    let post = "/nodes/dom/storage/local/download-url";
    r.mock.set_error(post, Some((500, "nie")));
    assert_eq!(kind(from(NODE, "local", "d.iso")), "other");
    r.mock.set_error(post, None);
    assert!(from(NODE, "local", "d.iso").is_ok());

    r.mock.hold_tasks(false);
    wait("koniec zadań", || r.idle());
    assert!(from(NODE, "local", "a.iso").is_ok());
    assert!(template().is_ok());
    assert!(r.upload(&path).ok().unwrap().is_some());
}
