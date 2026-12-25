Angielski interfejs i komunikaty, przełącznik języka w „O programie”. Domyślnie język systemu.

**Czego nie sprawdzono**

- Działania na prawdziwym klastrze
- Działania na Windows i macOS: paczki powstały automatycznie

**Pobieranie**

| System | Plik |
|---|---|
| Debian, Ubuntu | `rustypve_0.1.1_amd64.deb` |
| Fedora, openSUSE | `rustypve-0.1.1-1.x86_64.rpm` |
| Inny Linux | `rustypve_0.1.1_amd64.AppImage` |
| Arch Linux | `PKGBUILD`, potem `makepkg -si` |
| Windows 10 i 11 | `RustyPVE_0.1.1_x64-setup.exe` |
| macOS, Apple Silicon | `RustyPVE_0.1.1_aarch64.dmg` |

Paczki nie są podpisane. Windows: *Więcej informacji*, potem *Uruchom mimo to*. macOS: *Otwórz mimo to* w Ustawieniach systemowych, Prywatność i ochrona. Sumy plików są w `SHA256SUMS`.

Jak utworzyć token API, opisuje [README](https://github.com/MrBBKJ/rustypve#token-api).

*In English: adds an English interface; switch the language on the About page. Not tested on a real cluster, Windows or macOS. See [README.en.md](https://github.com/MrBBKJ/rustypve/blob/main/README.en.md).*
