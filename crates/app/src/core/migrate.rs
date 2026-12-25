//! Przenoszenie maszyny na inny węzeł klastra: co się uda, a co nie.

use pve::{Client, GuestKind, GuestStatus, LocalVolume, MigrateMode, Migration, Storage};

use super::{Core, Res, Server, actions, invalid, lock};
use crate::types::{ManageAction, MigrateOptions, MigrateTarget};

/// Magazyny, z których Proxmox kopiuje dyski między węzłami.
const MOVABLE: [&str; 5] = ["dir", "btrfs", "zfspool", "lvm", "lvmthin"];

/// Serwer w chwili pytania.
pub(super) struct Place {
    node: String,
    kind: GuestKind,
    vmid: u32,
    /// Wszystkie węzły i czy działają.
    nodes: Vec<(String, bool)>,
    storages: Vec<Storage>,
}

/// Odczytane przeszkody.
pub(super) struct Facts {
    found: Migration,
    /// Dyski na magazynach lokalnych.
    local: Vec<LocalVolume>,
    snapshots: bool,
}

pub(super) fn mode(kind: GuestKind, running: bool) -> MigrateMode {
    match (running, kind) {
        (false, _) => MigrateMode::Offline,
        (true, GuestKind::Qemu) => MigrateMode::Online,
        (true, GuestKind::Lxc) => MigrateMode::Restart,
    }
}

impl Server {
    pub(super) fn place(&self, guest: &pve::Guest) -> Place {
        Place {
            node: guest.node.clone(),
            kind: guest.kind,
            vmid: guest.vmid,
            nodes: self
                .nodes
                .iter()
                .map(|n| (n.name.clone(), n.online))
                .collect(),
            storages: self.storages.clone(),
        }
    }
}

impl Facts {
    /// Dyski, które trzeba skopiować.
    pub(super) fn disks(&self) -> usize {
        self.local.len()
    }
}

impl Place {
    pub(super) fn facts(&self, client: &Client) -> Result<Facts, pve::Error> {
        let mut found = client.migration(&self.node, self.kind, self.vmid)?;
        let volumes = std::mem::take(&mut found.volumes);
        // Lista kontenera ma też dyski wspólne.
        let (shared, local): (Vec<_>, Vec<_>) = volumes.into_iter().partition(|v| {
            let storage = self.storage(&self.node, &v.storage);
            self.kind == GuestKind::Lxc && storage.is_none_or(|s| s.shared)
        });
        found.volumes = shared;
        let snapshots = !local.is_empty()
            && !client
                .snapshots(&self.node, self.kind, self.vmid)?
                .is_empty();
        Ok(Facts {
            found,
            local,
            snapshots,
        })
    }

    fn storage(&self, node: &str, name: &str) -> Option<&Storage> {
        self.storages
            .iter()
            .find(|s| s.node == node && s.name == name)
    }

    /// Przeszkoda bez względu na cel.
    fn stuck(&self, facts: &Facts, running: bool) -> Option<String> {
        let found = &facts.found;
        if !found.paths.is_empty() {
            return Some(i18n::tr!(
                "Dysk spoza magazynu: {}",
                "Disk outside any storage: {}",
                found.paths.join(", ")
            ));
        }
        let mut devices = found.devices.clone();
        if running {
            devices.extend(found.fixed.iter().cloned());
        }
        if !devices.is_empty() {
            return Some(i18n::tr!(
                "Urządzenia serwera: {}",
                "Host devices: {}",
                devices.join(", ")
            ));
        }
        if found.cdrom {
            return Some(i18n::tr!(
                "Płyta z magazynu lokalnego",
                "CD image on local storage"
            ));
        }
        for volume in &facts.local {
            if volume.linked {
                return Some(i18n::tr!(
                    "Klon łączony na dysku lokalnym",
                    "Linked clone on a local disk"
                ));
            }
            // Bez `Datastore.Audit` rodzaju nie widać: rozstrzygnie Proxmox.
            let Some(storage) = self.storage(&self.node, &volume.storage) else {
                continue;
            };
            let kind = storage.kind.as_str();
            if !MOVABLE.contains(&kind) {
                return Some(i18n::tr!(
                    "Dysk na magazynie {}",
                    "Disk on storage {}",
                    storage.name
                ));
            }
            let snapshots = match (self.kind, running) {
                (GuestKind::Qemu, true) => false,
                (GuestKind::Qemu, false) if volume.qcow2 => true,
                _ => matches!(kind, "zfspool" | "btrfs"),
            };
            if facts.snapshots && !snapshots {
                return Some(i18n::tr!(
                    "Snapshoty na dysku lokalnym",
                    "Snapshots on a local disk"
                ));
            }
        }
        None
    }

    /// Przeszkoda po stronie celu.
    fn closed(&self, facts: &Facts, target: &str, online: bool) -> Option<String> {
        if !online {
            return Some(i18n::tr!("Nie odpowiada", "Not responding"));
        }
        if let Some(why) = facts.found.blocked.get(target) {
            return Some(why.clone());
        }
        if !self.storages.iter().any(|s| s.node == target) {
            return None;
        }
        let content = match self.kind {
            GuestKind::Qemu => "images",
            GuestKind::Lxc => "rootdir",
        };
        facts
            .local
            .iter()
            .chain(&facts.found.volumes)
            .find(|v| {
                !self
                    .storage(target, &v.storage)
                    .is_some_and(|s| s.active && s.content.iter().any(|c| c == content))
            })
            .map(|v| i18n::tr!("Brak magazynu {}", "Missing storage {}", v.storage))
    }

    /// Odmowa przed potwierdzeniem i tuż przed wysłaniem.
    pub(super) fn check(&self, facts: &Facts, target: &str, running: bool) -> Res<()> {
        let found = self
            .nodes
            .iter()
            .find(|(name, _)| name == target && *name != self.node);
        let (_, online) =
            found.ok_or_else(|| invalid(i18n::pick("Nie ma takiego węzła", "No such node")))?;
        let why = self
            .stuck(facts, running)
            .or_else(|| self.closed(facts, target, *online));
        why.map_or(Ok(()), |why| Err(invalid(&why)))
    }
}

impl Core {
    /// Dokąd da się przenieść maszynę.
    pub fn migrate_options(&self, server_id: &str, vmid: u32) -> Res<MigrateOptions> {
        let (target, place) = {
            let state = lock(&self.state);
            let server = &state.servers[state.index(server_id)?];
            let guest = server.guests.get(&vmid).ok_or_else(actions::not_found)?;
            if let Some(error) = server.manage_refusal(guest, ManageAction::Migrate) {
                return Err(error);
            }
            (server.target()?, server.place(guest))
        };
        let client = &target.client;
        let status = target
            .gate
            .run(|| client.state(&place.node, place.kind, vmid))?;
        let running = status.status != GuestStatus::Stopped;
        let facts = target.gate.run(|| place.facts(client))?;
        let nodes = place.nodes.iter().filter(|(name, _)| *name != place.node);
        Ok(MigrateOptions {
            running,
            reason: place.stuck(&facts, running),
            nodes: nodes
                .map(|(name, online)| MigrateTarget {
                    node: name.clone(),
                    reason: place.closed(&facts, name, *online),
                })
                .collect(),
        })
    }
}
