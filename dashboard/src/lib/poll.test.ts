import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { startVisiblePolling } from './poll';

type Listener = () => void;

describe('startVisiblePolling', () => {
  let visibility: 'visible' | 'hidden';
  let listeners: Listener[];

  beforeEach(() => {
    vi.useFakeTimers();
    visibility = 'visible';
    listeners = [];
    vi.stubGlobal('document', {
      get visibilityState() {
        return visibility;
      },
      addEventListener: (_: string, l: Listener) => listeners.push(l),
      removeEventListener: (_: string, l: Listener) => {
        listeners = listeners.filter((x) => x !== l);
      },
    });
  });

  afterEach(() => {
    vi.useRealTimers();
    vi.unstubAllGlobals();
  });

  function setVisibility(v: 'visible' | 'hidden') {
    visibility = v;
    for (const l of [...listeners]) l();
  }

  it('runs on every interval while visible', async () => {
    const fn = vi.fn();
    const stop = startVisiblePolling(fn, 1000);
    await vi.advanceTimersByTimeAsync(3000);
    expect(fn).toHaveBeenCalledTimes(3);
    stop();
  });

  it('does not run while hidden and catches up once when visible again', async () => {
    const fn = vi.fn();
    const stop = startVisiblePolling(fn, 1000);
    setVisibility('hidden');
    await vi.advanceTimersByTimeAsync(5000);
    expect(fn).not.toHaveBeenCalled();
    setVisibility('visible');
    await vi.advanceTimersByTimeAsync(0);
    expect(fn).toHaveBeenCalledTimes(1);
    stop();
  });

  it('never overlaps a pending run', async () => {
    let release: () => void = () => {};
    const fn = vi.fn(
      () =>
        new Promise<void>((resolve) => {
          release = resolve;
        })
    );
    const stop = startVisiblePolling(fn, 1000);
    await vi.advanceTimersByTimeAsync(3000);
    expect(fn).toHaveBeenCalledTimes(1);
    release();
    await vi.advanceTimersByTimeAsync(1000);
    expect(fn).toHaveBeenCalledTimes(2);
    stop();
  });

  it('keeps polling after a rejection', async () => {
    const warn = vi.spyOn(console, 'warn').mockImplementation(() => {});
    const fn = vi.fn().mockRejectedValueOnce(new Error('boom')).mockResolvedValue(undefined);
    const stop = startVisiblePolling(fn, 1000);
    await vi.advanceTimersByTimeAsync(2000);
    expect(fn).toHaveBeenCalledTimes(2);
    expect(warn).toHaveBeenCalled();
    stop();
    warn.mockRestore();
  });

  it('stop clears the timer and the listener', async () => {
    const fn = vi.fn();
    const stop = startVisiblePolling(fn, 1000);
    stop();
    expect(listeners).toHaveLength(0);
    await vi.advanceTimersByTimeAsync(5000);
    expect(fn).not.toHaveBeenCalled();
  });
});
