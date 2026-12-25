<p align="center">
  <img src="docs/img/icon.svg" alt="Logo RustyPVE" width="88" height="88">
</p>

<h1 align="center">RustyPVE</h1>

<p align="center"><strong>Proxmox w natywnym oknie.</strong><br>Lekka aplikacja do serwerów Proxmox VE na Linuksa, Windowsa i macOS.</p>

<p align="center">
  <a href="https://github.com/MrBBKJ/rustypve/releases/latest"><strong>Pobierz</strong></a> ·
  <a href="#pierwsze-połączenie">Pierwsze połączenie</a> ·
  <a href="#token-api">Token API</a> ·
  <a href="CHANGELOG.md">Zmiany</a> ·
  <a href="README.en.md">English</a>
</p>

<p align="center">
  <a href="Cargo.toml"><img src="https://img.shields.io/badge/Built_with-Rust-ef8535" alt="Built with Rust"></a>
  <a href="#instalacja"><img src="https://img.shields.io/badge/Linux_%C2%B7_macOS_%C2%B7_Windows-24292f" alt="Linux, macOS i Windows"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/Licencja-GPL--3.0-ef8535" alt="Licencja GPL-3.0"></a>
</p>

RustyPVE pokazuje w jednym oknie maszyny z wielu niezależnych serwerów i klastrów Proxmox VE. Jest napisana w Ruście ([Tauri 2](https://tauri.app)) i [Svelte 5](https://svelte.dev). Łączy się z serwerami wprost przez API: bez własnego serwera i bez instalowania czegokolwiek na Proxmoxie. Interfejs po polsku i angielsku, do przełączenia w „O programie”.

**Potrzebny jest token API** serwera Proxmox VE. Aplikacja nie pyta o hasło do Proxmoxa.

<picture>
  <source media="(prefers-color-scheme: light)" srcset="docs/img/ekrany-jasny.png">
  <img src="docs/img/ekrany-ciemny.png" alt="Maszyny z trzech serwerów z podglądem ekranów">
</picture>

[Funkcje](#twoje-serwery-na-pulpicie) · [Instalacja](#instalacja) · [Pierwsze połączenie](#pierwsze-połączenie) · [Konsola](#konsola-i-terminal) · [Klaster](#klaster) · [Bezpieczeństwo](#bezpieczeństwo) · [Pomoc](#pomoc)

> **Wersja 0.1.0 to pierwsze wydanie.** Testy automatyczne działają na atrapie serwera Proxmox. Klaster oraz Windows i macOS nie były sprawdzane na żywo. Zmiany na ważnych maszynach wypróbuj najpierw na testowej.

## Twoje serwery na pulpicie

| Funkcja | Co możesz zrobić |
|---|---|
| **Maszyny** | Przeglądać listę albo podgląd ekranów, filtrować, szukać (Ctrl K), zaznaczać wiele naraz i śledzić procesor oraz pamięć z ostatniej godziny. |
| **Zasilanie** | Uruchamiać, wyłączać, restartować, wymuszać zatrzymanie, wstrzymywać i wznawiać. |
| **Konsola i SSH** | Otwierać ekran maszyny wirtualnej, terminal kontenera, SSH do maszyn i węzłów oraz pulpit zdalny. |
| **Snapshoty i kopie** | Tworzyć, przywracać i usuwać, ustawiać harmonogram kopii. |
| **Sprzęt i opcje** | Zmieniać procesor, pamięć, sieć, napęd CD, TPM, autostart i blokadę usunięcia, powiększać dyski. |
| **Nowe maszyny** | Tworzyć z ISO albo szablonu LXC, klonować i zamieniać w szablon. |
| **Obrazy** | Wysyłać z komputera, pobierać przez serwer z adresu lub z katalogu szablonów. |
| **Klaster** | Widzieć węzły w grupach, przenosić maszyny i łączyć się przez inny węzeł, gdy główny adres nie odpowiada. |
| **Serwer** | Zaglądać do magazynów, mostków sieciowych, zadań i dziennika systemowego, aktualizować przez SSH. |

<picture>
  <source media="(prefers-color-scheme: light)" srcset="docs/img/lista-jasny.png">
  <img src="docs/img/lista-ciemny.png" alt="Lista maszyn z wykresami serwerów">
</picture>

## Instalacja

Pobierz paczkę ze strony [wydań](https://github.com/MrBBKJ/rustypve/releases/latest). Sumy plików są w `SHA256SUMS`.

| System | Plik |
|---|---|
| Debian, Ubuntu | `rustypve_*_amd64.deb` |
| Fedora, openSUSE | `rustypve-*.x86_64.rpm` |
| Inny Linux | `rustypve_*_amd64.AppImage` |
| Arch Linux | `PKGBUILD`, potem `makepkg -si` |
| Windows 10 i 11 | `RustyPVE_*_x64-setup.exe` |
| macOS, Apple Silicon | `RustyPVE_*_aarch64.dmg` |

Paczki dla Linuksa powstają na Ubuntu 24.04, więc starsze systemy mogą ich nie uruchomić. Paczki nie są podpisane:

- **Windows:** w oknie SmartScreen wybierz *Więcej informacji*, potem *Uruchom mimo to*.
- **macOS:** po pierwszej próbie otwarcia wybierz *Otwórz mimo to* w Ustawieniach systemowych, Prywatność i ochrona.

## Pierwsze połączenie

1. Uruchom RustyPVE i wybierz **Dodaj serwer**.
2. Utwórz token w powłoce węzła (*Shell* w panelu Proxmoxa). Okno pokazuje [gotowe komendy](#token-api).
3. Wpisz adres serwera i token.
4. Sprawdź odcisk certyfikatu i go zaakceptuj.

Kolejne serwery dodajesz tak samo.

<p align="center">
  <img src="docs/img/dodaj-ciemny.png" alt="Okno dodawania serwera" width="640">
</p>

## Konsola i terminal

Ekran maszyny wirtualnej (VNC) i terminal kontenera działają przez Proxmoxa, z Ctrl+Alt+Del, wklejaniem tekstu i zrzutem ekranu. SSH ma wbudowany terminal. Pulpit zdalny otwiera program z systemu: w Windows wbudowany, w macOS Windows App, w Linuksie FreeRDP 3 lub Remmina. SSH i RDP łączą się prosto z adresem maszyny, więc komputer musi mieć do niej drogę.

![Terminal kontenera i jego stan](docs/img/terminal-ciemny.png)

## Klaster

Każdy węzeł ma własną grupę i wykresy. Maszyny można przenosić między węzłami, a gdy główny adres nie odpowiada, aplikacja łączy się przez inny węzeł.

![Węzły klastra w grupach](docs/img/klaster-ciemny.png)

## Token API

**Tylko podgląd**, bez konsoli i zmian:

```sh
pveum user add rustypve@pve
pveum acl modify / --users rustypve@pve --roles PVEAuditor
pveum user token add rustypve@pve app
pveum acl modify / --tokens 'rustypve@pve!app' --roles PVEAuditor
```

**Pełne**, PVE 9:

```sh
pveum user add rustypve@pve
pveum role add RustyPVE --privs "VM.Audit VM.Console VM.PowerMgmt VM.Snapshot VM.Snapshot.Rollback VM.Backup VM.Clone VM.Allocate VM.Migrate VM.Config.CPU VM.Config.Memory VM.Config.Disk VM.Config.CDROM VM.Config.Network VM.Config.Options VM.Config.HWType VM.GuestAgent.Audit Sys.Audit Sys.Syslog Sys.Modify Sys.AccessNetwork Datastore.Audit Datastore.AllocateSpace Datastore.AllocateTemplate Datastore.Allocate SDN.Audit SDN.Use"
pveum acl modify / --users rustypve@pve --roles RustyPVE
pveum user token add rustypve@pve app
pveum acl modify / --tokens 'rustypve@pve!app' --roles RustyPVE
```

Token wpisuje się jako `rustypve@pve!app=sekret`. Uprawnienia trzeba nadać i użytkownikowi, i tokenowi. Komendy dla PVE 8 pokazuje okno „Dodaj serwer”.

<details>
<summary><strong>Do czego służy każde uprawnienie</strong></summary>

| Uprawnienie | Do czego |
|---|---|
| `VM.Audit`, `Sys.Audit`, `Datastore.Audit`, `SDN.Audit`, `VM.GuestAgent.Audit` (PVE 8: `VM.Monitor`) | Podgląd; tylko te są wymagane przy dodawaniu serwera |
| `Sys.Syslog` | Dziennik systemowy serwera |
| `VM.PowerMgmt` | Zasilanie |
| `VM.Console` | Konsola, terminal kontenera, podgląd ekranów |
| `VM.Snapshot`, `VM.Snapshot.Rollback`, `VM.Backup` | Snapshoty i kopie |
| `VM.Config.*`, `SDN.Use` | Sprzęt i opcje |
| `VM.Allocate`, `VM.Clone`, `VM.Migrate` | Nowe maszyny, usuwanie, szablony, klony, przenoszenie |
| `Datastore.AllocateSpace` | Dyski i kopie |
| `Datastore.AllocateTemplate`, `Sys.AccessNetwork` | Wysyłanie i pobieranie obrazów |
| `Datastore.Allocate` | Usuwanie obrazów, zadania kopii. Mocne: pozwala też usuwać dane z magazynu |
| `Sys.Modify` | Mostki sieciowe, harmonogram kopii. Mocne |

</details>

Akcje, na które brakuje uprawnień, są wyszarzone.

## Bezpieczeństwo

- Token i dane SSH leżą w pęku kluczy systemu: Secret Service na Linuksie, Poświadczenia na Windows, Pęk kluczy na macOS. Bez działającego pęku token jest tylko w pamięci, do zamknięcia programu.
- Certyfikat serwera jest przypięty. Token wychodzi dopiero po akceptacji odcisku, a inny certyfikat zatrzymuje połączenie do Twojej decyzji. Klucze hostów SSH są przypinane tak samo.
- Wyłączenie, restart, przywracanie, usuwanie i przenoszenie wymagają potwierdzenia.
- Program nie wysyła telemetrii. Poza Twoimi serwerami łączy się tylko z GitHubem, i tylko po kliknięciu „Sprawdź aktualizacje”.

Zgłaszanie błędów bezpieczeństwa: [SECURITY.md](SECURITY.md).

## Pomoc

| Chcesz… | Zajrzyj do |
|---|---|
| Dodać pierwszy serwer | [Pierwsze połączenie](#pierwsze-połączenie) |
| Nadać uprawnienia | [Token API](#token-api) |
| Sprawdzić, co się zmieniło | [CHANGELOG.md](CHANGELOG.md) |
| Zgłosić błąd lub pomysł | [Issues](https://github.com/MrBBKJ/rustypve/issues) |
| Zgłosić lukę bezpieczeństwa | [SECURITY.md](SECURITY.md) |

## Budowanie i rozwój

Potrzebne: aktualny stabilny Rust, Node.js 24 i [zależności Tauri 2](https://v2.tauri.app/start/prerequisites/) dla Twojego systemu.

```sh
git clone https://github.com/MrBBKJ/rustypve
cd rustypve
npm ci
npm run tauri -- build --bundles deb    # rpm, appimage, nsis, dmg
```

Wynik jest w `target/release/bundle/`. „Sprawdź aktualizacje” działa, gdy przy budowaniu ustawiono `ZYGZAK_REPO=właściciel/repozytorium`.

Interfejs można obejrzeć bez serwera Proxmox, na danych atrapy (z nich pochodzą zrzuty na tej stronie):

```sh
npm run dev
```

Praca nad kodem:

```sh
npm run tauri dev                       # aplikacja
npm run check && npm run test:ui        # interfejs
npm run build && cargo test --workspace # Rust; najpierw interfejs, bo Tauri go wkompilowuje
```

| Katalog | Zawartość |
|---|---|
| `crates/pve` | klient API Proxmoxa i atrapa serwera |
| `crates/console` | VNC, terminal, SSH, uruchamianie RDP |
| `crates/app` | aplikacja Tauri |
| `ui` | interfejs |
| `vendor/vnc-rs` | zmieniona kopia biblioteki, [lista zmian](vendor/vnc-rs/MUGS.md) |

## Podziękowania

RustyPVE korzysta z [Tauri](https://tauri.app), [Svelte](https://svelte.dev), [uPlot](https://github.com/leeoniya/uPlot), [xterm.js](https://xtermjs.org), [russh](https://github.com/Eugeny/russh), [vnc-rs](https://github.com/HsuJv/vnc-rs) oraz fontów Work Sans i Bricolage Grotesque.

RustyPVE to projekt niezależny, niezwiązany z Proxmox Server Solutions GmbH. Proxmox to znak towarowy tej firmy.

Licencja: [GPL-3.0](LICENSE). Części na własnych licencjach: `vendor/vnc-rs`, `crates/pve` i `crates/console` (MIT lub Apache 2.0), fonty (SIL OFL 1.1).
