<script lang="ts">
  import { createQrMatrix, type QrMatrix } from '../lib/qr';

  interface Props {
    value: string;
    label?: string;
    sizePx?: number;
  }

  let { value, label = 'QR Code', sizePx = 220 }: Props = $props();

  const QUIET_ZONE = 3;

  let result = $derived.by((): { matrix: QrMatrix | null; error: string | null } => {
    try {
      return { matrix: createQrMatrix(value), error: null };
    } catch (err) {
      return {
        matrix: null,
        error: err instanceof Error ? err.message : 'Unable to encode QR code',
      };
    }
  });

  let darkCells = $derived.by(() => {
    const m = result.matrix;
    if (!m) return [] as Array<{ x: number; y: number }>;
    const cells: Array<{ x: number; y: number }> = [];
    for (let y = 0; y < m.size; y += 1) {
      for (let x = 0; x < m.size; x += 1) {
        if (m.modules[y * m.size + x]) {
          cells.push({ x: x + QUIET_ZONE, y: y + QUIET_ZONE });
        }
      }
    }
    return cells;
  });

  let viewSize = $derived(result.matrix ? result.matrix.size + QUIET_ZONE * 2 : 25);
</script>

{#if result.error}
  <div class="alert alert-err">{result.error}</div>
{:else if result.matrix}
  <div class="qr-frame" style:width="{sizePx}px" style:height="{sizePx}px">
    <svg
      xmlns="http://www.w3.org/2000/svg"
      viewBox="0 0 {viewSize} {viewSize}"
      width={sizePx}
      height={sizePx}
      shape-rendering="crispEdges"
      role="img"
      aria-label={label}
    >
      <rect x="0" y="0" width={viewSize} height={viewSize} fill="#ffffff" />
      {#each darkCells as cell (cell.y * 1000 + cell.x)}
        <rect x={cell.x} y={cell.y} width="1" height="1" fill="#100f0f" />
      {/each}
    </svg>
  </div>
{/if}

<style>
  .qr-frame {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    padding: 10px;
    background: #ffffff;
    border-radius: 12px;
    border: 1px solid var(--border-strong);
    box-shadow: var(--shadow-md);
    box-sizing: content-box;
  }

  svg {
    display: block;
    max-width: 100%;
    height: auto;
  }
</style>
