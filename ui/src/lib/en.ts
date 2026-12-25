// Angielski. Kluczem jest tekst polski; pusta wartość zostawia polski.
export const en: Record<string, string> = {

  // App.svelte
  'Główne': 'Main',
  'O programie': 'About',
  'Serwer': 'Server',
  'Oba serwery': 'Both servers',
  'Wszystkie serwery': 'All servers',
  'Szukaj': 'Search',
  'Zmień motyw': 'Change theme',
  'Nowa maszyna': 'New machine',
  'Dodaj serwer': 'Add server',
  'Spróbuj ponownie': 'Try again',
  'Wczytywanie…': 'Loading…',
  'Edytuj serwer': 'Edit server',
  'Usunąć serwer?': 'Delete server?',
  'Anuluj': 'Cancel',
  // przycisk: usunięcie maszyny, serwera, snapshotu, kopii, obrazu
  'Usuń': 'Delete',
  'Maszyny': 'Machines',
  'Magazyny': 'Storage',
  'Obrazy': 'Images',
  // sprzęt i zakładka
  'Sieć': 'Network',
  // kopie zapasowe (backups)
  'Kopie': 'Backups',
  'Zadania': 'Tasks',
  'Logi': 'Logs',

  // lib/About.svelte
  'Wersja {v}': 'Version {v}',
  'Sprawdź aktualizacje': 'Check for updates',
  'Sprawdzanie…': 'Checking…',
  'Masz najnowszą wersję': 'You have the latest version',
  'Dostępna wersja {v}': 'Version {v} available',
  'Nie ustawiono źródła wydań': 'No release source set',
  'Otwórz wydanie': 'Open release',

  // lib/AppLog.svelte
  'Poziom': 'Level',
  // do schowka
  'Kopiuj': 'Copy',
  'Log aplikacji': 'App log',
  'Brak wpisów': 'No entries',
  // filtr maszyn, poziom logu i wybór maszyn w zadaniu kopii: „All”
  'Wszystkie': 'All',
  'Ostrzeżenia i błędy': 'Warnings and errors',
  'Błędy': 'Errors',
  'Skopiowano': 'Copied',
  'Nie udało się skopiować': 'Copy failed',

  // lib/AuthForm.svelte
  'Odrzucone': 'Rejected',
  'Hasło': 'Password',
  'Zaloguj': 'Log in',
  'Hasło klucza': 'Key password',
  'Plik klucza': 'Key file',
  'Zapamiętaj': 'Remember',

  // lib/BackupAsk.svelte
  'Magazyn kopii': 'Backup storage',
  'Zrób kopię': 'Create backup',

  // lib/Backups.svelte
  'Wybierz': 'Select',
  'chroniona': 'protected',
  'Przywróć kopię {date}': 'Restore backup {date}',
  // przycisk: snapshot i kopia
  'Przywróć': 'Restore',
  'Usuń kopię {date}': 'Delete backup {date}',
  'Brak kopii': 'No backups',

  // lib/BridgeAdd.svelte
  'Nowy mostek': 'New bridge',
  'Węzeł': 'Node',
  'Nazwa': 'Name',
  'Port': 'Port',
  // IP maszyny, adres serwera/URL obrazu i adres mostka: „Address”
  'Adres': 'Address',
  'np. 10.0.0.1/24': 'e.g. 10.0.0.1/24',
  'Serwer nie odpowiada': 'Server not responding',
  'Brak uprawnienia: {names}': 'Missing permission: {names}',
  // przycisk „Add”; w palecie przed „serwer”
  'Dodaj': 'Add',
  'Mostek dodany: {name}': 'Bridge added: {name}',
  '{what}: wynik nieznany': '{what}: result unknown',
  'Nowy mostek, {name}': 'New bridge, {name}',

  // lib/Chart.svelte
  '{label}, ostatnia godzina': '{label}, last hour',
  '{label} teraz {now}': '{label} now {now}',

  // lib/Clone.svelte
  'Klonuj {name}': 'Clone {name}',
  'Klonuj': 'Clone',
  'Klonowanie': 'Cloning',

  // lib/Config.svelte
  'Po restarcie': 'On reboot',
  'Uruchamiaj z serwerem': 'Start on boot',
  'Blokada usunięcia': 'Delete protection',
  'Agent QEMU': 'QEMU agent',
  'Magazyn TPM': 'TPM storage',
  'Procesor': 'CPU',
  'Pamięć': 'Memory',
  // sprzęt maszyny i zajętość dysku
  'Dysk': 'Disk',
  'Dysk {name}': 'Disk {name}',
  'Napęd CD': 'CD drive',
  'Pusty': 'Empty',
  'Cofnij': 'Revert',
  'Zapisz i zrestartuj': 'Save and restart',
  'Zapisz': 'Save',
  'Zamień na szablon': 'Convert to template',
  // nazwa operacji zapisu konfiguracji w powiadomieniu
  'Zapis': 'Save',

  // lib/Confirm.svelte
  'Zrestartować maszynę?': 'Restart machine?',
  'Zrestartować maszyny?': 'Restart machines?',
  'Wyłączyć maszynę?': 'Shut down machine?',
  'Wyłączyć maszyny?': 'Shut down machines?',
  'Wstrzymać maszynę?': 'Suspend machine?',
  'Wstrzymać maszyny?': 'Suspend machines?',
  'Wymusić zatrzymanie maszyny?': 'Force stop machine?',
  'Wymusić zatrzymanie maszyn?': 'Force stop machines?',

  // lib/ConsoleView.svelte
  'Konsola: {name}': 'Console: {name}',
  'Połączono': 'Connected',
  'Oddaj klawiaturę': 'Release keyboard',
  'Rozłączono': 'Disconnected',
  'Łączenie…': 'Connecting…',
  'Wklej tekst': 'Paste text',
  'Zrzut ekranu': 'Screenshot',
  'Zmniejsz': 'Shrink',
  'Konsola': 'Console',
  'Pełny ekran': 'Fullscreen',
  'Połącz ponownie': 'Reconnect',
  'Tekst': 'Text',
  'Wklej': 'Paste',
  'Zrzut zapisany': 'Screenshot saved',

  // lib/Copies.svelte
  'Widok kopii': 'Backup view',
  'Maszyna': 'Machine',
  'Ostatnia': 'Last',
  'Rozmiar': 'Size',
  // rzeczownik: zadanie kopii zapasowej (backup)
  'Kopia': 'Backup',
  'Harmonogram': 'Schedule',

  // lib/CopyRows.svelte
  'Brak maszyn': 'No machines',
  // „None”: brak kopii / portu / sterowników
  'Brak': 'None',
  'Zrób kopię {name}': 'Back up {name}',

  // lib/Danger.svelte
  'Dyski do skopiowania: {disks}': 'Disks to copy: {disks}',
  'Kontener zostanie zrestartowany': 'Container will be restarted',
  'Bez wyłączania': 'Without shutdown',
  'Przywrócić snapshot?': 'Restore snapshot?',
  'Przywrócenie snapshotu': 'Snapshot restore',
  'Usunąć snapshot?': 'Delete snapshot?',
  'Usunięcie snapshotu': 'Snapshot deletion',
  'Przywrócić kopię?': 'Restore backup?',
  'Przywracanie': 'Restoring',
  'Usunąć kopię?': 'Delete backup?',
  'Usunięcie kopii': 'Backup deletion',
  'Usunąć maszynę na stałe?': 'Permanently delete machine?',
  'Usunięcie maszyny': 'Machine deletion',
  'Przenieść maszynę?': 'Move machine?',
  'Migruj': 'Migrate',
  'Przeniesienie': 'Migration',
  'Zamienić na szablon?': 'Convert to template?',
  // przycisk: zamiana na szablon („Convert”)
  'Zamień': 'Convert',
  'Zamiana na szablon': 'Template conversion',

  // lib/Dots.svelte
  'Więcej: {name}': 'More: {name}',

  // lib/ImageAdd.svelte
  'Magazyn': 'Storage',
  'Nazwa pliku': 'File name',
  'Algorytm': 'Algorithm',
  'Suma kontrolna': 'Checksum',
  'Filtruj': 'Filter',
  'Pobierz {name}': 'Download {name}',
  'Pobierz': 'Download',
  'Brak szablonów': 'No templates',
  'Brak magazynu': 'No storage',
  'Wybierz plik': 'Choose file',
  'Wgraj plik': 'Upload file',
  'Pobierz z adresu': 'Download from URL',
  'Katalog szablonów': 'Template catalog',
  'Pobieranie': 'Downloading',
  'Wgrywanie': 'Uploading',

  // lib/ImageDelete.svelte
  'Usunąć obraz?': 'Delete image?',
  'W napędzie': 'In drive',
  'Lista maszyn może być niepełna': 'Machine list may be incomplete',
  'Usunięcie obrazu': 'Image deletion',

  // lib/Images.svelte
  'Rodzaj obrazów': 'Image type',
  'Wgraj ISO': 'Upload ISO',
  'Wgraj szablon': 'Upload template',
  'Pobierz z katalogu': 'Download from catalog',
  'Wgrywanie {name}': 'Uploading {name}',
  '{used} z {total}': '{used} of {total}',
  'Anuluj wgrywanie {name}': 'Cancel upload {name}',
  'Data': 'Date',
  'Akcje': 'Actions',
  'Współdzielony': 'Shared',
  'Nowy kontener': 'New container',
  'Usuń {name}': 'Delete {name}',
  'Brak obrazów': 'No images',
  'Szablony LXC': 'LXC templates',
  '{name}, nieodczytane: {list}': '{name}, unread: {list}',

  // lib/JobDialog.svelte
  'Przyciąć kopie?': 'Prune backups?',
  'Zadanie kopii': 'Backup job',
  'Nowe zadanie': 'New job',
  'Ile trzymać': 'Retention',
  'brak własnego': 'none set',
  'Wróć': 'Back',
  'Pula {pool}': 'Pool {pool}',
  'Wybrane': 'Selected',
  'Pomiń': 'Skip',
  'Wybrane maszyny': 'Selected machines',
  'Tryb': 'Mode',
  // kolumna/przełącznik harmonogramu i wartość ustawienia sprzętu: „Enabled”
  'Włączone': 'Enabled',
  'Zadanie kopii, {server}: nie ma takiego zadania': 'Backup job, {server}: no such job',
  'Zadanie kopii, {server}: {error}': 'Backup job, {server}: {error}',
  'wynik nieznany': 'result unknown',

  // lib/JobRows.svelte
  'Włączone: {name}': 'Enabled: {name}',
  'Edytuj: {name}': 'Edit: {name}',
  'Edytuj': 'Edit',
  'Brak zadań': 'No jobs',

  // lib/Journal.svelte
  'Wznów': 'Resume',
  'Pauza': 'Pause',
  'Brak uprawnienia Sys.Syslog': 'Missing Sys.Syslog permission',
  'Dziennik węzła': 'Node journal',

  // lib/List.svelte
  'Maszyny: {name}': 'Machines: {name}',
  'Zaznacz wszystkie: {name}': 'Select all: {name}',
  'Stan': 'Status',
  'System': 'System',
  'Menu': 'Menu',
  'Zaznacz {name}': 'Select {name}',

  // lib/LogBox.svelte
  'Na koniec': 'Jump to end',

  // lib/Logs.svelte
  'Rodzaj logu': 'Log type',
  'Aplikacja': 'App',

  // lib/MachinePage.svelte
  'Wróć do maszyn': 'Back to machines',
  'Szczegóły': 'Details',
  'Sprzęt': 'Hardware',
  'Snapshoty': 'Snapshots',
  'Opcje': 'Options',
  // ustawienie włączone: „On”
  'Włączony': 'On',
  // stan kontenera i ustawienie (Agent, TPM, start z serwerem, blokada): „Off” pasuje do obu
  'Wyłączony': 'Off',
  'Działa od': 'Up since',
  // numer maszyny (VM ID)
  'Numer': 'ID',
  'Agent': 'Agent',
  'Połączony': 'Connected',
  'Brak odpowiedzi': 'No response',
  // uruchamianie razem z serwerem
  'Z serwerem': 'On boot',

  // lib/Machines.svelte
  'Rodzaj': 'Type',
  'Widok': 'View',
  'Ekrany': 'Screens',
  'Lista': 'List',
  'Nic nie pasuje do filtra': 'Nothing matches the filter',
  'Pokaż wszystkie': 'Show all',
  'Linux i BSD': 'Linux and BSD',
  'Kontenery': 'Containers',
  // filtr maszyn (wyłączone maszyny) i wartość ustawienia sprzętu: „Off” pasuje do obu
  'Wyłączone': 'Off',
  'Szablony': 'Templates',

  // lib/Menu.svelte
  'Otwórz': 'Open',
  'Zrób snapshot': 'Take snapshot',
  'Ukryj ekran': 'Hide screen',
  'Pokazuj ekran': 'Show screen',

  // lib/Meter.svelte
  // np. „of {total}”
  'z {total}': 'of {total}',

  // lib/Migrate.svelte
  'Migruj {name}': 'Migrate {name}',
  'Dalej': 'Next',

  // lib/Network.svelte
  'Dodaj mostek': 'Add bridge',
  'Brak uprawnienia, {what}': 'Missing permission, {what}',
  'Oczekujące zmiany: {name}': 'Pending changes: {name}',
  'Oczekujące zmiany': 'Pending changes',
  'Zastosuj': 'Apply',
  'Mostek': 'Bridge',
  'Nieaktywny': 'Inactive',
  'Brak mostków': 'No bridges',

  // lib/NetworkConfirm.svelte
  'Zastosować zmiany sieci?': 'Apply network changes?',
  'Cofnąć zmiany sieci?': 'Revert network changes?',
  'Zmiany': 'Changes',
  'Zastosowanie sieci': 'Network apply',
  'Cofnięcie zmian sieci': 'Network revert',
  'Zmiany sieci cofnięte: {node}': 'Network changes reverted: {node}',

  // lib/NewMachine.svelte
  'Litery, cyfry, myślnik': 'Letters, digits, hyphen',
  'Szablon': 'Template',
  'Obraz ISO': 'ISO image',
  'Pusty napęd': 'Empty drive',
  'Hasło root': 'Root password',
  'Sterowniki VirtIO': 'VirtIO drivers',
  'TPM 2.0 i Secure Boot': 'TPM 2.0 and Secure Boot',
  'Uruchom po utworzeniu': 'Start after creation',
  'Utwórz i uruchom': 'Create and start',
  'Utwórz': 'Create',

  // lib/NodeGroup.svelte
  // paleta: po „Nowa”; także liczba pojedyncza po liczbie (czytnik)
  'maszyna': 'machine',
  // po liczbie (czytnik): liczba mnoga
  'maszyn': 'machines',
  'Nie odpowiada': 'Not responding',
  'Powłoka {name}': 'Shell {name}',
  'Powłoka': 'Shell',
  'Aktualizuj {name}': 'Update {name}',
  'Aktualizuj': 'Update',

  // lib/Palette.svelte
  'Wyniki': 'Results',
  'Nic nie pasuje': 'No matches',
  // paleta: „Go to” przed nazwą widoku
  'Przejdź': 'Go to',
  // paleta: czasownik przed „maszyna” („New” + „machine”)
  'Nowa': 'New',
  // paleta: po „Dodaj”
  'serwer': 'server',
  // paleta: przed „motyw”
  'Zmień': 'Change',
  // paleta: po „Zmień”
  'motyw': 'theme',

  // lib/Picked.svelte
  'Zaznaczone': 'Selected',
  'Zaznaczone: {n}': 'Selected: {n}',
  'Zaznacz wszystkie': 'Select all',
  'Odznacz': 'Deselect',
  'Uruchom': 'Start',
  'Wyłącz': 'Shut down',

  // lib/Rdp.svelte
  'Host': 'Host',
  'Użytkownik': 'User',
  'Brak klienta RDP': 'No RDP client',
  'Port 3389 zamknięty': 'Port 3389 closed',
  'Zapisz plik .rdp': 'Save .rdp file',
  'Połącz': 'Connect',
  'Zapisano plik .rdp: {name}': 'Saved .rdp file: {name}',

  // lib/Schedule.svelte
  'Następna': 'Next',

  // lib/ServerForm.svelte
  'Pełne': 'Full',
  'Tylko podgląd': 'View only',
  'Wersja Proxmoxa': 'Proxmox version',
  'Nowy token': 'New token',
  'Token': 'Token',
  'użytkownik@realm!nazwa=sekret': 'user@realm!name=secret',
  'Uprawnienia': 'Permissions',
  'Lista uprawnień': 'Permission list',
  'Shell węzła': 'Node shell',
  'Poprzedni odcisk SHA-256': 'Previous SHA-256 fingerprint',
  'Nowy odcisk SHA-256': 'New SHA-256 fingerprint',
  'Odcisk certyfikatu SHA-256': 'Certificate SHA-256 fingerprint',
  'Brakujące uprawnienia': 'Missing permissions',
  'Naprawa': 'Repair',
  'Nowy użytkownik i token': 'New user and token',
  'Zapisywanie…': 'Saving…',
  'Zapisz mimo braków': 'Save anyway',
  'Akceptuj i zapisz': 'Accept and save',
  'Nowy adres wymaga tokenu': 'New address needs a token',
  'Inny certyfikat': 'Different certificate',

  // lib/ServerLog.svelte
  'Brak serwerów': 'No servers',
  'Brak węzłów': 'No nodes',

  // lib/ServerSection.svelte
  'Edytuj serwer {name}': 'Edit server {name}',
  'Usuń serwer {name}': 'Delete server {name}',
  'Brak połączenia': 'No connection',
  'Token odrzucony': 'Token rejected',
  'Zmień token': 'Change token',
  'Brak tokenu': 'No token',
  'Podaj token': 'Enter token',
  'Połączono przez {via}': 'Connected via {via}',
  'Token tylko do zamknięcia': 'Token for closing only',
  'Zapisany odcisk': 'Saved fingerprint',
  'Nowy odcisk': 'New fingerprint',
  'Zaakceptuj nowy': 'Accept new',
  'Brakujące uprawnienia: {n}': 'Missing permissions: {n}',

  // lib/Snapshots.svelte
  'z RAM': 'with RAM',
  'Przywróć {name}': 'Restore {name}',
  'Brak snapshotów': 'No snapshots',
  'Snapshot': 'Snapshot',

  // lib/SshView.svelte
  'Ustawienia': 'Settings',
  'Zamknij (Ctrl Shift Q)': 'Close (Ctrl Shift Q)',
  'Klucz hosta': 'Host key',
  'Zapisany klucz': 'Saved key',
  'Zapisane hasło': 'Saved password',
  'Zapomnij': 'Forget',
  'Zamknij': 'Close',
  'Zaktualizować serwer?': 'Update server?',
  'port {port}': 'port {port}',
  'Inny klucz hosta': 'Different host key',
  'Nowy klucz hosta': 'New host key',
  'Odcisk': 'Fingerprint',
  'Zaufaj': 'Trust',
  'Przerwać aktualizację?': 'Abort update?',
  'Przerwij': 'Abort',

  // lib/Storages.svelte
  'Typ': 'Type',
  'Zajęte': 'Used',
  'Użycie': 'Usage',
  'Brak magazynów': 'No storage',
  // typ magazynu / virtiofs: „Directory”
  'Katalog': 'Directory',

  // lib/TaskLog.svelte
  'Dziennik': 'Log',
  'W toku': 'Running',

  // lib/Tasks.svelte
  'Zadanie': 'Task',
  // obiekt zadania („Target”)
  'Cel': 'Target',
  'Początek': 'Start',
  'Wynik': 'Result',
  'Gotowe': 'Done',
  'Ostrzeżenia:': 'Warnings:',

  // lib/Tile.svelte
  'Otwórz {name}': 'Open {name}',

  // lib/VncView.svelte
  'Nie udało się zrobić zrzutu': 'Screenshot failed',

  // lib/XTerm.svelte
  'Wkleić wiersze: {n}?': 'Paste {n} lines?',

  // lib/state.ts
  'Połącz przez {how}': 'Connect via {how}',
  'Kontener': 'Container',
  'Maszyna wirtualna': 'Virtual machine',
  'Zajęta: {lock}': 'Locked: {lock}',
  '{task} w toku': '{task} in progress',
  'Działa': 'Running',
  'Wstrzymany': 'Paused',
  'Wstrzymana': 'Paused',
  'Nieznany': 'Unknown',
  'Wyłączona': 'Stopped',
  'Uruchomienie': 'Start',
  // nazwa zadania (stop maszyny) i tryb kopii („Stop”)
  'Zatrzymanie': 'Stop',
  'Wyłączenie': 'Shutdown',
  // przycisk i nazwa zadania
  'Restart': 'Restart',
  'Reset': 'Reset',
  // nazwa zadania (pauza maszyny) i tryb kopii („Suspend”)
  'Wstrzymanie': 'Suspend',
  'Wznowienie': 'Resume',
  'Migracja': 'Migration',
  'Migracja (HA)': 'Migration (HA)',
  'Zapis konfiguracji': 'Config save',
  'Powiększanie dysku': 'Disk resize',
  'Usunięcie kontenera': 'Container deletion',
  'Lista aktualizacji': 'Update list',
  'Uruchomienie wszystkich': 'Start all',
  'Zatrzymanie wszystkich': 'Stop all',
  'Przeładowanie usługi': 'Service reload',
  'Uruchamia się': 'Starting',
  'Zatrzymuje się': 'Stopping',
  'Wyłącza się': 'Shutting down',
  'Restartuje się': 'Restarting',
  'Wstrzymuje się': 'Suspending',
  'Wznawia się': 'Resuming',
  'Wstrzymaj': 'Pause',
  'Wymuś zatrzymanie': 'Force stop',
  // n > 3
  'maszyn: {n}': 'machines: {n}',
  '1 dzień': '1 day',
  // n > 1
  '{n} dni': '{n} days',
  '{hours} godz. {min} min': '{hours} h {min} min',
  '{min} min': '{min} min',
  // tylko n = 1: „{n} core”
  '{n} rdzeń': '{n} core',
  // po „of” (z {total}): „{n} cores”
  '{n} rdzeni': '{n} cores',
  'Typ procesora': 'CPU type',
  'Gniazda': 'Sockets',
  'Rdzenie': 'Cores',
  'Włączone vCPU': 'vCPUs enabled',
  'Limit procesora': 'CPU limit',
  'Waga procesora': 'CPU weight',
  'Przypisane rdzenie': 'Assigned cores',
  'Pamięć minimalna': 'Minimum memory',
  'Waga pamięci': 'Memory weight',
  'Duże strony': 'Huge pages',
  'Zachowaj duże strony': 'Keep huge pages',
  'Architektura': 'Architecture',
  'Dysk EFI': 'EFI disk',
  'Typ maszyny': 'Machine type',
  'Grafika': 'Display',
  'Kontroler SCSI': 'SCSI controller',
  'Punkt montowania': 'Mount point',
  'Dysk nieużywany': 'Unused disk',
  'Urządzenie': 'Device',
  'Port szeregowy': 'Serial port',
  'Port równoległy': 'Parallel port',
  'Dźwięk': 'Audio',
  'Generator losowy': 'RNG',
  'Pamięć współdzielona': 'Shared memory',
  'standardowa': 'default',
  'Domyślnie {value}': 'Default {value}',
  'Informacja': 'Info',
  'Ostrzeżenie': 'Warning',
  'Błąd': 'Error',
  // przedrostek nazwy snapshotu: tylko ASCII, bez spacji
  'reczny': 'manual',
  // przyrostek nazwy klonu: tylko ASCII, bez spacji
  'klon': 'clone',
  'Kontener LXC': 'LXC container',
  'Migawka': 'Snapshot',
  'Wszystkie bez: {list}': 'All except: {list}',

  // lib/store.svelte.ts
  'Aktualizacja': 'Update',
  'gotowe z ostrzeżeniami': 'done with warnings',
  'gotowe': 'done',
  'zlecone HA': 'HA queued',
  'Maszyna zajęta': 'Machine busy',
  'Wgrywanie, {name}: {error}': 'Upload, {name}: {error}',
};
