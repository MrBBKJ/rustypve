//! Potwierdzenia, zajęte maszyny, śledzenie zadań. Atrapa: 101 działa (VM),
//! 100 stoi (LXC), 900 to szablon.

use pve::PowerAction as A;
use serde_json::json;

use super::*;
use crate::types::{MachineRef, PowerResult};

struct Rig {
    mock: MockServer,
    core: Arc<Core>,
    seen: Seen,
    id: String,
    _dir: Dir,
}

fn rig() -> Rig {
    rig_with(TIMING)
}

fn rig_with(timing: Timing) -> Rig {
    let mock = MockServer::start("dom").unwrap();
    let dir = Dir::new();
    let (core, seen) = start_timed(&dir.config(), &Arc::default(), timing);
    let id = add(&core, &mock, "Dom");
    let r = Rig {
        mock,
        core,
        seen,
        id,
        _dir: dir,
    };
    r.actions(101, &["shutdown", "reboot", "stop", "suspend"]);
    r
}

impl Rig {
    fn refs(&self, vmids: &[u32]) -> Vec<MachineRef> {
        vmids
            .iter()
            .map(|&vmid| MachineRef {
                server_id: self.id.clone(),
                vmid,
            })
            .collect()
    }

    fn actions(&self, vmid: u32, expected: &[&str]) {
        wait(&format!("actions {vmid} = {expected:?}"), || {
            machine(&self.core, vmid)["actions"] == json!(expected)
        });
    }

    fn confirm(&self, action: A, vmids: &[u32]) -> String {
        self.core
            .confirm_prepare(action, self.refs(vmids))
            .ok()
            .unwrap()
            .id
    }

    fn power(&self, action: A, vmids: &[u32]) -> Vec<PowerResult> {
        let confirm = action.needs_confirm().then(|| self.confirm(action, vmids));
        self.core
            .power(action, self.refs(vmids), confirm)
            .ok()
            .unwrap()
    }

    fn power_results(&self, vmid: u32) -> Vec<PowerResult> {
        vec![PowerResult {
            server_id: self.id.clone(),
            vmid,
            upid: None,
            error: None,
        }]
    }

    fn task(&self, upid: &str) -> serde_json::Value {
        let all = snapshot(&self.core);
        let found = all["tasks"].as_array().unwrap().iter();
        found
            .filter(|t| t["upid"] == upid)
            .map(Clone::clone)
            .next()
            .unwrap_or_default()
    }
}

fn error(result: &PowerResult) -> serde_json::Value {
    to_value(result).unwrap()["error"]["kind"].clone()
}

#[test]
fn confirmation_works_once_and_only_for_what_was_shown() {
    let r = rig();
    let shutdown = |confirm: Option<String>| r.core.power(A::Shutdown, r.refs(&[101]), confirm);
    assert_eq!(kind(shutdown(None)), "confirm");
    assert_eq!(kind(shutdown(Some("zmyślone".into()))), "confirm");
    // Inna akcja, inny zbiór: odrzucone i zużyte.
    let id = r.confirm(A::Stop, &[101]);
    assert_eq!(kind(shutdown(Some(id.clone()))), "confirm");
    assert_eq!(
        kind(r.core.power(A::Stop, r.refs(&[101]), Some(id))),
        "confirm"
    );
    let id = r.confirm(A::Shutdown, &[101]);
    assert_eq!(
        kind(
            r.core
                .power(A::Shutdown, r.refs(&[101, 100]), Some(id.clone()))
        ),
        "confirm"
    );
    assert_eq!(kind(shutdown(Some(id))), "confirm");
    // Nieudane użycie też zużywa.
    let id = r.confirm(A::Shutdown, &[101]);
    assert_eq!(
        kind(r.core.power(A::Shutdown, Vec::new(), Some(id.clone()))),
        "invalid"
    );
    assert_eq!(kind(shutdown(Some(id))), "confirm");
    assert!(r.mock.actions().is_empty());

    let id = r.confirm(A::Shutdown, &[101]);
    let done = shutdown(Some(id.clone())).ok().unwrap();
    assert!(done[0].upid.is_some());
    assert_eq!(kind(shutdown(Some(id))), "confirm");
    assert_eq!(r.mock.actions(), ["/nodes/dom/qemu/101/status/shutdown"]);
    r.actions(101, &["start"]);
    wait("wynik zadania", || {
        r.task(done[0].upid.as_ref().unwrap())["state"]["kind"] == "ok"
    });
    // Szablon, niedostępna akcja, lista z powtórzeniem: całość odrzucona.
    let prepare = |action, vmids: &[u32]| kind(r.core.confirm_prepare(action, r.refs(vmids)));
    assert_eq!(prepare(A::Stop, &[900]), "invalid");
    assert_eq!(prepare(A::Shutdown, &[101]), "invalid");
    assert_eq!(prepare(A::Stop, &[5]), "notFound");
    assert_eq!(prepare(A::Stop, &[100, 100]), "invalid");
    assert_eq!(prepare(A::Start, &[101]), "invalid");
}

#[test]
fn a_changed_server_voids_the_confirmation() {
    let r = rig();
    let id = r.confirm(A::Shutdown, &[101]);
    let mut changes = update();
    changes.token = Some(TOKEN.into());
    assert!(r.core.update(&r.id, changes).is_ok());
    assert_eq!(
        kind(r.core.power(A::Shutdown, r.refs(&[101]), Some(id))),
        "confirm"
    );
    assert!(r.mock.actions().is_empty());
}

#[test]
fn a_running_task_blocks_everything_but_stop_during_shutdown() {
    let r = rig();
    r.mock.hold_tasks(true);
    let shutdown = r.power(A::Shutdown, &[101]);
    let upid = shutdown[0].upid.clone().unwrap();
    assert_eq!(r.task(&upid)["kind"], "qmshutdown");
    r.actions(101, &["stop"]);
    assert_eq!(
        kind(r.core.confirm_prepare(A::Reboot, r.refs(&[101]))),
        "busy"
    );
    // Zbiorczo: zajęta dostaje błąd, reszta idzie.
    let both = r.power(A::Start, &[101, 100]);
    assert_eq!(error(&both[0]), "busy");
    assert!(both[1].upid.is_some());
    r.actions(100, &[]);
    assert!(r.power(A::Stop, &[101])[0].upid.is_some());
    r.mock.hold_tasks(false);
    r.actions(101, &["start"]);
    r.actions(100, &["shutdown", "reboot", "stop"]);
    assert_eq!(r.mock.actions().len(), 3);
}

#[test]
fn a_failed_task_shows_the_proxmox_text() {
    let r = rig();
    r.mock.set_task_result(Some("Brak miejsca"));
    let upid = r.power(A::Start, &[100])[0].upid.clone().unwrap();
    wait("błąd", || {
        r.task(&upid)["state"] == json!({"kind": "failed", "message": "Brak miejsca"})
    });
    r.actions(100, &["start"]);
    let log = r.core.task_log(&r.id, &upid, 0).ok().unwrap();
    assert!(log.lines.iter().any(|l| l.contains("Brak miejsca")));
    assert_eq!(kind(r.core.task_log(&r.id, "UPID:obce", 0)), "notFound");
    // Błąd samego POST: treść z Proxmoxa, maszyna wolna.
    r.mock
        .set_error("/nodes/dom/lxc/100/status/start", Some((500, "zepsute")));
    let failed = r.power(A::Start, &[100]);
    assert!(
        to_value(&failed[0]).unwrap()["error"]["message"]
            .as_str()
            .unwrap()
            .contains("zepsute")
    );
    r.actions(100, &["start"]);
}

#[test]
fn a_dropped_connection_is_not_repeated() {
    let r = rig();
    r.mock.drop_after_post(true);
    let result = r.power(A::Shutdown, &[101]);
    assert_eq!(error(&result[0]), "unreachable");
    // Stan i zadanie przychodzą ze zwykłego odpytania.
    r.actions(101, &["start"]);
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(r.mock.actions(), ["/nodes/dom/qemu/101/status/shutdown"]);
}

#[test]
fn suspend_shows_paused_and_outside_changes_are_noticed() {
    let r = rig();
    r.power(A::Suspend, &[101]);
    r.actions(101, &["stop", "resume"]);
    assert_eq!(machine(&r.core, 101)["paused"], true);
    r.power(A::Resume, &[101]);
    r.actions(101, &["shutdown", "reboot", "stop", "suspend"]);
    assert_eq!(machine(&r.core, 101)["paused"], false);
    // Poza aplikacją: odczyt w tle.
    let outside = Client::new(
        r.mock.address(),
        r.mock.fingerprint(),
        Token::parse(TOKEN.into()).unwrap(),
    )
    .unwrap();
    outside
        .power("dom", pve::GuestKind::Qemu, 101, A::Suspend)
        .unwrap();
    wait("paused", || machine(&r.core, 101)["paused"] == true);
}

#[test]
fn losing_the_power_right_alone_greys_the_actions_out() {
    let r = rig();
    let before = lock(&r.seen).len();
    let without: Vec<&str> = pve::mock::PERMISSIONS
        .into_iter()
        .filter(|p| *p != "VM.PowerMgmt")
        .collect();
    r.mock.set_permissions(&without);
    // Uprawnienia czytane co ok. 5 min albo przy nowym tokenie.
    let mut changes = update();
    changes.token = Some(TOKEN.into());
    assert!(r.core.update(&r.id, changes).is_ok());
    r.actions(101, &[]);
    assert!(
        lock(&r.seen)[before..]
            .iter()
            .any(|e| e["changed"].as_array().is_some_and(|c| !c.is_empty()))
    );
    assert_eq!(error(&r.power(A::Start, &[100])[0]), "forbidden");
}

/// Lista jak z drugiego klienta, przerobiona i podana wprost.
fn apply(r: &Rig) {
    let client = Client::new(
        r.mock.address(),
        r.mock.fingerprint(),
        Token::parse(TOKEN.into()).unwrap(),
    )
    .unwrap();
    let resources = client.resources().unwrap();
    let generation = lock(&r.core.state).servers[0].generation;
    assert!(r.core.apply(&r.id, generation, None, Ok(resources)));
}

#[test]
fn a_lagging_list_does_not_undo_an_action() {
    let r = rig_with(Timing {
        interval: Duration::from_secs(60),
        config_ttl: Duration::from_secs(60),
        settle: Duration::from_secs(1),
        ..TIMING
    });
    let ips = || machine(&r.core, 101)["ips"] == json!(["192.0.2.21"]);
    wait("adres", ips);
    r.power(A::Suspend, &[101]);
    r.actions(101, &["stop", "resume"]);
    // Świeży `uptime` po akcji bywa większy niż na liście: to nie restart.
    let state = pve::GuestState {
        status: pve::GuestStatus::Running,
        paused: true,
        lock: None,
        cpu: 0.0,
        mem: 0,
        maxmem: 0,
        uptime: 9999,
    };
    lock(&r.core.state).servers[0].settle(101, &state);
    apply(&r);
    assert_eq!(machine(&r.core, 101)["paused"], true);
    assert!(ips());

    r.power(A::Resume, &[101]);
    r.actions(101, &["shutdown", "reboot", "stop", "suspend"]);
    std::thread::sleep(Duration::from_millis(200));
    // Maszyna już stoi, a lista (atrapa) jeszcze mówi, że działa.
    let stopped = pve::GuestState {
        status: pve::GuestStatus::Stopped,
        paused: false,
        ..state
    };
    lock(&r.core.state).servers[0].settle(101, &stopped);
    apply(&r);
    assert_eq!(machine(&r.core, 101)["status"], "stopped");
    assert_eq!(machine(&r.core, 101)["actions"], json!(["start"]));
    std::thread::sleep(Duration::from_millis(1100));
    apply(&r);
    assert_eq!(machine(&r.core, 101)["status"], "running");
}

#[test]
fn unknown_result_reads_paused_again() {
    let r = rig_with(Timing {
        config_ttl: Duration::from_secs(60),
        ..TIMING
    });
    r.mock.drop_after_post(true);
    assert_eq!(error(&r.power(A::Suspend, &[101])[0]), "unreachable");
    wait("paused", || machine(&r.core, 101)["paused"] == true);
    assert_eq!(r.mock.actions().len(), 1);
}

#[test]
fn a_queued_post_is_not_sent_when_offline_or_expired() {
    let r = rig();
    let reserve = || {
        let id = r.confirm(A::Shutdown, &[101]);
        let mut results = r.power_results(101);
        let jobs = r
            .core
            .reserve(A::Shutdown, &r.refs(&[101]), Some(id), &mut results)
            .ok()
            .unwrap();
        r.actions(101, &[]);
        jobs
    };
    let refused = |job| {
        let error = r.core.send(job, A::Shutdown).err().unwrap();
        let error = to_value(error).unwrap();
        assert_eq!(error["kind"], "other");
        assert!(error["message"].as_str().unwrap().ends_with("nie wysłano"));
        // Rezerwacja zdjęta i różnica wysłana.
        assert!(lock(&r.core.state).servers[0].sending.is_empty());
        let last = lock(&r.seen).iter().rev().find_map(|e| {
            e["changed"]
                .as_array()?
                .iter()
                .find(|m| m["vmid"] == 101)
                .cloned()
        });
        assert_ne!(last.unwrap()["actions"], json!([]));
    };

    let mut jobs = reserve();
    jobs[0].until = Some(Instant::now());
    refused(&jobs[0]);

    let jobs = reserve();
    r.mock.set_reachable(false);
    wait("offline", || is(&r.core, &r.id, "offline"));
    refused(&jobs[0]);
    assert!(r.mock.actions().is_empty());
}
