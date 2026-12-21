/**
 * Visibility-aware poller. Calls `fn` every `intervalMs` while the tab is
 * visible, catches up once when the tab becomes visible again after at least
 * `intervalMs`, never overlaps runs, and survives rejections.
 * Does NOT run `fn` on start: callers do their own initial load.
 */
export function startVisiblePolling(
  fn: () => Promise<void> | void,
  intervalMs: number
): () => void {
  let timer: ReturnType<typeof setInterval> | null = null;
  let pending = false;
  let stopped = false;
  let lastRunMs = Date.now();

  const run = async () => {
    if (stopped || pending) return;
    pending = true;
    lastRunMs = Date.now();
    try {
      await fn();
    } catch (err) {
      console.warn('poll failed', err);
    } finally {
      pending = false;
    }
  };

  const isVisible = () => document.visibilityState === 'visible';

  const startTimer = () => {
    if (timer === null) {
      timer = setInterval(() => {
        if (isVisible()) void run();
      }, intervalMs);
    }
  };

  const stopTimer = () => {
    if (timer !== null) {
      clearInterval(timer);
      timer = null;
    }
  };

  const onVisibility = () => {
    if (isVisible()) {
      startTimer();
      if (Date.now() - lastRunMs >= intervalMs) void run();
    } else {
      stopTimer();
    }
  };

  document.addEventListener('visibilitychange', onVisibility);
  if (isVisible()) startTimer();

  return () => {
    stopped = true;
    stopTimer();
    document.removeEventListener('visibilitychange', onVisibility);
  };
}
