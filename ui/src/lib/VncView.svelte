<script lang="ts">
  import { t } from './i18n.ts';
  import { onMount } from 'svelte';
  import { consoleClose, vncAck, vncInput, vncOpen, type ConsoleState, type VncInput } from './api.ts';
  import { desktopPoint, fit, startVnc, type Frame } from './vnc.ts';

  // Pulpit ma własny rozmiar; CSS wpasowuje go w widok.
  let {
    serverId,
    vmid,
    label,
    onstate,
    onsize,
    grab = true,
  }: {
    serverId: string;
    vmid: number;
    label: string;
    onstate: (state: ConsoleState) => void;
    /** Przyszedł pierwszy obraz: można robić zrzut. */
    onsize: (w: number, h: number) => void;
    /** Fokus od razu po otwarciu. */
    grab?: boolean;
  } = $props();

  let canvas: HTMLCanvasElement;
  let ctx: CanvasRenderingContext2D;
  let session: ReturnType<typeof startVnc> | undefined;
  /** Kursor z serwera; null: zwykły albo ukryty. */
  let pointer: Frame | null = null;
  let hidden = false;

  export const focus = () => canvas.focus();
  export const paste = async (text: string) => session?.paste(text);
  export function cad() {
    session?.input({ kind: 'ctrlAltDel' });
    canvas.focus();
  }
  export const png = () =>
    new Promise<Uint8Array>((done, fail) =>
      canvas.toBlob(async (blob) => {
        if (blob) done(new Uint8Array(await blob.arrayBuffer()));
        else fail(new Error(t('Nie udało się zrobić zrzutu')));
      }, 'image/png'),
    );

  function showCursor() {
    const p = pointer;
    if (!p?.pixels) {
      canvas.style.cursor = hidden ? 'none' : 'default';
      return;
    }
    const image = document.createElement('canvas');
    [image.width, image.height] = [p.w, p.h];
    image.getContext('2d')!.putImageData(new ImageData(p.pixels, p.w, p.h), 0, 0);
    // Silniki pomijają kursory większe niż 128 px.
    // Rozmiar układu: `getBoundingClientRect` uwzględnia animację włączania.
    const box = { width: canvas.clientWidth, height: canvas.clientHeight };
    const scale = fit(box, canvas.width, canvas.height).scale;
    const k = Math.min(scale, 128 / Math.max(p.w, p.h));
    const out = document.createElement('canvas');
    [out.width, out.height] = [Math.max(1, Math.round(p.w * k)), Math.max(1, Math.round(p.h * k))];
    out.getContext('2d')!.drawImage(image, 0, 0, out.width, out.height);
    canvas.style.cursor = `url(${out.toDataURL()}) ${Math.round(p.x * k)} ${Math.round(p.y * k)}, default`;
  }

  function draw(f: Frame) {
    if (f.kind === 0) {
      if (f.pixels) {
        ctx.putImageData(new ImageData(f.pixels, f.w, f.h), f.x, f.y);
        // Nowa sesja to nowe płótno, więc raz na połączenie.
        canvas.classList.add('lit');
      }
    } else if (f.kind === 1) {
      canvas.width = f.w;
      canvas.height = f.h;
      showCursor();
      onsize(f.w, f.h);
    } else if (f.kind >= 2 && f.kind <= 4) {
      pointer = f.kind === 2 && f.pixels ? f : null;
      hidden = f.kind === 4;
      showCursor();
    }
  }

  function at(e: MouseEvent) {
    const r = canvas.getBoundingClientRect();
    return desktopPoint(e.clientX - r.left, e.clientY - r.top, r, canvas.width, canvas.height);
  }

  const send = (e: VncInput) => session?.input(e);
  // Mysz i klawiatura należą do maszyny dopiero po kliknięciu w ekran.
  const focused = () => document.activeElement === canvas;
  const move = (e: MouseEvent) => {
    if (focused()) send({ kind: 'mouseMove', ...at(e) });
  };

  function button(e: MouseEvent, down: boolean) {
    // Bez przewijania środkowym i cofania bocznymi.
    e.preventDefault();
    if (down) canvas.focus();
    move(e);
    send({ kind: 'mouseButton', button: e.button, down });
  }

  function key(e: KeyboardEvent, down: boolean) {
    // Zamknięcie widoku zostaje dla aplikacji.
    if (e.ctrlKey && e.shiftKey && e.code === 'KeyQ') return;
    e.preventDefault();
    send({ kind: 'key', code: e.code, key: e.key, down });
  }

  function wheel(e: WheelEvent) {
    // Bez fokusu kółko przewija stronę.
    if (!focused()) return;
    e.preventDefault();
    // Ząbek to 120; dodatnie: od siebie / w prawo.
    if (e.deltaY) send({ kind: 'wheel', units: -Math.sign(e.deltaY) * 120, horizontal: false });
    if (e.deltaX) send({ kind: 'wheel', units: Math.sign(e.deltaX) * 120, horizontal: true });
  }

  onMount(() => {
    ctx = canvas.getContext('2d', { alpha: false })!;
    session = startVnc(
      {
        open: (onMessage) => vncOpen(serverId, vmid, onMessage),
        input: vncInput,
        ack: vncAck,
        close: consoleClose,
      },
      { frame: draw, state: (s) => onstate(s) },
    );
    const observer = new ResizeObserver(showCursor);
    observer.observe(canvas);
    if (grab) canvas.focus();
    return () => {
      observer.disconnect();
      void session?.close();
    };
  });
</script>

<div class="vnc">
  <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
  <canvas
    bind:this={canvas}
    tabindex="0"
    aria-label={label}
    onpointerdown={(e) => canvas.setPointerCapture(e.pointerId)}
    onmousemove={move}
    onmousedown={(e) => button(e, true)}
    onmouseup={(e) => button(e, false)}
    oncontextmenu={(e) => e.preventDefault()}
    onwheel={wheel}
    onkeydown={(e) => key(e, true)}
    onkeyup={(e) => key(e, false)}
    onblur={() => send({ kind: 'releaseAll' })}
  ></canvas>
</div>

<style>
  .vnc {
    position: relative;
    flex: 1;
    min-height: 200px;
    border-radius: 10px;
    background: #0b1020;
    overflow: hidden;
  }
  canvas {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
    object-fit: contain;
  }
  canvas:focus-visible {
    outline-offset: -3px;
  }
</style>
