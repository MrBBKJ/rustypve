# Bezpieczeństwo

Aplikacja przechowuje tokeny i steruje serwerami, więc błędy bezpieczeństwa zgłaszaj prywatnie, nie w publicznym zgłoszeniu: **Security → Report a vulnerability** na stronie tego repozytorium.

Podaj wersję i system, sposób odtworzenia i to, co zyskuje atakujący. Nie przysyłaj prawdziwych tokenów, haseł, kluczy ani adresów serwerów. Log aplikacji sam wycina rozpoznane sekrety, ale przejrzyj go przed wysłaniem.

Jeśli token mógł wyciec, usuń go na serwerze: `pveum user token remove rustypve@pve app`.

Poprawki trafiają do najnowszego wydania. Starsze wersje nie są łatane.

# Security

The app stores tokens and controls servers, so please report security problems privately, not in a public issue: **Security → Report a vulnerability** on this repository's page.

Say which version and system you use, how to reproduce the problem and what an attacker gains. Never send real tokens, passwords, keys or server addresses. Fixes go into the newest release only.
