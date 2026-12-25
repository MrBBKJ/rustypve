<script module lang="ts">
  import type { Machine, PowerAction } from './api.ts';
  import { isWindows } from './state.ts';

  const paths = {
    vm: '<rect x="2" y="3" width="16" height="11" rx="1.5"/><path d="M7 17.5h6"/>',
    ct: '<path d="M10 2 17 6v8l-7 4-7-4V6zM3 6l7 4 7-4M10 10v8"/>',
    disk: '<ellipse cx="10" cy="4.8" rx="7" ry="2.6"/><path d="M3 4.8v10.4c0 1.4 3.1 2.6 7 2.6s7-1.2 7-2.6V4.8M3 10c0 1.4 3.1 2.6 7 2.6s7-1.2 7-2.6"/>',
    net: '<rect x="7" y="2" width="6" height="5" rx="1"/><rect x="1.5" y="13" width="6" height="5" rx="1"/><rect x="12.5" y="13" width="6" height="5" rx="1"/><path d="M10 7v3M4.5 13v-3h11v3"/>',
    task: '<path d="M8 5h10M8 10h10M8 15h10M2.5 5l1 1 2-2M2.5 10l1 1 2-2M2.5 15l1 1 2-2"/>',
    copy: '<rect x="7" y="7" width="11" height="11" rx="2"/><path d="M13 4H4a2 2 0 0 0-2 2v8"/>',
    log: '<path d="M4 2h8l4 4v12H4zM12 2v4h4M7 10h6M7 14h6"/>',
    cd: '<circle cx="10" cy="10" r="8"/><circle cx="10" cy="10" r="2.2"/>',
    find: '<circle cx="9" cy="9" r="5.5"/><path d="m13.2 13.2 4 4"/>',
    sun: '<circle cx="10" cy="10" r="3.6"/><path d="M10 1.8v2M10 16.2v2M1.8 10h2M16.2 10h2M4.2 4.2l1.4 1.4M14.4 14.4l1.4 1.4M4.2 15.8l1.4-1.4M14.4 5.6l1.4-1.4"/>',
    dots: '<path d="M4 10h.01M10 10h.01M16 10h.01" stroke-width="3"/>',
    back: '<path d="m12 4-6 6 6 6"/>',
    server: '<rect x="2.5" y="3" width="15" height="6" rx="1.5"/><rect x="2.5" y="11" width="15" height="6" rx="1.5"/><path d="M5.5 6h.01M5.5 14h.01"/>',
    info: '<circle cx="10" cy="10" r="8"/><path d="M10 9.5v4.5M10 6.2h.01"/>',
    plus: '<path d="M10 4v12M4 10h12"/>',
    play: '<path d="M6 4.2 15.5 10 6 15.8z"/>',
    pause: '<path d="M7 4v12M13 4v12"/>',
    stop: '<rect x="4.5" y="4.5" width="11" height="11" rx="1.5"/>',
    power: '<path d="M10 2.5v7M6 4.8a7 7 0 1 0 8 0"/>',
    reboot: '<path d="M16.5 10a6.5 6.5 0 1 1-2-4.7M15 2v3.6h-3.6"/>',
    term: '<rect x="2" y="3.5" width="16" height="13" rx="1.5"/><path d="m5.5 7.5 3 2.5-3 2.5M10.5 13h4"/>',
    link: '<path d="M11 3h6v6M17 3l-8 8M15 12v4a1 1 0 0 1-1 1H4a1 1 0 0 1-1-1V6a1 1 0 0 1 1-1h4"/>',
    snap: '<path d="M3 6.5h3L7.5 4h5L14 6.5h3V16H3z"/><circle cx="10" cy="11" r="2.8"/>',
    template: '<path d="M5 2.5h10V17l-5-3.5L5 17z"/>',
    eye: '<path d="M1.8 10S4.8 4.5 10 4.5 18.2 10 18.2 10 15.2 15.500 10 15.500 1.8 10 1.8 10z"/><circle cx="10" cy="10" r="2.4"/>',
    eyeOff: '<path d="M3 3l14 14M8 4.8c.6-.2 1.3-.3 2-.3 5.200 0 8.2 5.5 8.2 5.500a15 15 0 0 1-2.400 3M13.500 14.6a8 8 0 0 1-3.500.9c-5.200 0-8.200-5.500-8.200-5.500a15 15 0 0 1 3-3.7"/>',
    edit: '<path d="m12.500 4 3.500 3.500L7 16.500 3 17l.5-4zM11 5.500 14.500 9"/>',
    trash: '<path d="M3.500 5.500h13M8 5.500V3.500h4v2M5 5.500 6 17h8l1-11.500M8.500 8.500v5M11.500 8.500v5"/>',
    upload: '<path d="M10 13V3M6 7l4-4 4 4M3.500 13v4h13v-4"/>',
    download: '<path d="M10 3v10M6 9l4 4 4-4M3.500 13v4h13v-4"/>',
    paste: '<path d="M7 4H4.500v13.500h11V4H13M7 2.500h6v3H7zM7.500 10h5M7.500 13.500h5"/>',
    keys: '<rect x="1.8" y="5" width="16.400" height="10" rx="1.500"/><path d="M5 8.500h.01M8.300 8.500h.01M11.700 8.500h.01M15 8.500h.01M6 12h8"/>',
    expand: '<path d="M12 3h5v5M17 3l-5.500 5.500M8 17H3v-5M3 17l5.500-5.500"/>',
    shrink: '<path d="M16.500 8.500h-5v-5M11.500 8.500 17 3M3.500 11.500h5v5M8.500 11.500 3 17"/>',
    full: '<path d="M3 7V3h4M13 3h4v4M17 13v4h-4M7 17H3v-4"/>',
    close: '<path d="m5 5 10 10M15 5 5 15"/>',
    check: '<path d="m4 10.500 4 4 8-9"/>',
    move: '<path d="M3 6.5h12M11.5 3 15 6.5 11.5 10M17 13.5H5M8.5 10 5 13.5 8.5 17"/>',
    fold: '<path d="m7 4 6 6-6 6"/>',
    clone: '<rect x="7" y="7" width="11" height="11" rx="2"/><path d="M13 4H4a2 2 0 0 0-2 2v8M12.5 10v5M10 12.5h5"/>',
    key: '<circle cx="6.500" cy="13.500" r="3.500"/><path d="m9 11 8-8M14 6l2.500 2.500"/>',
  };
  export type IconName = keyof typeof paths | 'win';

  export const actionIcon = {
    start: 'play',
    resume: 'play',
    reboot: 'reboot',
    shutdown: 'power',
    suspend: 'pause',
    stop: 'stop',
  } satisfies Record<PowerAction, IconName>;

  export const machineIcon = (m: Machine): IconName =>
    isWindows(m) ? 'win' : m.kind === 'lxc' ? 'ct' : 'vm';
</script>

<script lang="ts">
  let { name, size = 20 }: { name: IconName; size?: number } = $props();
</script>

{#if name === 'win'}
  <svg width={size} height={size} viewBox="0 0 20 20" fill="currentColor" aria-hidden="true">
    <path d="M1 1h8.4v8.4H1zM10.6 1H19v8.4h-8.4zM1 10.6h8.4V19H1zM10.6 10.6H19V19h-8.4z" />
  </svg>
{:else}
  <svg
    width={size}
    height={size}
    viewBox="0 0 20 20"
    fill="none"
    stroke="currentColor"
    stroke-width="1.8"
    stroke-linecap="round"
    stroke-linejoin="round"
    aria-hidden="true"
  >
    <!-- Stałe z tego pliku, nigdy dane z serwera. -->
    {@html paths[name]}
  </svg>
{/if}
