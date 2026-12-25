//! Obrazy ISO, szablony LXC i tworzenie maszyn.
//!
//! Jak w `manage`: argumenty są sprawdzane przed wysłaniem (zły to `BadResponse` bez zapytania),
//! a zmiany wychodzą raz. Uprawnienia i zachowanie Proxmoxa według źródeł z git.proxmox.com;
//! niesprawdzone na żywym serwerze.

use std::fmt::Write as _;
use std::hash::{BuildHasher as _, RandomState};
use std::io::{self, Cursor, Read};

use serde_json::Value;
use zeroize::Zeroizing;

use crate::details::{self, permitted, permitted_somewhere};
use crate::manage::{check, encode, form, is_bridge, is_storage, is_vmid, list, optional, volume};
use crate::parse::{clean, number, whole};
use crate::{
    Checksum, ChecksumAlgorithm, Client, Error, GuestKind, Image, ImageKind, ImageRights,
    NewMachine, NewSystem, Password, TemplateOffer, UrlInfo, VmOs, guest_path, http, is_dns_name,
    node_path, upid,
};

const MAX_IMAGES: usize = 1000;
const MAX_TEMPLATES: usize = 2000;
const MAX_DRIVES: usize = 64;
const MAX_FILENAME: usize = 255;
const MAX_URL: usize = 2048;
const MAX_TEXT: usize = 300;
const MAX_CORES: u32 = 1024;
const MIB: u64 = 1 << 20;
const GIB: u64 = 1 << 30;

/// Rozszerzenia, które przyjmuje Proxmox (`ISO_EXT_RE_0`, `VZTMPL_EXT_RE_1`).
fn extensions(kind: ImageKind) -> &'static [&'static str] {
    match kind {
        ImageKind::Iso => &[".iso", ".img"],
        ImageKind::Vztmpl => &[".tar", ".tar.gz", ".tar.xz", ".tar.zst", ".tar.bz2"],
    }
}

/// `content` w API i katalog w `volid`.
fn content_name(kind: ImageKind) -> &'static str {
    match kind {
        ImageKind::Iso => "iso",
        ImageKind::Vztmpl => "vztmpl",
    }
}

/// Nazwa pliku, pod którą obraz przyjmie Proxmox; `None`: nie przyjmie.
///
/// Jak `normalize_content_filename`: znaki spoza `A-Za-z0-9_.-` to `_`.
pub fn image_name(kind: ImageKind, file: &str) -> Option<String> {
    let name: String = file
        .rsplit(['/', '\\'])
        .next()?
        .chars()
        .map(|c| match c {
            'A'..='Z' | 'a'..='z' | '0'..='9' | '_' | '.' | '-' => c,
            _ => '_',
        })
        .collect();
    let name = name.trim_start_matches(['.', '-']);
    let lower = name.to_ascii_lowercase();
    let known = extensions(kind)
        .iter()
        .any(|e| lower.len() > e.len() && lower.ends_with(e));
    (known && name.len() <= MAX_FILENAME).then(|| name.to_string())
}

impl Client {
    /// Obrazy jednego rodzaju na magazynie, po nazwie.
    pub fn images(&self, node: &str, storage: &str, kind: ImageKind) -> Result<Vec<Image>, Error> {
        let data = self.content(node, storage, content_name(kind))?;
        let prefix = format!("{storage}:{}/", content_name(kind));
        let mut found: Vec<_> = list(&data)?
            .iter()
            .filter_map(|entry| {
                let volid = entry["volid"].as_str()?;
                volume(volid)?;
                let name = volid.strip_prefix(&prefix).filter(|n| !n.contains('/'))?;
                Some(Image {
                    node: node.into(),
                    storage: storage.into(),
                    volid: volid.into(),
                    name: name.into(),
                    kind,
                    size: whole(&entry["size"]),
                    time: number(&entry["ctime"])
                        .filter(|t| *t > 0.0)
                        .map(|t| t as u64),
                })
            })
            .collect();
        found.sort_by(|a, b| a.name.cmp(&b.name));
        found.truncate(MAX_IMAGES);
        Ok(found)
    }

    /// Prawa dla par `(węzeł, magazyn)` z jednego odczytu; wynik w tej samej kolejności.
    pub fn image_rights(&self, storages: &[(&str, &str)]) -> Result<Vec<ImageRights>, Error> {
        check(
            storages
                .iter()
                .all(|(node, storage)| node_path(node).is_ok() && is_storage(storage)),
        )?;
        let data = self.get("/access/permissions")?;
        let paths = details::object(&data)?;
        // `download-url` i `query-url-metadata`: oba na `/` albo jedno na węźle.
        let everywhere = permitted(paths, "/", "Sys.Audit") && permitted(paths, "/", "Sys.Modify");
        Ok(storages
            .iter()
            .map(|(node, storage)| {
                let at = format!("/storage/{storage}");
                ImageRights {
                    upload: permitted(paths, &at, "Datastore.AllocateTemplate"),
                    network: everywhere
                        || permitted(paths, &format!("/nodes/{node}"), "Sys.AccessNetwork"),
                    remove: permitted(paths, &at, "Datastore.Allocate"),
                }
            })
            .collect())
    }

    /// Plik o tej nazwie już jest na magazynie. Pełna lista, bez przycinania.
    fn exists(
        &self,
        node: &str,
        storage: &str,
        kind: ImageKind,
        filename: &str,
    ) -> Result<(), Error> {
        let data = self.content(node, storage, content_name(kind))?;
        let volid = format!("{storage}:{}/{filename}", content_name(kind));
        match list(&data)?.iter().any(|e| e["volid"] == *volid) {
            true => Err(Error::Exists),
            false => Ok(()),
        }
    }

    /// Wysyła dokładnie `size` bajtów z `file` strumieniem, bez limitu na całe zapytanie;
    /// UPID. Błąd czytania przerywa wysyłanie. Istniejącego pliku nie nadpisuje (`Exists`).
    ///
    /// Proxmox sam **nadpisuje**, więc lista jest czytana tuż przed wysłaniem; plik, który
    /// pojawi się w trakcie, zostanie nadpisany. Wgrywać można tylko na węzeł, z którym
    /// klient jest połączony (Proxmox: „unable to proxy file uploads”).
    pub fn upload(
        &self,
        node: &str,
        storage: &str,
        kind: ImageKind,
        filename: &str,
        size: u64,
        file: &mut dyn Read,
    ) -> Result<String, Error> {
        let path = format!("{}/storage/{storage}/upload", node_path(node)?);
        check(is_storage(storage) && image_name(kind, filename).as_deref() == Some(filename))?;
        // Odmowa przychodzi, zanim serwer odbierze treść, i wygląda jak zerwane połączenie.
        if !self
            .image_rights(&[(node, storage)])?
            .iter()
            .all(|r| r.upload)
        {
            return Err(Error::Forbidden);
        }
        self.exists(node, storage, kind, filename)?;
        // Losowa: serwer kończy plik na pierwszym trafieniu.
        let random = || RandomState::new().hash_one(size);
        let boundary = format!("zygzak{:016x}{:016x}", random(), random());
        // Kolejność i nagłówki jak w `file_upload_multipart` z pve-http-server.
        let head = format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"content\"\r\n\r\n{}\r\n\
             --{boundary}\r\n\
             Content-Disposition: form-data; name=\"filename\"; filename=\"{filename}\"\r\n\
             Content-Type: application/octet-stream\r\n\r\n",
            content_name(kind)
        );
        let tail = format!("\r\n--{boundary}--\r\n");
        let length = (head.len() as u64)
            .checked_add(size)
            .and_then(|n| n.checked_add(tail.len() as u64))
            .ok_or(Error::BadResponse)?;
        let mut body = Cursor::new(head.into_bytes())
            .chain(Exact { file, left: size })
            .chain(Cursor::new(tail.into_bytes()));
        let data = http::stream(
            &self.uploads,
            &self.address,
            self.pinned,
            &self.token,
            &path,
            &format!("multipart/form-data; boundary={boundary}"),
            length,
            &mut body,
        )?;
        upid(&data, node)
    }

    /// Rozmiar i nazwa pliku pod adresem, sprawdzane przez serwer.
    pub fn url_info(&self, node: &str, url: &str) -> Result<UrlInfo, Error> {
        let path = node_path(node)?;
        check(is_url(url))?;
        let data = http::get_hiding(
            &self.agent,
            &self.address,
            self.pinned,
            &self.token,
            &format!("{path}/query-url-metadata?url={}", encode(url)),
            &secrets(url),
        )?;
        check(data.is_object())?;
        // Bez `Content-Disposition` Proxmox bierze koniec adresu, z parametrami.
        let filename = data["filename"]
            .as_str()
            .and_then(|n| n.split(['?', '#']).next())
            .map(|n| clean(n, MAX_FILENAME))
            .filter(|n| !n.is_empty());
        Ok(UrlInfo {
            filename,
            size: number(&data["size"]).map(|_| whole(&data["size"])),
        })
    }

    /// Serwer sam pobiera ISO; UPID. Istniejącego pliku nie nadpisuje (`Exists`).
    pub fn download_url(
        &self,
        node: &str,
        storage: &str,
        url: &str,
        filename: &str,
        checksum: Option<&Checksum>,
    ) -> Result<String, Error> {
        let path = format!("{}/storage/{storage}/download-url", node_path(node)?);
        check(
            is_storage(storage)
                && is_url(url)
                && image_name(ImageKind::Iso, filename).as_deref() == Some(filename)
                && checksum.is_none_or(is_checksum),
        )?;
        self.exists(node, storage, ImageKind::Iso, filename)?;
        let mut fields = vec![
            ("content", "iso".to_string()),
            ("filename", filename.into()),
            ("url", url.into()),
        ];
        if let Some(checksum) = checksum {
            let algorithm = match checksum.algorithm {
                ChecksumAlgorithm::Md5 => "md5",
                ChecksumAlgorithm::Sha1 => "sha1",
                ChecksumAlgorithm::Sha224 => "sha224",
                ChecksumAlgorithm::Sha256 => "sha256",
                ChecksumAlgorithm::Sha384 => "sha384",
                ChecksumAlgorithm::Sha512 => "sha512",
            };
            fields.push(("checksum", checksum.value.clone()));
            fields.push(("checksum-algorithm", algorithm.into()));
        }
        let data = self.change_hiding(&path, &form(&fields), &secrets(url))?;
        upid(&data, node)
    }

    /// Katalog szablonów LXC węzła (`aplinfo`).
    pub fn templates(&self, node: &str) -> Result<Vec<TemplateOffer>, Error> {
        let data = self.get(&format!("{}/aplinfo", node_path(node)?))?;
        let text =
            |value: &Value| Some(clean(value.as_str()?.trim(), MAX_TEXT)).filter(|t| !t.is_empty());
        let mut found: Vec<_> = list(&data)?
            .iter()
            .filter_map(|entry| {
                let template = entry["template"].as_str().filter(|t| is_template(t))?;
                Some(TemplateOffer {
                    template: template.into(),
                    version: text(&entry["version"]),
                    description: text(&entry["headline"])
                        .or_else(|| text(&entry["description"]))
                        .unwrap_or_default(),
                })
            })
            .collect();
        found.sort_by(|a, b| a.template.cmp(&b.template));
        found.truncate(MAX_TEMPLATES);
        Ok(found)
    }

    /// UPID. `aplinfo` nie przekazuje `allow_overwrite`: plik o innej sumie zostaje, a zadanie
    /// kończy się błędem.
    pub fn template_download(
        &self,
        node: &str,
        storage: &str,
        template: &str,
    ) -> Result<String, Error> {
        let path = format!("{}/aplinfo", node_path(node)?);
        check(is_storage(storage) && is_template(template))?;
        let fields = [("storage", storage.into()), ("template", template.into())];
        self.start(node, &path, &fields)
    }

    /// Tylko `iso/` i `vztmpl/`; `None`: wykonane od razu.
    pub fn image_delete(&self, node: &str, volid: &str) -> Result<Option<String>, Error> {
        let path = node_path(node)?;
        let storage = volume(volid)
            .filter(|(_, rest)| {
                rest.strip_prefix("iso/")
                    .or_else(|| rest.strip_prefix("vztmpl/"))
                    .is_some_and(|name| !name.is_empty() && !name.contains('/'))
            })
            .map(|(storage, _)| storage)
            .ok_or(Error::BadResponse)?;
        let path = format!("{path}/storage/{storage}/content/{}", encode(volid));
        optional(&self.change(&path, http::Change::Delete)?, node)
    }

    /// `volid` płyt we wszystkich napędach CD maszyny, także oczekujących. LXC: pusto.
    pub fn drives(&self, node: &str, kind: GuestKind, vmid: u32) -> Result<Vec<String>, Error> {
        let path = guest_path(node, kind, vmid)?;
        if kind == GuestKind::Lxc {
            return Ok(Vec::new());
        }
        let data = self.get(&format!("{path}/pending"))?;
        let mut found: Vec<String> = list(&data)?
            .iter()
            .filter(|entry| {
                let key = entry["key"].as_str().unwrap_or_default();
                ["ide", "sata", "scsi"]
                    .iter()
                    .any(|p| details::index(key, p).is_some())
            })
            .flat_map(|entry| [&entry["value"], &entry["pending"]])
            .filter_map(|value| {
                let value = value.as_str()?;
                value.split(',').any(|p| p == "media=cdrom").then_some(())?;
                let first = value.split(',').next()?;
                let volid = first.strip_prefix("file=").unwrap_or(first);
                volume(volid).map(|_| volid.to_string())
            })
            .collect();
        found.sort();
        found.dedup();
        found.truncate(MAX_DRIVES);
        Ok(found)
    }

    /// Czego tokenowi brakuje, żeby utworzyć maszynę tego rodzaju (pusto: może).
    ///
    /// Niepotwierdzone w źródłach: że `SDN.Use` to prawo do mostka i że CD przy tworzeniu nie
    /// wymaga `VM.Config.CDROM`.
    ///
    /// Bez `VM.PowerMgmt`, którego wymaga dopiero „Uruchom po utworzeniu”. `SDN.Use` i
    /// `Datastore.AllocateSpace` tylko, gdy token nie ma ich nigdzie.
    pub fn create_lack(&self, kind: GuestKind) -> Result<Vec<&'static str>, Error> {
        let data = self.get("/access/permissions")?;
        let paths = details::object(&data)?;
        let mut needed = vec![
            "VM.Allocate",
            "VM.Config.CPU",
            "VM.Config.Memory",
            "VM.Config.Disk",
            "VM.Config.Network",
            "VM.Config.Options",
        ];
        if kind == GuestKind::Qemu {
            needed.push("VM.Config.HWType");
        }
        // Nowa maszyna to `/vms/{vmid}` bez własnego wpisu: liczy się tylko to, co dziedziczy.
        needed.retain(|p| !permitted(paths, "/vms/new", p));
        for (root, privilege) in [("/storage", "Datastore.AllocateSpace"), ("/sdn", "SDN.Use")] {
            if !permitted_somewhere(paths, root, privilege) {
                needed.push(privilege);
            }
        }
        Ok(needed)
    }

    /// `POST N/qemu` lub `N/lxc` pod numerem `vmid`, bez `force`; UPID. Nigdy nie ponawiane.
    /// LXC wymaga hasła, VM go nie przyjmuje. Treść błędu bez hasła.
    pub fn create(
        &self,
        node: &str,
        vmid: u32,
        machine: &NewMachine,
        password: Option<&Password>,
    ) -> Result<String, Error> {
        let lxc = matches!(machine.system, NewSystem::Lxc { .. });
        if lxc != password.is_some() {
            return Err(Error::BadPassword);
        }
        let path = format!("{}/{}", node_path(node)?, if lxc { "lxc" } else { "qemu" });
        check(is_vmid(vmid) && valid_machine(machine))?;
        let fields = machine_fields(vmid, machine);
        let plain = form(&fields);
        let Some(password) = password else {
            let data = self.change(&path, http::Change::Post(&plain))?;
            return upid(&data, node);
        };
        let secret = password.expose();
        // Pojemność z góry: powiększanie zostawiłoby kopie hasła w pamięci.
        let mut encoded = Zeroizing::new(String::with_capacity(secret.len() * 3));
        for byte in secret.bytes() {
            if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
                encoded.push(char::from(byte));
            } else {
                // Zapis do `String` się nie myli.
                let _ = write!(encoded, "%{byte:02X}");
            }
        }
        let mut body = Zeroizing::new(String::with_capacity(plain.len() + encoded.len() + 16));
        body.push_str(&plain);
        body.push_str("&password=");
        body.push_str(&encoded);
        // Jak w treści błędu: bez znaków niewidocznych i brzegowych spacji.
        let shown = Zeroizing::new(clean(secret, usize::MAX));
        let data = self.change_hiding(&path, &body, &[shown.trim(), &encoded])?;
        upid(&data, node)
    }

    /// POST, z którego błędu nie wolno powtórzyć `hide`.
    fn change_hiding(&self, path: &str, body: &str, hide: &[&str]) -> Result<Value, Error> {
        http::change(
            &self.actions,
            &self.address,
            self.pinned,
            &self.token,
            path,
            http::Change::Post(body),
            hide,
        )
    }
}

/// Dokładnie `left` bajtów; krótszy plik to błąd, więc końcówka formularza nie wychodzi.
struct Exact<'a> {
    file: &'a mut dyn Read,
    left: u64,
}

impl Read for Exact<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let most = buffer
            .len()
            .min(usize::try_from(self.left).unwrap_or(usize::MAX));
        if most == 0 {
            return Ok(0);
        }
        let read = self.file.read(&mut buffer[..most])?;
        if read == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        self.left -= read as u64;
        Ok(read)
    }
}

/// `http(s)://host…`, bez spacji i znaków sterujących.
pub fn is_url(url: &str) -> bool {
    url.len() <= MAX_URL
        && url
            .strip_prefix("https://")
            .or_else(|| url.strip_prefix("http://"))
            .is_some_and(|rest| !rest.is_empty() && !rest.starts_with('/'))
        && !url.contains(char::is_whitespace)
        && clean(url, usize::MAX) == url
}

/// Czego z adresu nie może być w treści błędu: całość, dane logowania i parametry.
fn secrets(url: &str) -> Vec<&str> {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let user = authority.rsplit_once('@').map(|(user, _)| user);
    let password = user.and_then(|u| u.split_once(':')).map(|(_, p)| p);
    let query = url.split_once('?').map(|(_, query)| query);
    [Some(url), user, password, query]
        .into_iter()
        .flatten()
        .filter(|part| !part.is_empty())
        .collect()
}

pub fn is_checksum(checksum: &Checksum) -> bool {
    let digits = match checksum.algorithm {
        ChecksumAlgorithm::Md5 => 32,
        ChecksumAlgorithm::Sha1 => 40,
        ChecksumAlgorithm::Sha224 => 56,
        ChecksumAlgorithm::Sha256 => 64,
        ChecksumAlgorithm::Sha384 => 96,
        ChecksumAlgorithm::Sha512 => 128,
    };
    checksum.value.len() == digits && checksum.value.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Nazwa pliku z katalogu szablonów (bywa z `+`).
pub fn is_template(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_FILENAME
        && !name.starts_with(['.', '-'])
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_.-+~".contains(&b))
}

/// `volid` z podanego katalogu (`iso/`, `vztmpl/`).
fn is_volume(volid: &str, directory: &str) -> bool {
    volume(volid).is_some_and(|(_, rest)| rest.starts_with(directory))
}

pub fn valid_machine(machine: &NewMachine) -> bool {
    let system = match &machine.system {
        NewSystem::Qemu { iso, drivers, .. } => [iso, drivers]
            .into_iter()
            .flatten()
            .all(|v| is_volume(v, "iso/")),
        NewSystem::Lxc { template } => is_volume(template, "vztmpl/"),
    };
    system
        && is_dns_name(&machine.name)
        && (1..=MAX_CORES).contains(&machine.cores)
        && (16 * MIB..=1 << 50).contains(&machine.memory)
        && (1..=1 << 50).contains(&machine.disk)
        && is_storage(&machine.storage)
        && is_bridge(&machine.bridge)
}

/// Pola formularza (bez hasła). Nowy dysk to `magazyn:GiB`, w górę do pełnego.
fn machine_fields(vmid: u32, machine: &NewMachine) -> Vec<(&'static str, String)> {
    let NewMachine {
        storage, bridge, ..
    } = machine;
    let size = machine.disk.div_ceil(GIB);
    let mut fields = vec![
        ("vmid", vmid.to_string()),
        ("cores", machine.cores.to_string()),
        ("memory", (machine.memory / MIB).to_string()),
    ];
    match &machine.system {
        NewSystem::Lxc { template } => fields.extend([
            ("hostname", machine.name.clone()),
            ("ostemplate", template.clone()),
            ("rootfs", format!("{storage}:{size}")),
            ("swap", "512".into()),
            (
                "net0",
                format!("name=eth0,bridge={bridge},firewall=1,ip=dhcp,type=veth"),
            ),
            ("unprivileged", "1".into()),
        ]),
        NewSystem::Qemu {
            os,
            iso,
            tpm,
            drivers,
        } => {
            // Instalator Windows bez sterowników VirtIO nie widzi dysku ani karty VirtIO.
            let plain = *os == VmOs::Win11 && drivers.is_none();
            let (disk, card) = match plain {
                true => ("sata0", "e1000"),
                false => ("scsi0", "virtio"),
            };
            let os = match os {
                VmOs::Win11 => "win11",
                VmOs::L26 => "l26",
            };
            fields.extend([
                ("name", machine.name.clone()),
                ("ostype", os.into()),
                ("sockets", "1".into()),
                // Jak w kreatorze Proxmoxa. Niepotwierdzone w źródłach: domyślny `kvm64` to za
                // mało dla Windows 11.
                ("cpu", "x86-64-v2-AES".into()),
                ("agent", "1".into()),
                (disk, format!("{storage}:{size}")),
                ("net0", format!("{card},bridge={bridge},firewall=1")),
            ]);
            if !plain {
                fields.push(("scsihw", "virtio-scsi-single".into()));
            }
            let mut boot = format!("order={disk}");
            if let Some(iso) = iso {
                fields.push(("ide2", format!("{iso},media=cdrom")));
                boot.push_str(";ide2");
            }
            if let Some(drivers) = drivers {
                fields.push(("ide0", format!("{drivers},media=cdrom")));
            }
            fields.push(("boot", boot));
            if *tpm {
                fields.extend([
                    ("bios", "ovmf".into()),
                    ("machine", "q35".into()),
                    (
                        "efidisk0",
                        format!("{storage}:1,efitype=4m,pre-enrolled-keys=1"),
                    ),
                    ("tpmstate0", format!("{storage}:1,version=v2.0")),
                ]);
            }
        }
    }
    if machine.start {
        fields.push(("start", "1".into()));
    }
    fields
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_the_server_accepts() {
        let iso = |file| image_name(ImageKind::Iso, file);
        assert_eq!(
            iso("/tmp/Win 11 (pl).ISO").as_deref(),
            Some("Win_11__pl_.ISO")
        );
        assert_eq!(iso(r"C:\obrazy\żuk.img").as_deref(), Some("_uk.img"));
        assert_eq!(iso(".-x.iso").as_deref(), Some("x.iso"));
        for bad in ["", "x", ".iso", "x.iso.zip", "x.tar", &"a".repeat(300)] {
            assert_eq!(iso(bad), None, "{bad}");
        }
        for good in ["a.tar", "a.tar.zst", "a.tar.GZ"] {
            assert!(image_name(ImageKind::Vztmpl, good).is_some(), "{good}");
        }
        assert_eq!(image_name(ImageKind::Vztmpl, "a.tar.zip"), None);
        assert_eq!(image_name(ImageKind::Vztmpl, "a.iso"), None);
    }
}
