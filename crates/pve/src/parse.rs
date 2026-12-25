//! Odpowiedzi serwera są niezaufane: długości, znaki i liczby są sprawdzane tutaj.

use serde_json::Value;

use crate::{
    Guest, GuestKind, GuestStatus, MissingPermission, Node, Resources, Storage, Token, Version,
};

const MAX_GUESTS: usize = 5000;
pub(crate) const MAX_NODES: usize = 64;
const MAX_STORAGES: usize = 2000;
const MAX_CONTENT: usize = 16;
const MAX_NAME: usize = 128;
const MAX_SHORT: usize = 32;
const MAX_MESSAGE: usize = 300;

/// Obcina i usuwa znaki sterujące, kierunkowe i niewidoczne.
pub(crate) fn clean(text: &str, max: usize) -> String {
    text.chars().filter(|&c| !hidden(c)).take(max).collect()
}

/// Znak sterujący, kierunkowy lub niewidoczny.
pub(crate) fn hidden(c: char) -> bool {
    c.is_control()
        || matches!(c,
            '\u{AD}' | '\u{61C}' | '\u{180E}' | '\u{200B}'..='\u{200F}'
            | '\u{2028}'..='\u{202E}' | '\u{2060}'..='\u{206F}' | '\u{FEFF}'
            | '\u{FFF9}'..='\u{FFFB}' | '\u{E0000}'..='\u{E007F}')
}

/// `message` i `errors` (który parametr i dlaczego); puste, gdy nie ma nic albo serwer
/// powtarza token albo cokolwiek z `hide` (hasło, adres z hasłem; pusty napis: zawsze).
pub(crate) fn error_message(body: &[u8], token: &Token, hide: &[&str]) -> String {
    let json: Value = serde_json::from_slice(body).unwrap_or_default();
    let message = json["message"].as_str().map(|m| m.trim().to_string());
    let fields = json["errors"]
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(field, why)| Some(format!("{field}: {}", why.as_str()?.trim())));
    let text = message
        .into_iter()
        .chain(fields)
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("; ");
    let secret = token.expose().split_once('=').map_or("", |(_, s)| s);
    let text = clean(&text, usize::MAX);
    // Przed obcięciem: inaczej zostałby początek sekretu.
    if !secret.is_empty() && text.contains(secret) || hide.iter().any(|h| text.contains(h)) {
        return String::new();
    }
    text.trim().chars().take(MAX_MESSAGE).collect()
}

pub(crate) fn version(data: &Value) -> Result<Version, crate::Error> {
    let version = clean(data["version"].as_str().unwrap_or_default(), MAX_SHORT);
    if version.is_empty() {
        return Err(crate::Error::BadResponse);
    }
    Ok(Version { version })
}

/// Dziennik serwera.
const SYSLOG: &str = "Sys.Syslog";

/// `data`: ścieżka → {uprawnienie: czy dziedziczone}. Liczy się wpis ścieżki, a bez niego `/`;
/// uprawnienie bez dziedziczenia nie sięga do maszyn, więc go brakuje.
pub(crate) fn missing_permissions(
    data: &Value,
    version: &Version,
) -> Result<Vec<MissingPermission>, crate::Error> {
    if !data.is_object() {
        return Err(crate::Error::BadResponse);
    }
    let major: u32 = version
        .version
        .split('.')
        .next()
        .and_then(|v| v.parse().ok())
        .unwrap_or(9);
    let agent = if major < 9 {
        "VM.Monitor"
    } else {
        "VM.GuestAgent.Audit"
    };
    const MACHINES: &str = "/vms";
    const BRIDGES: &str = "/sdn/zones/localnetwork";
    // `false`: bez tego nie da się oglądać.
    let needed = [
        ("VM.Audit", MACHINES, false),
        ("Sys.Audit", "/nodes", false),
        ("Datastore.Audit", "/storage", false),
        (agent, MACHINES, false),
        ("SDN.Audit", BRIDGES, false),
        (SYSLOG, "/nodes", true),
        // Zasilanie i zarządzanie.
        ("VM.PowerMgmt", MACHINES, true),
        ("VM.Snapshot", MACHINES, true),
        ("VM.Backup", MACHINES, true),
        ("Datastore.AllocateSpace", "/storage", true),
        ("VM.Config.CPU", MACHINES, true),
        ("VM.Config.Memory", MACHINES, true),
        ("VM.Config.Disk", MACHINES, true),
        ("VM.Config.CDROM", MACHINES, true),
        ("VM.Config.Network", MACHINES, true),
        ("VM.Config.Options", MACHINES, true),
        ("VM.Config.HWType", MACHINES, true),
        ("SDN.Use", BRIDGES, true),
        // Obrazy.
        ("Datastore.AllocateTemplate", "/storage", true),
        ("Datastore.Allocate", "/storage", true),
        ("Sys.AccessNetwork", "/nodes", true),
        // Sieć i harmonogram kopii.
        ("Sys.Modify", "/", true),
        ("VM.Clone", MACHINES, true),
        ("VM.Allocate", MACHINES, true),
        // Klaster.
        ("VM.Migrate", MACHINES, true),
    ];
    Ok(needed
        .into_iter()
        .filter(|(privilege, path, _)| {
            // Najbliższy wpis: ścieżka albo któryś z jej przodków.
            let entry = std::iter::successors(Some(*path), |p| {
                let (parent, _) = p.rsplit_once('/')?;
                (*p != "/").then_some(if parent.is_empty() { "/" } else { parent })
            })
            .find_map(|p| data.get(p));
            let has = |name: &str| entry.and_then(|e| number(&e[name])) == Some(1.0);
            // `SDN.Use` też pokazuje mostki.
            !(has(privilege) || *privilege == "SDN.Audit" && has("SDN.Use"))
        })
        .map(|(privilege, path, optional)| MissingPermission {
            privilege: privilege.into(),
            path: path.into(),
            optional,
        })
        .collect())
}

pub(crate) fn number(value: &Value) -> Option<f64> {
    match value {
        Value::Bool(b) => Some(f64::from(u8::from(*b))),
        Value::String(s) => s.parse().ok(),
        _ => value.as_f64(),
    }
    .filter(|n| n.is_finite())
}

pub(crate) fn whole(value: &Value) -> u64 {
    // `as` przycina do zakresu.
    value
        .as_u64()
        .unwrap_or_else(|| number(value).unwrap_or(0.0) as u64)
}

pub(crate) fn count(value: &Value) -> u32 {
    u32::try_from(whole(value)).unwrap_or(u32::MAX)
}

pub(crate) fn share(value: &Value) -> f64 {
    number(value).unwrap_or(0.0).clamp(0.0, 1.0)
}

/// Nazwa węzła trafia do ścieżki zapytania.
pub(crate) fn node_name(value: &Value) -> Option<String> {
    let name = value.as_str()?;
    let ok = !name.is_empty()
        && name.len() <= 63
        && !name.starts_with('-')
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
    ok.then(|| name.to_string())
}

pub(crate) fn status(value: &Value) -> GuestStatus {
    match value.as_str() {
        Some("running") => GuestStatus::Running,
        Some("stopped") => GuestStatus::Stopped,
        _ => GuestStatus::Unknown,
    }
}

fn storage(entry: &Value) -> Option<Storage> {
    let name = clean(entry["storage"].as_str()?, MAX_NAME);
    if name.is_empty() {
        return None;
    }
    let content = entry["content"].as_str().unwrap_or_default();
    Some(Storage {
        node: node_name(&entry["node"])?,
        name,
        kind: clean(entry["plugintype"].as_str().unwrap_or_default(), MAX_SHORT),
        content: content
            .split(',')
            .map(|c| clean(c.trim(), MAX_SHORT))
            .filter(|c| !c.is_empty())
            .take(MAX_CONTENT)
            .collect(),
        used: whole(&entry["disk"]),
        total: whole(&entry["maxdisk"]),
        active: entry["status"].as_str() == Some("available"),
        shared: number(&entry["shared"]) == Some(1.0),
    })
}

/// Nazwa maszyny tak, jak na liście; bez nazwy: numer.
pub(crate) fn guest_name(value: &Value, vmid: u32) -> String {
    let name = clean(value.as_str().unwrap_or_default(), MAX_NAME);
    if name.is_empty() {
        vmid.to_string()
    } else {
        name
    }
}

fn guest(entry: &Value, kind: GuestKind) -> Option<Guest> {
    let vmid = u32::try_from(whole(&entry["vmid"]))
        .ok()
        .filter(|id| (1..=999_999_999).contains(id))?;
    let name = guest_name(&entry["name"], vmid);
    let lock = clean(entry["lock"].as_str().unwrap_or_default(), MAX_SHORT);
    Some(Guest {
        vmid,
        kind,
        node: node_name(&entry["node"])?,
        name,
        status: status(&entry["status"]),
        template: number(&entry["template"]) == Some(1.0),
        lock: (!lock.is_empty()).then_some(lock),
        cpu: share(&entry["cpu"]),
        cpus: count(&entry["maxcpu"]),
        mem: whole(&entry["mem"]),
        maxmem: whole(&entry["maxmem"]),
        maxdisk: whole(&entry["maxdisk"]),
        uptime: whole(&entry["uptime"]),
    })
}

fn node(entry: &Value) -> Option<Node> {
    Some(Node {
        name: node_name(&entry["node"])?,
        online: entry["status"].as_str() == Some("online"),
        cpu: share(&entry["cpu"]),
        maxcpu: count(&entry["maxcpu"]),
        mem: whole(&entry["mem"]),
        maxmem: whole(&entry["maxmem"]),
        disk: whole(&entry["disk"]),
        maxdisk: whole(&entry["maxdisk"]),
        uptime: whole(&entry["uptime"]),
    })
}

/// Wpisy innych rodzajów i o złym numerze lub węźle są pomijane.
pub(crate) fn resources(data: &Value) -> Result<Resources, crate::Error> {
    let mut found = Resources::default();
    for entry in data.as_array().ok_or(crate::Error::BadResponse)? {
        match entry["type"].as_str() {
            Some("qemu") => found.guests.extend(guest(entry, GuestKind::Qemu)),
            Some("lxc") => found.guests.extend(guest(entry, GuestKind::Lxc)),
            Some("node") => found.nodes.extend(node(entry)),
            Some("storage") => found.storages.extend(storage(entry)),
            _ => {}
        }
    }
    found.guests.sort_by_key(|g| g.vmid);
    found.guests.dedup_by_key(|g| g.vmid);
    found.guests.truncate(MAX_GUESTS);
    found.nodes.sort_by(|a, b| a.name.cmp(&b.name));
    found.nodes.dedup_by(|a, b| a.name == b.name);
    found.nodes.truncate(MAX_NODES);
    found
        .storages
        .sort_by(|a, b| (&a.node, &a.name).cmp(&(&b.node, &b.name)));
    found
        .storages
        .dedup_by(|a, b| a.node == b.node && a.name == b.name);
    found.storages.truncate(MAX_STORAGES);
    Ok(found)
}
