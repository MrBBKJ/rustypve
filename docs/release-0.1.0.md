Pierwsze wydanie RustyPVE, aplikacji okienkowej do serwerów Proxmox VE na Linuksa, Windowsa i macOS. Interfejs jest po polsku.

**Co jest**

- Maszyny z wielu serwerów i klastrów w jednym oknie, z podglądem ekranów
- Zasilanie, konsola VNC, terminal kontenera, SSH, otwieranie pulpitu zdalnego
- Snapshoty, kopie i ich harmonogram
- Sprzęt i opcje, nowe maszyny, klony, szablony, obrazy ISO i LXC
- Klaster: przenoszenie maszyn i połączenie przez inny węzeł, gdy główny adres nie odpowiada

**Czego nie sprawdzono**

- Działania na prawdziwym klastrze
- Działania na Windows i macOS: paczki powstały automatycznie

Zmiany na ważnych maszynach wypróbuj najpierw na testowej.

**Pobieranie**

| System | Plik |
|---|---|
| Debian, Ubuntu | `rustypve_0.1.0_amd64.deb` |
| Fedora, openSUSE | `rustypve-0.1.0-1.x86_64.rpm` |
| Inny Linux | `rustypve_0.1.0_amd64.AppImage` |
| Arch Linux | `PKGBUILD`, potem `makepkg -si` |
| Windows 10 i 11 | `RustyPVE_0.1.0_x64-setup.exe` |
| macOS, Apple Silicon | `RustyPVE_0.1.0_aarch64.dmg` |

Paczki nie są podpisane. Windows: *Więcej informacji*, potem *Uruchom mimo to*. macOS: *Otwórz mimo to* w Ustawieniach systemowych, Prywatność i ochrona. Sumy plików są w `SHA256SUMS`.

Jak utworzyć token API, opisuje [README](https://github.com/MrBBKJ/rustypve#token-api).

*In English: the first release of RustyPVE, a desktop app for Proxmox VE. The interface is in Polish only. Not tested on a real cluster, Windows or macOS. See [README.en.md](https://github.com/MrBBKJ/rustypve/blob/main/README.en.md).*
