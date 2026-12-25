//! Zapasowe adresy: gdy adres serwera milczy, pętla łączy się z innym węzłem klastra.
//!
//! Adresy i odciski węzłów pochodzą tylko z przypiętego, uwierzytelnionego połączenia i leżą
//! w konfiguracji z podpisem kluczem z tokenu. Token wychodzi dopiero po sprawdzeniu odcisku.
//! Zmienia się tylko `Server::client`: generacja, zadania i potwierdzenia zostają, a żadna
//! zmiana (POST, PUT, DELETE) nie jest ponawiana.

use std::collections::BTreeSet;
use std::net::{SocketAddr, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use pve::{Address, Client, Error, Resources};

use super::{Core, Info, Server, lock, poll};
use crate::config::{Cluster, Peer};
use crate::secrets;
use crate::types::{CmdError, LogLevel};

/// Zapytań naraz o różne węzły.
const READERS: usize = 4;
/// Tyle czeka się na samo połączenie TCP z zapasowym węzłem.
const KNOCK: Duration = Duration::from_secs(2);

/// `work` dla każdej pozycji, po [`READERS`] naraz; wyniki w kolejności `items`.
pub(super) fn each<T: Sync, R: Send>(items: &[T], work: impl Fn(&T) -> R + Sync) -> Vec<R> {
    if let [only] = items {
        return vec![work(only)];
    }
    let found = Mutex::new(Vec::with_capacity(items.len()));
    let queue = Mutex::new(items.iter().enumerate());
    let next = || lock(&queue).next();
    std::thread::scope(|scope| {
        for _ in 0..items.len().min(READERS) {
            scope.spawn(|| {
                while let Some((i, item)) = next() {
                    let result = work(item);
                    lock(&found).push((i, result));
                }
            });
        }
    });
    let mut found = found.into_inner().unwrap_or_else(|e| e.into_inner());
    found.sort_by_key(|(i, _)| *i);
    found.into_iter().map(|(_, result)| result).collect()
}

impl Cluster {
    /// Zapasowy adres węzła.
    pub(super) fn address(&self, node: &str) -> Option<Address> {
        self.nodes
            .iter()
            .find(|n| n.name == node)?
            .address
            .parse()
            .ok()
    }
}

/// Połączenie wybrane po awarii i wynik odpytania.
pub(super) struct Found {
    pub client: Arc<Client>,
    /// `true`: inny węzeł niż spod adresu serwera.
    pub away: bool,
    pub result: Result<Resources, Error>,
}

/// Węzły, które przyjmują połączenie TCP; nic nie jest wysyłane.
fn answering(peers: Vec<Peer>) -> Vec<(Peer, Address)> {
    let peers: Vec<(Peer, Address)> = peers
        .into_iter()
        .filter_map(|peer| {
            let address = peer.address.parse().ok()?;
            Some((peer, address))
        })
        .collect();
    std::thread::scope(|scope| {
        let knocks: Vec<_> = peers
            .into_iter()
            .map(|(peer, address)| {
                scope.spawn(move || {
                    let ip = address.host.parse().ok()?;
                    let at = SocketAddr::new(ip, address.port);
                    TcpStream::connect_timeout(&at, KNOCK).ok()?;
                    Some((peer, address))
                })
            })
            .collect();
        knocks
            .into_iter()
            .filter_map(|k| k.join().ok().flatten())
            .collect()
    })
}

impl Core {
    /// Po utracie `failed`: najpierw adres serwera, potem pozostałe węzły. Bez skutku wraca
    /// klient adresu serwera i `result`. `None`: pętla nieaktualna.
    pub(super) fn fail_over(
        &self,
        id: &str,
        generation: u64,
        failed: &Arc<Client>,
        info: &mut Option<Info>,
        result: Result<Resources, Error>,
    ) -> Option<Found> {
        let (address, pinned, via, cluster) = {
            let mut state = lock(&self.state);
            let (_, server) = Core::current(&mut state, id, generation)?;
            (
                server.address.clone(),
                server.pinned,
                server.via.clone(),
                server.cluster.clone(),
            )
        };
        let mut primary = Arc::clone(failed);
        if via.is_some() {
            primary = Arc::new(failed.elsewhere(address.clone(), pinned).ok()?);
            let result = poll(&primary, info);
            // Zmieniony certyfikat zatrzymuje połączenie, także gdy inne węzły działają.
            if matches!(
                result,
                Ok(_) | Err(Error::CertChanged { .. } | Error::Unauthorized)
            ) {
                self.connect(id, generation, &primary, None)?;
                return Some(Found {
                    client: primary,
                    away: false,
                    result,
                });
            }
        }
        let token = failed.token().expose();
        let peers = cluster
            .filter(|c| secrets::sealed(token, id, &address, pinned, c))
            .map(|c| c.nodes)
            .unwrap_or_default();
        let peers = peers
            .into_iter()
            .filter(|p| Some(&p.name) != via.as_ref())
            .collect();
        for (peer, address) in answering(peers) {
            let Ok(client) = failed.elsewhere(address, peer.fingerprint) else {
                continue;
            };
            *info = None;
            let result = poll(&client, info);
            let what = i18n::tr!("Węzeł {}", "Node {}", peer.name);
            if let Err(error @ Error::CertChanged { .. }) = &result {
                let refused: Result<(), CmdError> = Err(error.clone().into());
                let _ = self.logged(&what, Some(id), refused);
            }
            if result.is_ok() {
                let client = Arc::new(client);
                self.connect(id, generation, &client, Some(peer.name))?;
                return Some(Found {
                    client,
                    away: true,
                    result,
                });
            }
        }
        *info = None;
        self.connect(id, generation, &primary, None)?;
        let result = match result {
            // Odcisk innego węzła nie może stanąć do przypięcia przy adresie serwera.
            Err(Error::CertChanged { .. }) if via.is_some() => Err(Error::Unreachable(i18n::tr!(
                "żaden węzeł nie odpowiada",
                "no node is responding"
            ))),
            other => other,
        };
        Some(Found {
            client: primary,
            away: false,
            result,
        })
    }

    fn connect(
        &self,
        id: &str,
        generation: u64,
        client: &Arc<Client>,
        via: Option<String>,
    ) -> Option<()> {
        let mut state = lock(&self.state);
        let (i, server) = Core::current(&mut state, id, generation)?;
        server.client = Some(Arc::clone(client));
        if server.via == via {
            return Some(());
        }
        let message = match &via {
            Some(node) => i18n::tr!(
                "Połączono przez węzeł {node}",
                "Connected through node {node}"
            ),
            None => i18n::tr!("Powrót do adresu serwera", "Back to the server address"),
        };
        server.via = via;
        self.log(LogLevel::Warn, Some(&server.name), &message);
        self.publish_status(&mut state, i);
        Some(())
    }

    /// Adresy i certyfikaty węzłów: po zmianie listy działających i co `nodes_ttl`. W tle,
    /// żeby milczący węzeł nie wstrzymywał odpytywania.
    pub(super) fn learn_nodes(self: &Arc<Self>, client: &Arc<Client>, id: &str, generation: u64) {
        {
            let mut state = lock(&self.state);
            let Some((_, server)) = Core::current(&mut state, id, generation) else {
                return;
            };
            if server.nodes.len() < 2 && server.cluster.is_none() {
                return;
            }
            let up: BTreeSet<String> = server
                .nodes
                .iter()
                .filter(|n| n.online)
                .map(|n| n.name.clone())
                .collect();
            let fresh = server
                .learned
                .as_ref()
                .is_some_and(|(seen, at)| *seen == up && at.elapsed() < self.timing.nodes_ttl);
            if fresh {
                return;
            }
            server.learned = Some((up, Instant::now()));
        }
        let (core, client, id) = (Arc::clone(self), Arc::clone(client), id.to_string());
        std::thread::spawn(move || core.learn(&client, &id, generation));
    }

    /// Wynik z połączenia, które już nie obowiązuje, przepada: `via` mówi o innym węźle.
    pub(super) fn learn(&self, client: &Arc<Client>, id: &str, generation: u64) {
        // Bez `Sys.Audit` na `/`: bez zapasowych adresów.
        let Ok(members) = client.members() else {
            return;
        };
        let prints = each(&members, |m| {
            m.online.then(|| client.node_certificate(&m.name).ok())?
        });

        let _admin = lock(&self.admin);
        let token = client.token().expose();
        let (entries, i, cluster) = {
            let mut state = lock(&self.state);
            let Some((i, server)) = Core::current(&mut state, id, generation) else {
                return;
            };
            let current = server.client.as_ref();
            if !current.is_some_and(|c| Arc::ptr_eq(c, client)) {
                // Od nowa przy następnym odpytaniu.
                server.learned = None;
                return;
            }
            let old = server.known_cluster(token);
            let home = match &server.via {
                None => members.iter().find(|m| m.local).map(|m| m.name.clone()),
                Some(_) => old.map(|c| c.home.clone()),
            };
            let port = server.address.port;
            let cluster = home.filter(|_| members.len() > 1).map(|home| {
                let nodes = members
                    .iter()
                    .zip(prints)
                    .filter(|(m, _)| m.name != home)
                    .filter_map(|(m, print)| {
                        // Wyłączony węzeł: to, co było wiadomo.
                        let before = old.and_then(|c| c.nodes.iter().find(|n| n.name == m.name));
                        let host = m.ip?.to_string();
                        Some(Peer {
                            name: m.name.clone(),
                            address: Address { host, port }.to_string(),
                            fingerprint: print.or(before.map(|n| n.fingerprint))?,
                        })
                    })
                    .collect();
                let mut cluster = Cluster {
                    home,
                    nodes,
                    seal: String::new(),
                };
                cluster.seal = secrets::sign(token, id, &server.address, server.pinned, &cluster);
                cluster
            });
            if server.cluster == cluster {
                return;
            }
            let mut entries = state.entries();
            entries[i].cluster.clone_from(&cluster);
            (entries, i, cluster)
        };
        if let Err(error) = self.save(entries, None) {
            self.log(LogLevel::Error, None, error.message());
            return;
        }
        // Pod `admin` lista serwerów się nie zmienia, więc `i` jest aktualne.
        lock(&self.state).servers[i].cluster = cluster;
    }
}

impl Server {
    /// Zapasowe adresy z poprawnym podpisem.
    pub(super) fn known_cluster(&self, token: &str) -> Option<&Cluster> {
        let cluster = self.cluster.as_ref()?;
        secrets::sealed(token, &self.id, &self.address, self.pinned, cluster).then_some(cluster)
    }
}
