import type {
  DashboardEvent,
  RpcReply,
  RpcRequest,
  WsClientFrame,
  WsServerFrame,
} from './types';

export type WsConnectionState = 'disconnected' | 'connecting' | 'connected';

export interface WebSocketLike {
  readonly readyState: number;
  onopen: ((ev: unknown) => void) | null;
  onclose: ((ev: { code?: number; reason?: string }) => void) | null;
  onerror: ((ev: unknown) => void) | null;
  onmessage: ((ev: { data: unknown }) => void) | null;
  send(data: string): void;
  close(code?: number, reason?: string): void;
}

export type WebSocketFactory = (url: string) => WebSocketLike;

export interface StreamHandle {
  reqId: string;
  cancel: () => void;
  done: Promise<void>;
}

interface PendingStream {
  onReply: (reply: RpcReply) => void;
  resolve: () => void;
  reject: (err: Error) => void;
}

const WS_OPEN = 1;
const BASE_RECONNECT_MS = 500;
const MAX_RECONNECT_MS = 15_000;
const PING_INTERVAL_MS = 25_000;

export function buildWsUrl(path: string, loc: Pick<Location, 'protocol' | 'host'> = location): string {
  const proto = loc.protocol === 'http:' ? 'ws:' : 'wss:';
  return `${proto}//${loc.host}${path}`;
}

export class DashboardWsClient {
  private ws: WebSocketLike | null = null;
  private state: WsConnectionState = 'disconnected';
  private shouldConnect = false;
  private reconnectAttempts = 0;
  private reconnectTimer: ReturnType<typeof setTimeout> | null = null;
  private pingTimer: ReturnType<typeof setInterval> | null = null;
  private reqCounter = 0;
  private readonly pending = new Map<string, PendingStream>();
  private readonly eventListeners = new Set<(event: DashboardEvent) => void>();
  private readonly stateListeners = new Set<(state: WsConnectionState) => void>();
  private readonly unauthorizedListeners = new Set<() => void>();
  private readonly urlProvider: () => string;
  private readonly factory: WebSocketFactory;

  constructor(options?: {
    urlProvider?: () => string;
    factory?: WebSocketFactory;
    onUnauthorized?: () => void;
  }) {
    this.urlProvider = options?.urlProvider ?? (() => buildWsUrl('/api/v1/ws'));
    this.factory =
      options?.factory ??
      ((url: string) => new WebSocket(url) as unknown as WebSocketLike);
    if (options?.onUnauthorized) {
      this.unauthorizedListeners.add(options.onUnauthorized);
    }
  }

  getState(): WsConnectionState {
    return this.state;
  }

  onStateChange(listener: (state: WsConnectionState) => void): () => void {
    this.stateListeners.add(listener);
    listener(this.state);
    return () => {
      this.stateListeners.delete(listener);
    };
  }

  onDashboardEvent(listener: (event: DashboardEvent) => void): () => void {
    this.eventListeners.add(listener);
    return () => {
      this.eventListeners.delete(listener);
    };
  }

  onUnauthorized(listener: () => void): () => void {
    this.unauthorizedListeners.add(listener);
    return () => {
      this.unauthorizedListeners.delete(listener);
    };
  }

  connect(): void {
    this.shouldConnect = true;
    if (this.ws && (this.state === 'connecting' || this.state === 'connected')) {
      return;
    }
    this.clearReconnectTimer();
    this.openSocket();
  }

  disconnect(): void {
    this.shouldConnect = false;
    this.clearReconnectTimer();
    this.clearPingTimer();
    if (this.ws) {
      const sock = this.ws;
      this.ws = null;
      sock.onopen = null;
      sock.onclose = null;
      sock.onerror = null;
      sock.onmessage = null;
      try {
        sock.close(1000, 'client disconnect');
      } catch {
        // Ignore close errors.
      }
    }
    this.failAllPending('WebSocket disconnected');
    this.setState('disconnected');
  }

  streamRequest(request: RpcRequest, onReply: (reply: RpcReply) => void): StreamHandle {
    const reqId = `w-${Date.now().toString(36)}-${++this.reqCounter}`;
    let resolveFn!: () => void;
    let rejectFn!: (err: Error) => void;
    const done = new Promise<void>((resolve, reject) => {
      resolveFn = resolve;
      rejectFn = reject;
    });

    if (!this.ws || this.ws.readyState !== WS_OPEN) {
      rejectFn(new Error('WebSocket is not connected'));
      return {
        reqId,
        cancel: () => {},
        done,
      };
    }

    this.pending.set(reqId, {
      onReply,
      resolve: resolveFn,
      reject: rejectFn,
    });

    const sent = this.sendFrame({ op: 'request', req_id: reqId, request });
    if (!sent) {
      this.pending.delete(reqId);
      rejectFn(new Error('Failed to send WebSocket request'));
    }

    const cancel = () => {
      if (this.pending.has(reqId)) {
        this.sendFrame({ op: 'cancel_request', req_id: reqId });
      }
    };

    return { reqId, cancel, done };
  }

  handleRawMessage(raw: string): void {
    let frame: WsServerFrame;
    try {
      frame = JSON.parse(raw) as WsServerFrame;
    } catch {
      return;
    }
    if (!frame || typeof frame !== 'object' || !('op' in frame)) {
      return;
    }

    switch (frame.op) {
      case 'hello':
      case 'pong':
        return;
      case 'dashboard_event':
        for (const listener of this.eventListeners) {
          listener(frame.event);
        }
        return;
      case 'reply': {
        const entry = this.pending.get(frame.req_id);
        if (entry) {
          entry.onReply(frame.reply);
        }
        return;
      }
      case 'done': {
        const entry = this.pending.get(frame.req_id);
        if (entry) {
          this.pending.delete(frame.req_id);
          entry.resolve();
        }
        return;
      }
      case 'error': {
        if (frame.req_id) {
          const entry = this.pending.get(frame.req_id);
          if (entry) {
            this.pending.delete(frame.req_id);
            entry.reject(new Error(frame.message));
          }
        }
        return;
      }
    }
  }

  private openSocket(): void {
    this.setState('connecting');
    let sock: WebSocketLike;
    try {
      sock = this.factory(this.urlProvider());
    } catch {
      this.scheduleReconnect();
      return;
    }
    this.ws = sock;

    sock.onopen = () => {
      if (this.ws !== sock) return;
      this.reconnectAttempts = 0;
      this.setState('connected');
      this.startPingTimer();
    };

    sock.onmessage = (ev) => {
      if (this.ws !== sock) return;
      if (typeof ev.data === 'string') {
        this.handleRawMessage(ev.data);
      }
    };

    sock.onerror = () => {
      // Close handler manages reconnect cleanly.
    };

    sock.onclose = (ev) => {
      if (this.ws !== sock) return;
      this.ws = null;
      this.clearPingTimer();
      this.failAllPending('WebSocket connection closed');
      this.setState('disconnected');
      if (ev && ev.code === 4401) {
        this.shouldConnect = false;
        this.clearReconnectTimer();
        for (const listener of this.unauthorizedListeners) {
          listener();
        }
        return;
      }
      if (this.shouldConnect) {
        this.scheduleReconnect();
      }
    };
  }

  private sendFrame(frame: WsClientFrame): boolean {
    if (!this.ws || this.ws.readyState !== WS_OPEN) return false;
    try {
      this.ws.send(JSON.stringify(frame));
      return true;
    } catch {
      return false;
    }
  }

  private startPingTimer(): void {
    this.clearPingTimer();
    this.pingTimer = setInterval(() => {
      this.sendFrame({ op: 'ping', ts_ms: Date.now() });
    }, PING_INTERVAL_MS);
  }

  private clearPingTimer(): void {
    if (this.pingTimer !== null) {
      clearInterval(this.pingTimer);
      this.pingTimer = null;
    }
  }

  private scheduleReconnect(): void {
    this.clearReconnectTimer();
    const exp = Math.min(MAX_RECONNECT_MS, BASE_RECONNECT_MS * 2 ** this.reconnectAttempts);
    const jitter = Math.floor(Math.random() * Math.max(100, exp * 0.3));
    this.reconnectAttempts = Math.min(this.reconnectAttempts + 1, 8);
    this.reconnectTimer = setTimeout(() => {
      this.reconnectTimer = null;
      if (this.shouldConnect) {
        this.openSocket();
      }
    }, exp + jitter);
  }

  private clearReconnectTimer(): void {
    if (this.reconnectTimer !== null) {
      clearTimeout(this.reconnectTimer);
      this.reconnectTimer = null;
    }
  }

  private failAllPending(reason: string): void {
    for (const [, entry] of this.pending) {
      entry.reject(new Error(reason));
    }
    this.pending.clear();
  }

  private setState(next: WsConnectionState): void {
    if (this.state === next) return;
    this.state = next;
    for (const listener of this.stateListeners) {
      listener(next);
    }
  }
}

export const dashboardWs = new DashboardWsClient();
