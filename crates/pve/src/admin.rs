//! Sieć węzła i harmonogram kopii.
//!
//! Zasady jak w `manage`: zły argument to `BadResponse` bez zapytania, zmiany wychodzą raz.
//!
//! Kształt odpowiedzi i prawa sprawdzone w źródłach Proxmoxa (`API2/Network.pm`,
//! `API2/Backup.pm`, `INotify.pm`, gałąź główna); PVE 8 i prawdziwy serwer: niesprawdzone.
//! `changes` to `diff -b -N -u` pliku `interfaces`, widoczny też bez `Sys.Modify`.
//! Utworzenie i każda zmiana zadania wymagają jeszcze `Datastore.Allocate` na jego magazynie
//! (bez tego `Forbidden`); [`AdminRights`] tego nie obejmuje.

use serde_json::Value;

use crate::details::{self, flag};
use crate::http::{self, Change};
use crate::manage::{check, encode, form, is_bridge, is_storage, is_vmid, list, note, optional};
use crate::parse::{clean, hidden, node_name, number};
use crate::{
    AdminRights, BackupJob, BackupJobChanges, BackupJobInput, BackupMode, Client, Error,
    JobSelection, NetworkChanges, NewBridge, node_path,
};

/// Ponad te limity zmian sieci nie da się pokazać w całości.
const MAX_CHANGES: usize = 64 * 1024;
const MAX_CHANGE_LINES: usize = 2000;
const MAX_CHANGE_LINE: usize = 1000;

const MAX_PORTS: usize = 32;
const MAX_JOBS: usize = 500;
const MAX_VMIDS: usize = 5000;
const MAX_SCHEDULE: usize = 128;
const MAX_RETENTION: usize = 200;

/// Czy pola mostka przejdą [`Client::bridge_add`].
pub fn valid_bridge(bridge: &NewBridge) -> bool {
    is_vmbr(&bridge.name)
        && bridge.ports.as_deref().is_none_or(|ports| {
            let ports: Vec<_> = ports.split(' ').collect();
            ports.len() <= MAX_PORTS && ports.iter().all(|p| is_iface(p)) && unique(&ports)
        })
        && bridge.address.as_deref().is_none_or(is_cidr)
}

/// Czy pola przejdą [`Client::job_create`].
pub fn valid_job(job: &BackupJobInput) -> bool {
    is_schedule(&job.schedule)
        && is_storage(&job.storage)
        && is_selection(&job.selection)
        && job.keep_last != Some(0)
}

/// Czy pola przejdą [`Client::job_update`]. Puste zmiany są poprawne.
pub fn valid_job_changes(changes: &BackupJobChanges) -> bool {
    changes.schedule.as_deref().is_none_or(is_schedule)
        && changes.storage.as_deref().is_none_or(is_storage)
        && changes.selection.as_ref().is_none_or(is_selection)
        && changes.keep_last != Some(0)
}

impl Client {
    /// `GET /access/permissions`.
    pub fn admin_rights(&self) -> Result<AdminRights, Error> {
        let data = self.get("/access/permissions")?;
        Ok(AdminRights::new(details::object(&data)?.clone()))
    }

    /// `GET N/network`, pole `changes`. `None`: nic nie czeka. Ponad limit: [`Error::TooLarge`].
    pub fn network_changes(&self, node: &str) -> Result<Option<NetworkChanges>, Error> {
        let path = format!("{}/network", node_path(node)?);
        let json = http::get_whole(&self.agent, &self.address, self.pinned, &self.token, &path)?;
        // Bez listy to nie odpowiedź o sieci, a nie „nic nie czeka”.
        list(&json["data"])?;
        match json.get("changes") {
            None => Ok(None),
            Some(Value::String(raw)) => changes(raw),
            Some(_) => Err(Error::BadResponse),
        }
    }

    /// `POST N/network`: tylko zapis do oczekujących.
    pub fn bridge_add(&self, node: &str, bridge: &NewBridge) -> Result<(), Error> {
        let path = format!("{}/network", node_path(node)?);
        check(valid_bridge(bridge))?;
        let mut fields = vec![
            ("iface", bridge.name.clone()),
            ("type", "bridge".into()),
            ("autostart", "1".into()),
        ];
        if let Some(ports) = &bridge.ports {
            fields.push(("bridge_ports", ports.clone()));
        }
        if let Some(address) = &bridge.address {
            fields.push(("cidr", address.clone()));
        }
        if bridge.vlan_aware {
            fields.push(("bridge_vlan_aware", "1".into()));
        }
        self.change(&path, Change::Post(&form(&fields)))?;
        Ok(())
    }

    /// `PUT N/network`: stosuje wszystkie oczekujące. `Some`: UPID zadania.
    ///
    /// Proxmox podmienia plik na początku zadania, więc po nieudanym nic już nie czeka.
    pub fn network_apply(&self, node: &str) -> Result<Option<String>, Error> {
        let path = format!("{}/network", node_path(node)?);
        optional(&self.change(&path, Change::Put(""))?, node)
    }

    /// `DELETE N/network`: porzuca wszystkie oczekujące.
    pub fn network_revert(&self, node: &str) -> Result<(), Error> {
        let path = format!("{}/network", node_path(node)?);
        self.change(&path, Change::Delete)?;
        Ok(())
    }

    /// `GET /cluster/backup`
    pub fn jobs(&self) -> Result<Vec<BackupJob>, Error> {
        let data = self.get("/cluster/backup")?;
        Ok(list(&data)?.iter().filter_map(job).take(MAX_JOBS).collect())
    }

    /// `POST /cluster/backup`
    pub fn job_create(&self, job: &BackupJobInput) -> Result<(), Error> {
        check(valid_job(job))?;
        let mut fields = vec![
            ("enabled", bit(job.enabled)),
            ("schedule", job.schedule.clone()),
            ("storage", job.storage.clone()),
            ("mode", mode_name(job.mode).into()),
            // Domyślnie w API: bez kompresji.
            ("compress", "zstd".into()),
            // Po notatce widać, czyja to kopia (jak przy kopii ręcznej).
            ("notes-template", "{{guestname}}".into()),
        ];
        match &job.selection {
            JobSelection::All { exclude } => {
                fields.push(("all", "1".into()));
                if !exclude.is_empty() {
                    fields.push(("exclude", vmid_list(exclude)));
                }
            }
            JobSelection::Vmids { vmids } => fields.push(("vmid", vmid_list(vmids))),
            JobSelection::Pool { .. } => return Err(Error::BadResponse),
        }
        if let Some(keep) = job.keep_last {
            fields.push(("prune-backups", format!("keep-last={keep}")));
        }
        self.change("/cluster/backup", Change::Post(&form(&fields)))?;
        Ok(())
    }

    /// `PUT /cluster/backup/{id}`
    pub fn job_update(&self, id: &str, changes: &BackupJobChanges) -> Result<(), Error> {
        check(is_job_id(id) && valid_job_changes(changes))?;
        let mut fields = Vec::new();
        if let Some(enabled) = changes.enabled {
            fields.push(("enabled", bit(enabled)));
        }
        if let Some(schedule) = &changes.schedule {
            fields.push(("schedule", schedule.clone()));
        }
        if let Some(storage) = &changes.storage {
            fields.push(("storage", storage.clone()));
        }
        if let Some(mode) = changes.mode {
            fields.push(("mode", mode_name(mode).into()));
        }
        if let Some(keep) = changes.keep_last {
            fields.push(("prune-backups", format!("keep-last={keep}")));
        }
        match &changes.selection {
            None => {}
            // Przy `all=1` Proxmox sam usuwa `vmid` i `pool`, ale stare `exclude` zostawia.
            Some(JobSelection::All { exclude }) => {
                fields.push(("all", "1".into()));
                if exclude.is_empty() {
                    fields.push(("delete", "vmid,pool,exclude".into()));
                } else {
                    fields.push(("exclude", vmid_list(exclude)));
                    fields.push(("delete", "vmid,pool".into()));
                }
            }
            Some(JobSelection::Vmids { vmids }) => {
                fields.push(("vmid", vmid_list(vmids)));
                fields.push(("delete", "all,exclude,pool".into()));
            }
            Some(JobSelection::Pool { .. }) => return Err(Error::BadResponse),
        }
        if fields.is_empty() {
            return Ok(());
        }
        let path = format!("/cluster/backup/{}", encode(id));
        self.change(&path, Change::Put(&form(&fields)))?;
        Ok(())
    }
}

/// `diff` w całości albo `TooLarge`.
fn changes(raw: &str) -> Result<Option<NetworkChanges>, Error> {
    if raw.is_empty() {
        return Ok(None);
    }
    if raw.len() > MAX_CHANGES {
        return Err(Error::TooLarge);
    }
    // Nie `lines()`: zjadłoby `\r`.
    let mut lines = Vec::new();
    for line in raw.strip_suffix('\n').unwrap_or(raw).split('\n') {
        if lines.len() == MAX_CHANGE_LINES || line.chars().count() > MAX_CHANGE_LINE {
            return Err(Error::TooLarge);
        }
        lines.push(
            line.chars()
                .map(|c| match c {
                    '\t' => ' ',
                    c if hidden(c) => '\u{FFFD}',
                    c => c,
                })
                .collect(),
        );
    }
    Ok(Some(NetworkChanges {
        lines,
        raw: raw.into(),
    }))
}

/// `vmbr0`–`vmbr4094`, bez zer na początku.
fn is_vmbr(name: &str) -> bool {
    is_bridge(name)
        && name.strip_prefix("vmbr").is_some_and(|n| {
            n.parse::<u16>()
                .is_ok_and(|i| i <= 4094 && i.to_string() == n)
        })
}

/// `pve-iface`: `^[a-z][a-z0-9_]{1,20}([:\.]\d+)?$`, bez względu na wielkość liter.
fn is_iface(name: &str) -> bool {
    let (base, tail) = match name.split_once([':', '.']) {
        Some((base, tail)) => (base, Some(tail)),
        None => (name, None),
    };
    (2..=21).contains(&base.len())
        && base.starts_with(|c: char| c.is_ascii_alphabetic())
        && base.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        && tail.is_none_or(|t| !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit()))
}

/// `CIDRv4` Proxmoxa: maska 8–32.
fn is_cidr(text: &str) -> bool {
    text.split_once('/').is_some_and(|(address, mask)| {
        address.parse::<std::net::Ipv4Addr>().is_ok()
            && mask
                .parse::<u8>()
                .is_ok_and(|m| (8..=32).contains(&m) && m.to_string() == mask)
    })
}

/// Tylko znaki zdarzeń kalendarzowych; składnię ocenia Proxmox.
fn is_schedule(text: &str) -> bool {
    text.len() <= MAX_SCHEDULE
        && !text.trim().is_empty()
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b" *,-./:~".contains(&b))
}

fn is_selection(selection: &JobSelection) -> bool {
    let vmids =
        |ids: &[u32]| ids.len() <= MAX_VMIDS && ids.iter().all(|id| is_vmid(*id)) && unique(ids);
    match selection {
        JobSelection::All { exclude } => vmids(exclude),
        JobSelection::Vmids { vmids: ids } => !ids.is_empty() && vmids(ids),
        JobSelection::Pool { .. } => false,
    }
}

fn unique<T: Ord>(items: &[T]) -> bool {
    let mut sorted: Vec<&T> = items.iter().collect();
    sorted.sort();
    sorted.windows(2).all(|pair| pair[0] != pair[1])
}

/// Trafia do ścieżki. Nowe to UUID, stare z `vzdump.cron` mają `:`.
fn is_job_id(id: &str) -> bool {
    id.len() <= 80
        && id.starts_with(|c: char| c.is_ascii_alphanumeric())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.:".contains(&b))
}

fn bit(on: bool) -> String {
    String::from(if on { "1" } else { "0" })
}

fn mode_name(mode: BackupMode) -> &'static str {
    match mode {
        BackupMode::Snapshot => "snapshot",
        BackupMode::Suspend => "suspend",
        BackupMode::Stop => "stop",
    }
}

fn vmid_list(vmids: &[u32]) -> String {
    let vmids: Vec<_> = vmids.iter().map(u32::to_string).collect();
    vmids.join(",")
}

/// `None`: wpis bez poprawnego `id`, którego nie dałoby się zmienić.
fn job(entry: &Value) -> Option<BackupJob> {
    let id = entry["id"].as_str().filter(|id| is_job_id(id))?;
    let (retention, keep_last) = retention(&entry["prune-backups"]);
    Some(BackupJob {
        id: id.into(),
        // Domyślnie włączone.
        enabled: entry["enabled"].is_null() || flag(&entry["enabled"]),
        schedule: details::text(&entry["schedule"], MAX_SCHEDULE),
        selection: selection(entry),
        node: node_name(&entry["node"]),
        storage: details::text(&entry["storage"], 100),
        mode: match entry["mode"].as_str() {
            Some("snapshot") => Some(BackupMode::Snapshot),
            Some("suspend") => Some(BackupMode::Suspend),
            Some("stop") => Some(BackupMode::Stop),
            _ => None,
        },
        retention,
        keep_last,
        comment: Some(note(&entry["comment"])).filter(|c| !c.is_empty()),
        next_run: number(&entry["next-run"])
            .filter(|t| *t > 0.0)
            .map(|t| t as u64),
    })
}

/// Niepełnej listy nie oddaje: jeden zły element to `None`.
fn selection(entry: &Value) -> Option<JobSelection> {
    if !entry["pool"].is_null() {
        let pool = details::text(&entry["pool"], 128)?;
        return Some(JobSelection::Pool { pool });
    }
    let all = flag(&entry["all"]);
    if !entry["vmid"].is_null() {
        let vmids = vmids(&entry["vmid"]).filter(|v| !v.is_empty() && !all)?;
        return Some(JobSelection::Vmids { vmids });
    }
    let exclude = &entry["exclude"];
    if exclude.is_null() {
        return all.then(|| JobSelection::All {
            exclude: Vec::new(),
        });
    }
    vmids(exclude).map(|exclude| JobSelection::All { exclude })
}

/// `pve-vmid-list`: liczba albo napis rozdzielany jak `split_list`.
fn vmids(value: &Value) -> Option<Vec<u32>> {
    let text = match value {
        Value::Number(n) => n.to_string(),
        Value::String(s) => s.clone(),
        _ => return None,
    };
    let mut found = Vec::new();
    for part in text.split([',', ';', ' ', '\0']).filter(|p| !p.is_empty()) {
        let id = part.parse().ok().filter(|id| is_vmid(*id))?;
        if found.len() == MAX_VMIDS {
            return None;
        }
        found.push(id);
    }
    Some(found)
}

/// Obiekt (tak oddaje go API) albo napis `keep-last=3,…`; w stałej kolejności.
fn retention(value: &Value) -> (Option<String>, Option<u32>) {
    const ORDER: [&str; 7] = [
        "keep-all",
        "keep-last",
        "keep-hourly",
        "keep-daily",
        "keep-weekly",
        "keep-monthly",
        "keep-yearly",
    ];
    let plain = |v: &Value| match v {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(bit(*b)),
        _ => None,
    };
    let mut parts: Vec<(String, String)> = match value {
        Value::Object(map) => map
            .iter()
            .filter_map(|(key, v)| Some((key.clone(), plain(v)?)))
            .collect(),
        Value::String(text) => text
            .split(',')
            .filter_map(|part| part.split_once('='))
            .map(|(key, v)| (key.into(), v.into()))
            .collect(),
        _ => Vec::new(),
    };
    parts.sort_by_key(|(key, _)| ORDER.iter().position(|o| o == key).unwrap_or(ORDER.len()));
    let keep_last = match &parts[..] {
        [(key, value)] if key == "keep-last" => value.parse().ok().filter(|k| *k > 0),
        _ => None,
    };
    let text: Vec<_> = parts.iter().map(|(k, v)| format!("{k}={v}")).collect();
    let text = clean(&text.join(","), MAX_RETENTION);
    (Some(text).filter(|t| !t.is_empty()), keep_last)
}
