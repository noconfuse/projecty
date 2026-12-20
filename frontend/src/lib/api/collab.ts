// Custom WebSocket provider that speaks the backend's y-protocol + JSON auth handshake.
//
// Backend wire format (see backend/src/modules/wiki/collab.rs):
//   Client→Server first frame (10s timeout): TEXT {"type":"auth","token":"<JWT>"}
//   All subsequent frames are BINARY y-protocol:
//     Update bidirectional:  [0, 1, ...update_bytes_v1...]
//     SyncStep2 server→client: [0, 2, sv_len_be_2, diff_len_be_2, ...diff_bytes...]
//     Error server→client:  [5, ...json_bytes...]
//     Awareness client→server: [1, ...encoded_awareness_update...]  (server 纯转发给其他 peers)
//     Awareness query server→client: [1]  (单字节, 收到后需重发本地 awareness state)
//
// update_bytes_v1 uses Yjs 1.x binary update encoding (compatible with yrs Update::decode_v1).

import * as Y from 'yjs';
import {
  Awareness,
  applyAwarenessUpdate,
  encodeAwarenessUpdate,
  removeAwarenessStates
} from 'y-protocols/awareness';

export type CollabProviderEvents = {
  status: { status: 'connecting' | 'connected' | 'synced' | 'disconnected' | 'error'; message?: string };
  synced: { synced: boolean };
  message: { type: 'error'; message: string };
  /** 权限热变更:write=false 进入只读态;write=true 恢复;initial=true 为握手初始帧(应静默处理) */
  perm_changed: { write: boolean; initial: boolean };
  /** 权限被收回:服务端已断开连接 */
  evicted: Record<string, never>;
};

type Listener<K extends keyof CollabProviderEvents> = (ev: CollabProviderEvents[K]) => void;

export class YjsCollabProvider {
  ws: WebSocket | null = null;
  doc: Y.Doc;
  docId: string;
  token: string;
  url: string;
  awareness: Awareness;
  private _synced = false;
  private _writeEnabled = true;
  private _listeners = new Map<keyof CollabProviderEvents, Set<Listener<any>>>();
  private _onDocUpdate: ((update: Uint8Array, origin: unknown) => void) | null = null;
  private _onAwarenessUpdate: ((changes: { added: number[]; updated: number[]; removed: number[] }, origin: unknown) => void) | null = null;

  constructor(docId: string, doc: Y.Doc, token: string, wsBase: string) {
    this.docId = docId;
    this.doc = doc;
    this.token = token;
    this.url = `${wsBase}/api/v1/wiki/collab?doc=${docId}`;
    this.awareness = new Awareness(doc);
  }

  get synced() { return this._synced; }

  on<K extends keyof CollabProviderEvents>(event: K, fn: Listener<K>) {
    if (!this._listeners.has(event)) this._listeners.set(event, new Set());
    this._listeners.get(event)!.add(fn);
    return () => this.off(event, fn);
  }
  off<K extends keyof CollabProviderEvents>(event: K, fn: Listener<K>) {
    this._listeners.get(event)?.delete(fn);
  }
  private _emit<K extends keyof CollabProviderEvents>(event: K, data: CollabProviderEvents[K]) {
    this._listeners.get(event)?.forEach((fn) => fn(data));
  }

  connect() {
    this._emit('status', { status: 'connecting' });
    try {
      this.ws = new WebSocket(this.url);
    } catch (e) {
      this._emit('status', { status: 'error', message: String(e) });
      return;
    }
    this.ws.binaryType = 'arraybuffer';

    this.ws.onopen = () => {
      // 10s auth 窗口
      this._emit('status', { status: 'connected' });
      this.ws!.send(JSON.stringify({ type: 'auth', token: this.token }));

      // 订阅 doc 更新 → 编码 yjs Update 发给后端
      this._onDocUpdate = (update: Uint8Array, origin: unknown) => {
        if (origin === this) return;
        if (!this._writeEnabled) return; // 只读态: 不发 update
        if (this.ws?.readyState === WebSocket.OPEN) {
          // [0, 1, ...update_bytes]
          const frame = new Uint8Array(2 + update.byteLength);
          frame[0] = 0;
          frame[1] = 1;
          frame.set(update, 2);
          this.ws.send(frame);
        }
      };
      this.doc.on('update', this._onDocUpdate);

      // 订阅 awareness 变更 → 编码后发 [1, ...update] 给后端纯转发
      this._onAwarenessUpdate = ({ added, updated, removed }, origin: unknown) => {
        if (origin === this) return;
        const changed = added.concat(updated, removed);
        if (changed.length === 0) return;
        if (this.ws?.readyState === WebSocket.OPEN) {
          const update = encodeAwarenessUpdate(this.awareness, changed);
          const frame = new Uint8Array(1 + update.byteLength);
          frame[0] = 1;
          frame.set(update, 1);
          this.ws.send(frame);
        }
      };
      this.awareness.on('update', this._onAwarenessUpdate);

      // 主动广播一次本地 state (可能为 null, 但能让对端感知 clientID 存在)
      if (this.ws?.readyState === WebSocket.OPEN) {
        const update = encodeAwarenessUpdate(this.awareness, [this.doc.clientID]);
        const frame = new Uint8Array(1 + update.byteLength);
        frame[0] = 1;
        frame.set(update, 1);
        this.ws.send(frame);
      }
    };

    this.ws.onmessage = async (ev: MessageEvent) => {
      // 等 sync 握手
      if (!this._synced) {
        await new Promise<void>((res) => setTimeout(res, 0));
      }
      if (typeof ev.data === 'string') {
        // 意外文本帧
        try {
          const msg = JSON.parse(ev.data);
          if (msg?.type === 'error') this._emit('message', { type: 'error', message: msg.message });
        } catch { /* ignore */ }
        return;
      }
      const data = new Uint8Array(ev.data);
      if (data.length < 1) return;

      // Awareness 帧: [1] = query (重发本地 state); [1, ...update] = 远端 state
      if (data[0] === 1) {
        if (data.length === 1) {
          // query: 重发本地 state
          if (this.ws?.readyState === WebSocket.OPEN) {
            const update = encodeAwarenessUpdate(this.awareness, [this.doc.clientID]);
            const frame = new Uint8Array(1 + update.byteLength);
            frame[0] = 1;
            frame.set(update, 1);
            this.ws.send(frame);
          }
        } else {
          applyAwarenessUpdate(this.awareness, data.slice(1), this);
        }
        return;
      }
      if (data.length < 2) return;

      // Error frame: [5, ...json bytes]
      if (data[0] === 5) {
        try {
          const msg = JSON.parse(new TextDecoder().decode(data.slice(1)));
          this._emit('message', { type: 'error', message: msg.message || 'server error' });
        } catch { /* ignore */ }
        return;
      }

      // PermChanged frame: [6, ...json bytes]
      if (data[0] === 6) {
        try {
          const msg = JSON.parse(new TextDecoder().decode(data.slice(1)));
          this._writeEnabled = !!msg.write;
          this._emit('perm_changed', { write: this._writeEnabled, initial: !!msg.initial });
        } catch { /* ignore */ }
        return;
      }

      // Evicted frame: [7, ...json bytes]
      if (data[0] === 7) {
        this._writeEnabled = false;
        this._emit('evicted', {});
        this.disconnect();
        return;
      }

      if (data[0] !== 0) return;

      // y-protocol frames with first byte 0:
      //   SyncStep2  = [0, 2, sv(be2), diff(be2), ...diff]
      //   Update     = [0, 1, ...update_bytes]
      switch (data[1]) {
        case 1: {
          // Update: [0, 1, ...update_bytes_v1]
          const updateBytes = data.slice(2);
          Y.applyUpdate(this.doc, updateBytes, this);
          break;
        }
        case 2: {
          // SyncStep2: [0, 2, sv_len_be_2, diff_len_be_2, ...diff]
          if (data.length < 6) break;
          const svLen = (data[2] << 8) | data[3];
          const diffLen = (data[4] << 8) | data[5];
          const diffStart = 6 + svLen;
          const diff = data.slice(diffStart, diffStart + diffLen);
          Y.applyUpdate(this.doc, diff, this);
          if (!this._synced) {
            this._synced = true;
            this._emit('synced', { synced: true });
            this._emit('status', { status: 'synced' });
          }
          break;
        }
      }
    };

    this.ws.onerror = () => {
      this._emit('status', { status: 'error', message: 'WebSocket error' });
    };

    this.ws.onclose = () => {
      if (this._onDocUpdate) this.doc.off('update', this._onDocUpdate);
      if (this._onAwarenessUpdate) this.awareness.off('update', this._onAwarenessUpdate);
      // 通知对端本地 state 失效 (本地立即生效, 对端靠各自断连超时清理)
      removeAwarenessStates(this.awareness, [this.doc.clientID], this);
      this._emit('status', { status: 'disconnected' });
    };
  }

  disconnect() {
    // 先广播本地 state 移除 (监听还在, origin 非 this 所以会真正发帧)
    removeAwarenessStates(this.awareness, [this.doc.clientID], 'local');
    if (this._onDocUpdate) this.doc.off('update', this._onDocUpdate);
    this._onDocUpdate = null;
    if (this._onAwarenessUpdate) this.awareness.off('update', this._onAwarenessUpdate);
    this._onAwarenessUpdate = null;
    this._emit('status', { status: 'disconnected' });
    this.ws?.close();
    this.ws = null;
    this._synced = false;
  }
}
