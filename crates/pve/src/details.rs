//! Strona maszyny, sieć i zadania. Jak w `parse`: odpowiedź serwera jest niezaufana.

use std::collections::HashSet;
use std::net::IpAddr;

use serde_json::{Map, Value};

use crate::parse::{clean, count, number, share, status, whole};
use crate::{
    Bridge, Cdrom, Disk, Error, GuestConfig, GuestKind, GuestState, Hardware, HistoryPoint,
    Journal, MachineRights, ManageRights, NetDevice, PowerRights, Task, TaskLog, TaskState,
};

/// Na tyle dysków, i osobno kart.
const MAX_DEVICES: usize = 64;
const MAX_HARDWARE: usize = 256;
const MAX_POINTS: usize = 1000;
const MAX_IPS: usize = 16;
const MAX_BRIDGES: usize = 256;
pub(crate) const MAX_TASKS: usize = 100;
const MAX_SHORT: usize = 32;
const MAX_ID: usize = 128;
const MAX_TEXT: usize = 300;
/// UPID pobierania niesie nazwę pliku (do 255 znaków).
const MAX_UPID: usize = 600;
/// Jedna strona dziennika i długość linii.
pub(crate) const MAX_LOG_LINES: usize = 500;
const MAX_LINE: usize = 1000;
const MAX_JOURNAL_LINES: usize = 1000;
const MAX_CURSOR: usize = 256;
const MIB: u64 = 1 << 20;

pub(crate) fn object(data: &Value) -> Result<&Map<String, Value>, Error> {
    data.as_object().ok_or(Error::BadResponse)
}

fn array(data: &Value) -> Result<&Vec<Value>, Error> {
    data.as_array().ok_or(Error::BadResponse)
}

/// Wyczyszczony tekst; pusty to brak.
pub(crate) fn text(value: &Value, max: usize) -> Option<String> {
    Some(clean(value.as_str()?, max)).filter(|t| !t.is_empty())
}

pub(crate) fn flag(value: &Value) -> bool {
    number(value) == Some(1.0)
}

/// Wartość `klucz=` z napisu `a=1,b=2`.
pub(crate) fn property<'a>(list: &'a str, key: &str) -> Option<&'a str> {
    list.split(',')
        .find_map(|part| part.split_once('=').filter(|(k, _)| *k == key))
        .map(|(_, v)| v)
}

/// Numer z klucza `net3` dla przedrostka `net`.
pub(crate) fn index(key: &str, prefix: &str) -> Option<u32> {
    let digits = key.strip_prefix(prefix)?;
    digits
        .bytes()
        .all(|b| b.is_ascii_digit())
        .then(|| digits.parse().ok())?
}

/// `64G`, `512M`, `4T`; sama liczba to bajty.
fn size(text: &str) -> Option<u64> {
    let unit = match text.bytes().last()? {
        b'K' => 1 << 10,
        b'M' => MIB,
        b'G' => 1 << 30,
        b'T' => 1 << 40,
        _ => 1,
    };
    let digits = if unit == 1 {
        text
    } else {
        &text[..text.len() - 1]
    };
    let value: f64 = digits.parse().ok()?;
    (value.is_finite() && value >= 0.0).then_some((value * unit as f64) as u64)
}

/// `magazyn:vm-101-cloudinit` (bywa w katalogu i z rozszerzeniem). Liczy się sama nazwa
/// pliku: `cloudinit` w nazwie ISO lub magazynu nic nie znaczy.
pub(crate) fn is_cloudinit(volume: &str) -> bool {
    let file = volume.rsplit([':', '/']).next().unwrap_or_default();
    let name = file.split('.').next().unwrap_or_default();
    name == "cloudinit"
        || name
            .strip_prefix("vm-")
            .and_then(|n| n.strip_suffix("-cloudinit"))
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// Dyski i napędy CD w kolejności: rodzaj, numer.
pub(crate) fn drives(config: &Map<String, Value>, kind: GuestKind) -> Vec<(&str, &str)> {
    let prefixes: &[&str] = match kind {
        GuestKind::Qemu => &["scsi", "virtio", "sata", "ide"],
        GuestKind::Lxc => &["mp"],
    };
    let mut found = Vec::new();
    if kind == GuestKind::Lxc
        && let Some(root) = config.get("rootfs").and_then(Value::as_str)
    {
        found.push(("rootfs", root));
    }
    for prefix in prefixes {
        let mut group: Vec<_> = config
            .iter()
            .filter_map(|(key, value)| Some((index(key, prefix)?, key.as_str(), value.as_str()?)))
            .collect();
        group.sort_by_key(|g| g.0);
        found.extend(group.into_iter().map(|(_, key, value)| (key, value)));
    }
    found.truncate(MAX_DEVICES);
    found
}

fn nets(config: &Map<String, Value>) -> Vec<NetDevice> {
    let mut found: Vec<_> = config
        .iter()
        .filter_map(|(key, value)| Some((index(key, "net")?, key, value.as_str()?)))
        .collect();
    found.sort_by_key(|n| n.0);
    found.truncate(MAX_DEVICES);
    found
        .into_iter()
        .map(|(_, key, value)| NetDevice {
            key: clean(key, MAX_SHORT),
            bridge: property(value, "bridge")
                .map(|b| clean(b, MAX_SHORT))
                .filter(|b| !b.is_empty()),
            // VM: `virtio=AA:…`; LXC: `hwaddr=AA:…`.
            mac: value
                .split(',')
                .filter_map(|part| part.split_once('='))
                .map(|(_, v)| v)
                .find(|v| is_mac(v))
                .map(str::to_ascii_uppercase),
        })
        .collect()
}

fn is_mac(text: &str) -> bool {
    text.len() == 17
        && text
            .split(':')
            .all(|p| p.len() == 2 && p.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// Kolejność na liście; `usb` obejmuje też `usb0`, `usb1`…
const QEMU_HARDWARE: [&str; 38] = [
    "cpu",
    "sockets",
    "cores",
    "vcpus",
    "cpulimit",
    "cpuunits",
    "affinity",
    "numa",
    "memory",
    "balloon",
    "shares",
    "hugepages",
    "keephugepages",
    "arch",
    "bios",
    "efidisk",
    "tpmstate",
    "machine",
    "vga",
    "scsihw",
    "scsi",
    "virtio",
    "sata",
    "ide",
    "virtiofs",
    "unused",
    "net",
    "usb",
    "hostpci",
    "serial",
    "parallel",
    "audio",
    "rng",
    "watchdog",
    "ivshmem",
    "amd-sev",
    "intel-tdx",
    "smbios",
];
const LXC_HARDWARE: [&str; 11] = [
    "cores", "cpulimit", "cpuunits", "memory", "swap", "arch", "rootfs", "mp", "unused", "net",
    "dev",
];
/// Zawsze widoczne: bez wpisu Proxmox bierze wartość domyślną.
const QEMU_DEFAULTS: [&str; 5] = ["cpu", "bios", "machine", "vga", "scsihw"];
/// Opcje, dane do logowania, wolny tekst i zapis snapshotów. Wszystko inne to sprzęt, także
/// klucz, którego aplikacja nie zna.
const NOT_HARDWARE: [&str; 62] = [
    "acpi",
    "agent",
    "allow-ksm",
    "args",
    "autostart",
    "boot",
    "bootdisk",
    "cdrom",
    "cicustom",
    "cipassword",
    "citype",
    "ciupgrade",
    "ciuser",
    "cmode",
    "console",
    "debug",
    "description",
    "digest",
    "entrypoint",
    "env",
    "features",
    "freeze",
    "hookscript",
    "hostname",
    "hotplug",
    "import-working-storage",
    "ipconfig",
    "keyboard",
    "kvm",
    "localtime",
    "lock",
    "lxc",
    "meta",
    "migrate_downtime",
    "migrate_speed",
    "name",
    "nameserver",
    "onboot",
    "ostype",
    "parent",
    "pending",
    "protection",
    "reboot",
    "running-nets-host-mtu",
    "runningcpu",
    "runningmachine",
    "searchdomain",
    "snapshots",
    "snapstate",
    "snaptime",
    "spice_enhancements",
    "sshkeys",
    "startdate",
    "startup",
    "tablet",
    "tags",
    "tdf",
    "template",
    "timezone",
    "tty",
    "unprivileged",
    "vmgenid",
];
const HIDDEN: &str = "•••";

fn sensitive(text: &str) -> bool {
    let text = text.to_ascii_lowercase();
    // `pre-enrolled-keys` w `efidisk0` to nie klucz.
    ["pass", "secret", "token", "credential", "auth", "key"]
        .iter()
        .any(|word| text.contains(word))
        && text != "pre-enrolled-keys"
}

/// Wartość do pokazania; hasła i klucze (także z adresu dysku sieciowego) zakryte.
fn shown(key: &str, value: &str) -> String {
    if sensitive(key) {
        return HIDDEN.into();
    }
    let parts: Vec<String> = value
        .split(',')
        .map(|part| {
            // Ostatnie `=`: dysk bywa zapisany jako `file=rbd:pula/obraz:key=…`.
            let names = part.rsplit_once('=').map_or("", |(names, _)| names);
            let login = part.contains("://") && part.contains('@');
            if login || names.split(['=', ':']).any(sensitive) {
                let name = part.split_once('=').map_or("", |(name, _)| name);
                return format!("{name}{}{HIDDEN}", if name.is_empty() { "" } else { "=" });
            }
            part.to_string()
        })
        .collect();
    clean(&parts.join(","), MAX_TEXT)
}

/// Cały sprzęt po kolei: rodzaj, numer; nieznane na końcu.
fn hardware(config: &Map<String, Value>, kind: GuestKind) -> Vec<Hardware> {
    let (order, defaults): (&[&str], &[&str]) = match kind {
        GuestKind::Qemu => (&QEMU_HARDWARE, &QEMU_DEFAULTS),
        GuestKind::Lxc => (&LXC_HARDWARE, &[]),
    };
    let is = |key: &str, name: &str| key == name || index(key, name).is_some();
    let place = |key: &str| {
        let group = order.iter().position(|name| is(key, name));
        let group = group.unwrap_or(order.len());
        let number = order.get(group).and_then(|name| index(key, name));
        (group, number, key.to_string())
    };
    let set = config.iter().filter_map(|(key, value)| {
        if NOT_HARDWARE.iter().any(|name| is(key, name)) || key.starts_with("vmstate") {
            return None;
        }
        let value = match value {
            Value::String(text) => text.clone(),
            Value::Number(number) => number.to_string(),
            Value::Bool(on) => u8::from(*on).to_string(),
            // Surowe wpisy `lxc.*` i inne zagnieżdżone.
            _ => return None,
        };
        Some((place(key), shown(key, &value)))
    });
    let unset = defaults
        .iter()
        .filter(|name| !config.contains_key(**name))
        .map(|name| (place(name), String::new()));
    let mut found: Vec<_> = set.chain(unset).collect();
    found.sort();
    found.truncate(MAX_HARDWARE);
    found
        .into_iter()
        .map(|((_, _, key), value)| Hardware {
            key: clean(&key, MAX_SHORT),
            value,
        })
        .collect()
}

pub(crate) fn config(data: &Value, kind: GuestKind) -> Result<GuestConfig, Error> {
    let config = object(data)?;
    let get = |key: &str| config.get(key).unwrap_or(&Value::Null);
    let cores = match kind {
        GuestKind::Qemu => {
            let or_one = |v: &Value| count(v).max(1);
            or_one(get("sockets")).saturating_mul(or_one(get("cores")))
        }
        // Brak `cores` w kontenerze: bez limitu, tu 0.
        GuestKind::Lxc => count(get("cores")),
    };
    // MiB; w nowszych VM napis, także `current=N` (niepotwierdzone na serwerze).
    let memory = match get("memory").as_str() {
        Some(list) => property(list, "current")
            .or_else(|| list.split(',').next())
            .and_then(|m| m.parse().ok())
            .unwrap_or(512),
        None => number(get("memory")).map_or(512, |m| m as u64),
    };
    let agent = kind == GuestKind::Qemu
        && match get("agent").as_str() {
            Some(list) => property(list, "enabled").or_else(|| list.split(',').next()) == Some("1"),
            None => flag(get("agent")),
        };
    let mut disks = Vec::new();
    let mut cdrom = None;
    for (key, value) in drives(config, kind) {
        let volume = value
            .split(',')
            .find_map(|part| match part.split_once('=') {
                None => Some(part),
                Some(("file" | "volume", v)) => Some(v),
                Some(_) => None,
            })
            .unwrap_or_default();
        // Dysk cloud-init to ani dysk, ani napęd do wyboru obrazu.
        if is_cloudinit(volume) {
            continue;
        }
        if property(value, "media") == Some("cdrom") {
            cdrom.get_or_insert_with(|| Cdrom {
                key: clean(key, MAX_SHORT),
                // `none`: pusty; `cdrom`: napęd fizyczny serwera.
                volid: Some(clean(volume, MAX_TEXT))
                    .filter(|v| !matches!(v.as_str(), "" | "none" | "cdrom")),
            });
            continue;
        }
        // Ścieżka (dysk fizyczny, bind mount) nie ma magazynu.
        let storage = match volume.split_once(':') {
            Some((storage, _)) if !volume.starts_with('/') => clean(storage, MAX_ID),
            _ => String::new(),
        };
        disks.push(Disk {
            key: clean(key, MAX_SHORT),
            storage,
            size: property(value, "size").and_then(size),
        });
    }
    Ok(GuestConfig {
        ostype: text(get("ostype"), MAX_SHORT),
        cores,
        memory: memory.saturating_mul(MIB),
        onboot: flag(get("onboot")),
        protection: flag(get("protection")),
        agent,
        tpm: config.contains_key("tpmstate0"),
        disks,
        nets: nets(config),
        cdrom,
        hardware: hardware(config, kind),
    })
}

pub(crate) fn state(data: &Value) -> Result<GuestState, Error> {
    object(data)?;
    Ok(GuestState {
        status: status(&data["status"]),
        paused: data["qmpstatus"].as_str() == Some("paused"),
        lock: text(&data["lock"], MAX_SHORT),
        cpu: share(&data["cpu"]),
        mem: whole(&data["mem"]),
        maxmem: whole(&data["maxmem"]),
        uptime: whole(&data["uptime"]),
    })
}

/// Brak pola to brak pomiaru, nie zero. Węzeł nazywa pamięć `memused` i `memtotal`.
pub(crate) fn history(data: &Value) -> Result<Vec<HistoryPoint>, Error> {
    let bytes = |v: &Value| number(v).filter(|n| *n >= 0.0).map(|n| n as u64);
    let mut points: Vec<_> = array(data)?
        .iter()
        .filter_map(|entry| {
            Some(HistoryPoint {
                time: number(&entry["time"]).filter(|t| *t > 0.0)? as u64,
                cpu: number(&entry["cpu"]).map(|c| c.clamp(0.0, 1.0)),
                mem: bytes(&entry["mem"]).or_else(|| bytes(&entry["memused"])),
                maxmem: bytes(&entry["maxmem"]).or_else(|| bytes(&entry["memtotal"])),
            })
        })
        .collect();
    points.sort_by_key(|p| p.time);
    points.dedup_by_key(|p| p.time);
    // Zostają najnowsze.
    points.drain(..points.len().saturating_sub(MAX_POINTS));
    Ok(points)
}

/// Bez pętli zwrotnej, link-local i powtórek; najpierw IPv4.
fn addresses<'a>(found: impl Iterator<Item = &'a str>) -> Vec<String> {
    let mut ips: Vec<IpAddr> = found
        .filter_map(|text| text.split(['/', '%']).next()?.parse().ok())
        .filter(|ip| match ip {
            IpAddr::V4(v4) => {
                !(v4.is_loopback()
                    || v4.is_link_local()
                    || v4.is_unspecified()
                    || v4.is_multicast())
            }
            IpAddr::V6(v6) => {
                !(v6.is_loopback()
                    || v6.is_unicast_link_local()
                    || v6.is_unspecified()
                    || v6.is_multicast())
            }
        })
        .collect();
    // Stabilnie: kolejność kart zostaje.
    ips.sort_by_key(IpAddr::is_ipv6);
    let mut shown: Vec<String> = Vec::new();
    for ip in ips {
        let ip = ip.to_string();
        if shown.len() < MAX_IPS && !shown.contains(&ip) {
            shown.push(ip);
        }
    }
    shown
}

fn list(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

/// `agent/network-get-interfaces`: `{"result": [...]}`; `None`, gdy agent zgłosił błąd.
/// Niepotwierdzone na serwerze: kształt `result.error`.
pub(crate) fn agent_ips(data: &Value) -> Result<Option<Vec<String>>, Error> {
    match &object(data)?.get("result") {
        Some(Value::Array(cards)) => Ok(Some(addresses(
            cards
                .iter()
                .flat_map(|card| list(&card["ip-addresses"]))
                .filter_map(|a| a["ip-address"].as_str()),
        ))),
        Some(Value::Object(result)) if result.contains_key("error") => Ok(None),
        _ => Err(Error::BadResponse),
    }
}

/// `agent/get-osinfo`: `{"result": {"pretty-name": …}}`.
pub(crate) fn os_name(data: &Value) -> Option<String> {
    let result = &data["result"];
    text(&result["pretty-name"], MAX_ID).or_else(|| text(&result["name"], MAX_ID))
}

/// LXC `/interfaces`; pusta lista albo `null`: kontener nie działa (`get_interfaces` nic
/// wtedy nie zwraca).
pub(crate) fn lxc_ips(data: &Value) -> Result<Option<Vec<String>>, Error> {
    if data.is_null() {
        return Ok(None);
    }
    let cards = array(data)?;
    Ok((!cards.is_empty()).then(|| {
        addresses(cards.iter().flat_map(|card| {
            // Nowsze: `ip-addresses`; starsze: `inet` i `inet6`.
            list(&card["ip-addresses"])
                .iter()
                .filter_map(|a| a["ip-address"].as_str())
                .chain(card["inet"].as_str())
                .chain(card["inet6"].as_str())
        }))
    }))
}

pub(crate) fn bridges(data: &Value, node: &str) -> Result<Vec<Bridge>, Error> {
    let mut found: Vec<_> = array(data)?
        .iter()
        .filter_map(|entry| {
            let ports = match entry["type"].as_str()? {
                "bridge" => &entry["bridge_ports"],
                "OVSBridge" => &entry["ovs_ports"],
                _ => return None,
            };
            let address = text(&entry["cidr"], MAX_ID)
                .or_else(|| {
                    let ip = text(&entry["address"], MAX_ID)?;
                    let mask = number(&entry["netmask"]).filter(|m| *m <= 32.0)?;
                    Some(format!("{ip}/{mask}"))
                })
                .or_else(|| text(&entry["cidr6"], MAX_ID));
            Some(Bridge {
                node: node.into(),
                name: text(&entry["iface"], MAX_SHORT)?,
                ports: text(ports, MAX_TEXT).filter(|p| !p.trim().is_empty()),
                address,
                active: flag(&entry["active"]),
            })
        })
        .collect();
    found.sort_by(|a, b| a.name.cmp(&b.name));
    found.dedup_by(|a, b| a.name == b.name);
    found.truncate(MAX_BRIDGES);
    Ok(found)
}

/// Bez `status` i `endtime` albo `RUNNING`: trwa.
fn task_state(entry: &Value) -> TaskState {
    let ended = number(&entry["endtime"]).is_some();
    match text(&entry["status"], MAX_TEXT) {
        Some(s) if s == "RUNNING" => TaskState::Running,
        Some(s) => result(s),
        None if ended => unknown(),
        None => TaskState::Running,
    }
}

/// Wynik zakończonego zadania: `status` z listy albo `exitstatus`.
fn result(message: String) -> TaskState {
    match message {
        s if s == "OK" => TaskState::Ok,
        s if s.starts_with("WARNINGS:") => TaskState::Warnings { message: s },
        _ => TaskState::Failed { message },
    }
}

fn unknown() -> TaskState {
    TaskState::Failed {
        message: i18n::tr!("nieznany stan", "unknown state"),
    }
}

/// `GET N/tasks/{upid}/status`: tu `status` to `running` albo `stopped`, a wynik jest
/// w `exitstatus`.
pub(crate) fn task_status(data: &Value) -> Result<TaskState, Error> {
    object(data)?;
    match data["status"].as_str() {
        Some("running") => Ok(TaskState::Running),
        Some("stopped") => Ok(text(&data["exitstatus"], MAX_TEXT).map_or_else(unknown, result)),
        _ => Err(Error::BadResponse),
    }
}

/// `GET N/tasks/{upid}/log`: `[{"n": 1, "t": "…"}]`.
pub(crate) fn task_log(data: &Value, start: u32) -> Result<TaskLog, Error> {
    let entries = array(data)?;
    let entries = &entries[..entries.len().min(MAX_LOG_LINES)];
    // Pusty dziennik Proxmox zwraca jako jedną sztuczną linię (z kodu `dump_logfile`,
    // niepotwierdzone na serwerze). Liczona przesunęłaby `next` za pierwszą prawdziwą.
    if start == 0 && entries.len() == 1 && entries[0]["t"].as_str() == Some("no content") {
        return Ok(TaskLog {
            lines: Vec::new(),
            next: 0,
        });
    }
    Ok(TaskLog {
        lines: entries
            .iter()
            .map(|e| clean(e["t"].as_str().unwrap_or_default(), MAX_LINE))
            .collect(),
        next: start.saturating_add(u32::try_from(entries.len()).unwrap_or(u32::MAX)),
    })
}

/// Kursor journald (`s=…;i=…;b=…`). Trafia do zapytania.
pub(crate) fn is_cursor(cursor: &str) -> bool {
    cursor.starts_with("s=")
        && cursor.len() <= MAX_CURSOR
        && cursor
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'=' || b == b';')
}

/// `data` to `[kursor pierwszego, linie…, kursor ostatniego]`, a przy pustym dzienniku `[]`
/// (`mini-journalreader -j`). Po `startcursor` pierwszy kursor to `after`, bez jego linii.
///
/// `None`: tej porcji nie ma jak użyć (`success: 0` albo wpisu `after` już nie ma).
pub(crate) fn journal(json: &Value, after: Option<&str>) -> Result<Option<Journal>, Error> {
    if json
        .get("success")
        .is_some_and(|ok| number(ok) == Some(0.0))
    {
        return Ok(None);
    }
    let entries = array(&json["data"])?;
    let (first, lines, last) = match entries.as_slice() {
        [] => {
            return Ok(Some(Journal {
                reset: true,
                ..Journal::default()
            }));
        }
        [first, lines @ .., last] => (first, lines, last),
        [_] => return Err(Error::BadResponse),
    };
    let cursor = |value: &Value| {
        value
            .as_str()
            .filter(|c| is_cursor(c))
            .map(str::to_string)
            .ok_or(Error::BadResponse)
    };
    let (first, last) = (cursor(first)?, cursor(last)?);
    // Zniknął (rotacja): czytnik pominął linię, na którą trafił zamiast niego.
    if after.is_some_and(|after| after != first) {
        return Ok(None);
    }
    let skipped = lines.len().saturating_sub(MAX_JOURNAL_LINES);
    Ok(Some(Journal {
        lines: lines[skipped..]
            .iter()
            .map(|line| {
                let line = line.as_str().ok_or(Error::BadResponse)?;
                Ok(clean(&line.replace(['\n', '\t'], " "), MAX_LINE))
            })
            .collect::<Result<_, Error>>()?,
        cursor: Some(last),
        reset: after.is_none() || skipped > 0,
    }))
}

/// `UPID:węzeł:pid:pstart:start:typ:id:użytkownik:` tego węzła. Trafia do ścieżki, więc bez
/// `/ ? # %`, odstępów i znaków spoza ASCII.
pub(crate) fn is_upid(upid: &str, node: &str) -> bool {
    let parts: Vec<&str> = upid.split(':').collect();
    let hex = |p: &str| !p.is_empty() && p.bytes().all(|b| b.is_ascii_hexdigit());
    upid.len() <= MAX_UPID
        && upid
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b":.-_@!+=,~".contains(&b))
        && matches!(parts[..], ["UPID", n, pid, pstart, start, kind, _, user, ""]
            if n == node && hex(pid) && hex(pstart) && hex(start)
                && !kind.is_empty() && !user.is_empty())
}

/// Prawa do maszyn: wpis `/vms/{vmid}` (wystarcza obecność, także z 0), a bez niego
/// `/vms` lub `/` (tu liczy się dziedziczenie).
pub(crate) fn manage_rights(data: &Value) -> Result<ManageRights, Error> {
    let paths = object(data)?;
    let above = paths.get("/vms").or_else(|| paths.get("/"));
    let rights = |has: &dyn Fn(&str) -> bool| MachineRights {
        snapshot: has("VM.Snapshot"),
        rollback: has("VM.Snapshot.Rollback") || has("VM.Snapshot"),
        backup: has("VM.Backup"),
        cpu: has("VM.Config.CPU"),
        memory: has("VM.Config.Memory"),
        disk: has("VM.Config.Disk"),
        cdrom: has("VM.Config.CDROM"),
        network: has("VM.Config.Network"),
        options: has("VM.Config.Options"),
        hwtype: has("VM.Config.HWType"),
        clone: has("VM.Clone"),
        allocate: has("VM.Allocate"),
        console: has("VM.Console"),
        migrate: has("VM.Migrate"),
    };
    let inherited = rights(&|name| above.and_then(|e| e.get(name)).is_some_and(flag));
    let machines = paths
        .iter()
        .filter_map(|(path, entry)| {
            let vmid = path.strip_prefix("/vms/")?.parse().ok()?;
            Some((vmid, rights(&|name| entry.get(name).is_some())))
        })
        .collect();
    Ok(ManageRights::new(inherited, machines))
}

/// Czy token ma uprawnienie na ścieżce: liczy się najbliższy wpis; na samej ścieżce wystarcza
/// obecność, z przodka musi być dziedziczone.
pub(crate) fn permitted(paths: &Map<String, Value>, path: &str, privilege: &str) -> bool {
    let mut current = path;
    loop {
        if let Some(entry) = paths.get(current) {
            let found = entry.get(privilege);
            return match current == path {
                true => found.is_some(),
                false => found.is_some_and(flag),
            };
        }
        match current.rsplit_once('/') {
            Some(("", "")) | None => return false,
            Some(("", _)) => current = "/",
            Some((parent, _)) => current = parent,
        }
    }
}

/// Czy token ma uprawnienie gdziekolwiek pod `root` (albo odziedziczone z góry).
pub(crate) fn permitted_somewhere(paths: &Map<String, Value>, root: &str, privilege: &str) -> bool {
    permitted(paths, root, privilege)
        || paths.iter().any(|(path, entry)| {
            path.strip_prefix(root)
                .is_some_and(|rest| rest.starts_with('/'))
                && entry.get(privilege).is_some()
        })
}

/// `GET /access/permissions`: ścieżka → {uprawnienie: czy dziedziczone w dół}.
pub(crate) fn power_rights(data: &Value) -> Result<PowerRights, Error> {
    let paths = object(data)?;
    // `None`: brak uprawnienia we wpisie; `Some`: czy przechodzi niżej.
    let power = |entry: &Value| entry.get("VM.PowerMgmt").map(flag);
    // Najbliższy wpis zastępuje przodków.
    let inherited = paths.get("/vms").or_else(|| paths.get("/")).and_then(power) == Some(true);
    let machines = paths
        .iter()
        .filter_map(|(path, entry)| {
            let vmid = path.strip_prefix("/vms/")?.parse().ok()?;
            // Na samej ścieżce wystarcza obecność, także z 0.
            Some((vmid, power(entry).is_some()))
        })
        .collect();
    Ok(PowerRights::new(inherited, machines))
}

/// Od najnowszego, każde `upid` raz. Zadanie tuż po zakończeniu bywa dwa razy (także z różnym
/// `starttime`); wygrywa to z wynikiem.
pub fn unique_tasks(tasks: &mut Vec<Task>) {
    tasks.sort_by_key(|t| t.state == TaskState::Running);
    let mut seen = HashSet::new();
    tasks.retain(|t| seen.insert(t.upid.clone()));
    tasks.sort_by(|a, b| (b.start, &a.upid).cmp(&(a.start, &b.upid)));
}

pub(crate) fn tasks(data: &Value, node: &str) -> Result<Vec<Task>, Error> {
    let mut found: Vec<_> = array(data)?
        .iter()
        .filter_map(|entry| {
            let kind = text(&entry["type"], MAX_SHORT)?;
            if matches!(kind.as_str(), "vncproxy" | "vncshell" | "termproxy") {
                return None;
            }
            let state = task_state(entry);
            Some(Task {
                upid: text(&entry["upid"], MAX_UPID)?,
                node: node.into(),
                kind,
                target: text(&entry["id"], MAX_ID),
                user: text(&entry["user"], MAX_ID).unwrap_or_default(),
                start: whole(&entry["starttime"]),
                end: (state != TaskState::Running)
                    .then(|| number(&entry["endtime"]).map(|_| whole(&entry["endtime"])))
                    .flatten(),
                state,
            })
        })
        .collect();
    unique_tasks(&mut found);
    found.truncate(MAX_TASKS);
    Ok(found)
}
