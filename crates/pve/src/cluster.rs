//! Klaster: węzły i ich certyfikaty (zapasowe adresy) oraz przenoszenie maszyn.

use std::collections::{BTreeMap, BTreeSet};
use std::net::IpAddr;

use serde_json::{Map, Value};

use crate::details::{drives, flag, is_cloudinit, object, property};
use crate::manage::list;
use crate::parse::{MAX_NODES, clean, node_name};
use crate::{
    Address, Client, ClusterMember, Error, Fingerprint, GuestKind, LocalVolume, MigrateMode,
    Migration, Token, guest_path, node_path,
};

const MAX_NAMES: usize = 100;
const MAX_NAME: usize = 300;

impl Client {
    /// `GET /cluster/status`: węzły z adresami. Pusto: pojedynczy serwer. Wymaga `Sys.Audit`
    /// na `/`.
    pub fn members(&self) -> Result<Vec<ClusterMember>, Error> {
        members(&self.get("/cluster/status")?)
    }

    /// `GET N/certificates/info`: odcisk certyfikatu, którym przedstawia się ten węzeł.
    pub fn node_certificate(&self, node: &str) -> Result<Fingerprint, Error> {
        let path = node_path(node)?;
        certificate(&self.get(&format!("{path}/certificates/info"))?)
    }

    /// Ten sam token do innego węzła tego klastra. Nie łączy się; token wyjdzie dopiero po
    /// sprawdzeniu `pinned`, który musi pochodzić z uwierzytelnionego połączenia.
    pub fn elsewhere(&self, address: Address, pinned: Fingerprint) -> Result<Client, Error> {
        Client::new(address, pinned, Token::parse(self.token.expose().into())?)
    }

    /// `GET V/migrate` i konfiguracja: co stoi na przeszkodzie.
    pub fn migration(&self, node: &str, kind: GuestKind, vmid: u32) -> Result<Migration, Error> {
        let path = guest_path(node, kind, vmid)?;
        let data = match self.get(&format!("{path}/migrate")) {
            // Kontenery dostały to zapytanie dopiero w PVE 9.
            Err(Error::NotImplemented | Error::Http { status: 501, .. })
                if kind == GuestKind::Lxc =>
            {
                None
            }
            data => Some(data?),
        };
        let config = self.get(&format!("{path}/config"))?;
        migration(data.as_ref(), object(&config)?, kind)
    }

    /// `POST V/migrate`; UPID. Pod HA zadanie tylko zleca przeniesienie.
    /// `local_disks`: przenieś też dyski lokalne działającej VM.
    pub fn migrate(
        &self,
        node: &str,
        kind: GuestKind,
        vmid: u32,
        target: &str,
        mode: MigrateMode,
        local_disks: bool,
    ) -> Result<String, Error> {
        let path = guest_path(node, kind, vmid)?;
        let target = node_name(&target.into()).ok_or(Error::BadResponse)?;
        if target == node {
            return Err(Error::BadResponse);
        }
        let mut fields = vec![("target", target)];
        match (kind, mode) {
            (_, MigrateMode::Offline) => {}
            (GuestKind::Qemu, MigrateMode::Online) => {
                fields.push(("online", "1".into()));
                if local_disks {
                    fields.push(("with-local-disks", "1".into()));
                }
            }
            (GuestKind::Lxc, MigrateMode::Restart) => fields.push(("restart", "1".into())),
            _ => return Err(Error::NotImplemented),
        }
        self.start(node, &format!("{path}/migrate"), &fields)
    }
}

pub(crate) fn members(data: &Value) -> Result<Vec<ClusterMember>, Error> {
    let entries = list(data)?;
    if !entries.iter().any(|e| e["type"] == "cluster") {
        return Ok(Vec::new());
    }
    let mut found: Vec<ClusterMember> = entries
        .iter()
        .filter(|e| e["type"] == "node")
        .filter_map(|e| {
            Some(ClusterMember {
                name: node_name(&e["name"])?,
                ip: e["ip"]
                    .as_str()
                    .and_then(|ip| ip.parse::<IpAddr>().ok())
                    .filter(|ip| !ip.is_unspecified() && !ip.is_multicast()),
                online: flag(&e["online"]),
                local: flag(&e["local"]),
            })
        })
        .collect();
    found.sort_by(|a, b| a.name.cmp(&b.name));
    found.dedup_by(|a, b| a.name == b.name);
    found.truncate(MAX_NODES);
    Ok(found)
}

/// Własny certyfikat (`pveproxy-ssl.pem`) ma pierwszeństwo, jak w `pveproxy`.
pub(crate) fn certificate(data: &Value) -> Result<Fingerprint, Error> {
    let entries = list(data)?;
    ["pveproxy-ssl.pem", "pve-ssl.pem"]
        .iter()
        .find_map(|file| entries.iter().find(|e| e["filename"] == *file))
        .and_then(|e| e["fingerprint"].as_str()?.parse().ok())
        .ok_or(Error::BadResponse)
}

fn names(value: &Value) -> Vec<String> {
    let entries = value.as_array().into_iter().flatten();
    let names = entries.filter_map(Value::as_str);
    names.take(MAX_NAMES).map(|n| clean(n, MAX_NAME)).collect()
}

fn keys(value: &Value) -> impl Iterator<Item = (&String, &Value)> {
    value.as_object().into_iter().flatten().take(MAX_NAMES)
}

fn migration(
    data: Option<&Value>,
    config: &Map<String, Value>,
    kind: GuestKind,
) -> Result<Migration, Error> {
    let empty = Value::Null;
    let data = data.unwrap_or(&empty);
    if !data.is_null() && !data.is_object() {
        return Err(Error::BadResponse);
    }
    // VM pisze te klucze z `_`, kontener z `-`.
    let either = |a: &str, b: &str| match &data[a] {
        Value::Null => data[b].clone(),
        found => found.clone(),
    };
    let refused = either("not_allowed_nodes", "not-allowed-nodes");
    let mut blocked = BTreeMap::new();
    for (node, why) in keys(&refused) {
        // Pusty wpis niczego nie zabrania.
        let given = |key: &str| match &why[key] {
            Value::Null => false,
            Value::Array(list) => !list.is_empty(),
            _ => true,
        };
        let storages = names(either_of(
            why,
            "unavailable_storages",
            "unavailable-storages",
        ));
        let reason = if !storages.is_empty() {
            i18n::tr!(
                "Brak magazynu {}",
                "Missing storage {}",
                storages.join(", ")
            )
        } else if given("unavailable-resources") {
            i18n::tr!("Brak zmapowanych urządzeń", "Missing mapped devices")
        } else if given("blocking-ha-resources") {
            i18n::tr!("Blokują reguły HA", "Blocked by HA rules")
        } else if keys(why).any(|(key, _)| given(key)) {
            i18n::tr!(
                "Niedostępny dla tej maszyny",
                "Unavailable for this machine"
            )
        } else {
            continue;
        };
        blocked.insert(clean(node, MAX_NAME), reason);
    }

    let info = &data["mapped-resource-info"];
    let mut mapped: BTreeSet<String> = names(&data["mapped-resources"]).into_iter().collect();
    mapped.extend(keys(info).map(|(key, _)| clean(key, MAX_NAME)));
    let mut devices = names(&data["local_resources"]);
    devices.retain(|d| !mapped.contains(d));
    let fixed = mapped
        .into_iter()
        .filter(|key| !flag(&info[key.as_str()]["live-migration"]))
        .collect();

    let mut found = Migration {
        blocked,
        devices,
        fixed,
        ..Migration::default()
    };
    for (key, value) in drives(config, kind) {
        let volume = volume(value);
        if volume.starts_with('/') && property(value, "shared") != Some("1") {
            found.paths.push(clean(key, MAX_NAME));
        }
        if kind == GuestKind::Lxc && !volume.starts_with('/') {
            found.volumes.extend(local(volume));
        }
    }
    let disks = data["local_disks"].as_array().into_iter().flatten();
    for disk in disks.take(MAX_NAMES) {
        let volid = disk["volid"].as_str().unwrap_or_default();
        if is_cloudinit(volid) {
            continue;
        }
        if flag(&disk["cdrom"]) {
            found.cdrom = true;
        } else {
            found.volumes.extend(local(volid));
        }
    }
    Ok(found)
}

fn either_of<'a>(value: &'a Value, a: &str, b: &str) -> &'a Value {
    match &value[a] {
        Value::Null => &value[b],
        found => found,
    }
}

/// `volume=` lub pierwsza pozycja bez klucza.
fn volume(value: &str) -> &str {
    value
        .split(',')
        .find_map(|part| match part.split_once('=') {
            None => Some(part),
            Some(("file" | "volume", v)) => Some(v),
            Some(_) => None,
        })
        .unwrap_or_default()
}

fn local(volid: &str) -> Option<LocalVolume> {
    let (storage, name) = volid.split_once(':')?;
    Some(LocalVolume {
        storage: clean(storage, MAX_NAME),
        // Klon łączony trzyma się dysku szablonu.
        linked: name
            .rsplit_once('/')
            .is_some_and(|(base, last)| base.contains("base-") && !last.starts_with("base-")),
        qcow2: name.ends_with(".qcow2"),
    })
}
