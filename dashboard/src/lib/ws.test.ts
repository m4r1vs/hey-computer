import { describe, expect, it, vi } from 'vitest';
import type { DashboardEvent, RpcReply, WsClientFrame } from './types';
import { buildWsUrl, DashboardWsClient, type WebSocketLike } from './ws';

class MockSocket implements WebSocketLike {
  readyState = 0;
  sent: WsClientFrame[] = [];
  onopen: ((ev: unknown) => void) | null = null;
  onclose: ((ev: { code?: number; reason?: string }) => void) | null = null;
  onerror: ((ev: unknown) => void) | null = null;
  onmessage: ((ev: { data: unknown }) => void) | null = null;

  open() {
    this.readyState = 1;
    this.onopen?.({});
  }

  receive(frame: unknown) {
    this.onmessage?.({ data: JSON.stringify(frame) });
  }

  send(data: string) {
    this.sent.push(JSON.parse(data) as WsClientFrame);
  }

  close(code?: number, reason?: string) {
    this.readyState = 3;
    this.onclose?.({ code, reason });
  }
}

describe('ws.ts', () => {
  it('builds ws:// and wss:// URLs based on page protocol', () => {
    expect(buildWsUrl('/api/v1/ws', { protocol: 'https:', host: 'assistant.example.com' })).toBe(
      'wss://assistant.example.com/api/v1/ws'
    );
    expect(buildWsUrl('/api/v1/ws', { protocol: 'http:', host: '127.0.0.1:8444' })).toBe(
      'ws://127.0.0.1:8444/api/v1/ws'
    );
  });

  it('correlates concurrent req_id replies and resolves on done', async () => {
    const sock = new MockSocket();
    const client = new DashboardWsClient({
      urlProvider: () => 'wss://assistant.example.com/api/v1/ws',
      factory: () => sock,
    });

    client.connect();
    sock.open();

    const repliesA: RpcReply[] = [];
    const repliesB: RpcReply[] = [];

    const streamA = client.streamRequest({ type: 'ask', text: 'hello', wait: true, stream: true }, (r) =>
      repliesA.push(r)
    );
    const streamB = client.streamRequest({ type: 'status' }, (r) => repliesB.push(r));

    expect(sock.sent).toHaveLength(2);
    expect(sock.sent[0]).toMatchObject({ op: 'request', req_id: streamA.reqId });
    expect(sock.sent[1]).toMatchObject({ op: 'request', req_id: streamB.reqId });

    sock.receive({ op: 'reply', req_id: streamA.reqId, reply: { type: 'accepted', id: 10 } });
    sock.receive({ op: 'reply', req_id: streamB.reqId, reply: { type: 'ok', message: 'ready' } });
    sock.receive({ op: 'done', req_id: streamB.reqId });
    sock.receive({ op: 'reply', req_id: streamA.reqId, reply: { type: 'chunk', id: 10, text: 'Hi!' } });
    sock.receive({
      op: 'reply',
      req_id: streamA.reqId,
      reply: { type: 'answer', id: 10, text: 'Hi!' },
    });
    sock.receive({ op: 'done', req_id: streamA.reqId });

    await Promise.all([streamA.done, streamB.done]);

    expect(repliesA.map((r) => r.type)).toEqual(['accepted', 'chunk', 'answer']);
    expect(repliesB).toEqual([{ type: 'ok', message: 'ready' }]);

    client.disconnect();
  });

  it('dispatches dashboard_event invalidations to subscribers', () => {
    const sock = new MockSocket();
    const client = new DashboardWsClient({
      urlProvider: () => 'wss://assistant.example.com/api/v1/ws',
      factory: () => sock,
    });

    const received: DashboardEvent[] = [];
    const unsub = client.onDashboardEvent((ev) => received.push(ev));

    client.connect();
    sock.open();

    sock.receive({ op: 'hello', protocol_version: 2, role: 'web' });
    sock.receive({ op: 'dashboard_event', event: 'health_changed' });
    sock.receive({ op: 'dashboard_event', event: 'threads_changed' });
    sock.receive({ op: 'dashboard_event', event: 'devices_changed' });

    unsub();
    sock.receive({ op: 'dashboard_event', event: 'audit_appended' });

    expect(received).toEqual(['health_changed', 'threads_changed', 'devices_changed']);

    client.disconnect();
  });

  it('rejects stream promise when server returns an error frame for req_id and sends cancel_request', async () => {
    const sock = new MockSocket();
    const client = new DashboardWsClient({
      urlProvider: () => 'wss://assistant.example.com/api/v1/ws',
      factory: () => sock,
    });

    client.connect();
    sock.open();

    const onReply = vi.fn();
    const handle = client.streamRequest({ type: 'ask', text: 'test', stream: true }, onReply);
    handle.cancel();
    expect(sock.sent[1]).toEqual({ op: 'cancel_request', req_id: handle.reqId });

    sock.receive({ op: 'error', req_id: handle.reqId, message: 'request rejected' });
    await expect(handle.done).rejects.toThrow('request rejected');

    client.disconnect();
  });

  it('halts auto-reconnect and fires onUnauthorized when closed with code 4401', () => {
    vi.useFakeTimers();
    try {
      const sockets: MockSocket[] = [];
      const onUnauthorized = vi.fn();
      const client = new DashboardWsClient({
        urlProvider: () => 'wss://assistant.example.com/api/v1/ws',
        factory: () => {
          const s = new MockSocket();
          sockets.push(s);
          return s;
        },
        onUnauthorized,
      });

      const subUnauthorized = vi.fn();
      const unsub = client.onUnauthorized(subUnauthorized);

      client.connect();
      expect(sockets).toHaveLength(1);
      sockets[0].open();
      expect(client.getState()).toBe('connected');

      // Server kicks socket with 4401 on logout/expiry.
      sockets[0].close(4401, 'session revoked');
      expect(client.getState()).toBe('disconnected');
      expect(onUnauthorized).toHaveBeenCalledTimes(1);
      expect(subUnauthorized).toHaveBeenCalledTimes(1);

      // Advance well past max reconnect backoff; no second socket may open.
      vi.advanceTimersByTime(60_000);
      expect(sockets).toHaveLength(1);

      unsub();
      client.disconnect();
    } finally {
      vi.useRealTimers();
    }
  });
});
