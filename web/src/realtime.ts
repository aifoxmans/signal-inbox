// socket.io realtime client — single shared connection for the whole app.
//
// - JWT handshake auth (auth.token), server joins tenant room from claims.
// - Events: ready / channel.updated / channel.removed / qq.instance /
//   lead.created / lead.updated / notify / system.status.
// - Auto-reconnect (socket.io built-in, exponential backoff). On every
//   (re)connect after the first, local 'reconnected' fires so pages do
//   one full REST reconcile, then go back to incremental socket updates.
// - Fallback: if the socket cannot connect (e.g. nginx missing the
//   websocket Upgrade headers), `connected` stays false and pages use
//   useFallbackPoll() low-frequency polling; App shows a hint badge.
import { io, Socket } from 'socket.io-client';
import { useEffect, useRef, useState } from 'react';
import { getToken } from './api';

type Handler = (payload: any) => void;

let socket: Socket | null = null;
let connected = false;
let everConnected = false;
const handlers = new Map<string, Set<Handler>>();
const statusHandlers = new Set<(c: boolean) => void>();

function dispatch(event: string, payload: any) {
  handlers.get(event)?.forEach(fn => { try { fn(payload); } catch { /* page handler error must not kill socket */ } });
}
function setConnected(c: boolean) {
  if (connected === c) return;
  connected = c;
  statusHandlers.forEach(fn => fn(c));
}

export function connectRealtime() {
  const token = getToken();
  if (!token) return;
  if (socket) {
    // token may have changed (re-login): refresh auth and reconnect
    (socket as any).auth = { token };
    if (!socket.connected) socket.connect();
    return;
  }
  socket = io({
    path: '/socket.io',
    auth: { token },
    transports: ['websocket', 'polling'],
    reconnection: true,
    reconnectionDelay: 1000,
    reconnectionDelayMax: 15000,
    timeout: 10000,
  });
  socket.on('connect', () => {
    setConnected(true);
    if (everConnected) dispatch('reconnected', {});
    everConnected = true;
  });
  socket.on('disconnect', () => setConnected(false));
  socket.on('connect_error', () => setConnected(false));
  for (const ev of ['ready', 'channel.updated', 'channel.removed', 'qq.instance',
    'dialog.updated', 'chat.updated', 'lead.created', 'lead.updated', 'notify', 'system.status']) {
    socket.on(ev, (payload: any) => dispatch(ev, payload));
  }
}

export function disconnectRealtime() {
  socket?.disconnect();
  socket = null;
  everConnected = false;
  setConnected(false);
}

export const isRealtimeConnected = () => connected;

/** Subscribe to a realtime event; auto-unsubscribes on unmount. */
export function useRealtime(event: string, fn: Handler) {
  const ref = useRef(fn);
  ref.current = fn;
  useEffect(() => {
    const h: Handler = p => ref.current(p);
    if (!handlers.has(event)) handlers.set(event, new Set());
    handlers.get(event)!.add(h);
    return () => { handlers.get(event)?.delete(h); };
  }, [event]);
}

/** Live connection state for badges/hints. */
export function useRealtimeConnected(): boolean {
  const [c, setC] = useState(connected);
  useEffect(() => {
    setC(connected);
    const fn = (v: boolean) => setC(v);
    statusHandlers.add(fn);
    return () => { statusHandlers.delete(fn); };
  }, []);
  return c;
}

/**
 * Low-frequency polling ONLY while the socket is down (nginx not yet
 * configured for websockets, network outage...). When the socket is
 * up this never fires — all updates arrive via push.
 */
export function useFallbackPoll(fn: () => void, ms = 30000) {
  const up = useRealtimeConnected();
  const ref = useRef(fn);
  ref.current = fn;
  useEffect(() => {
    if (up) return;
    const t = setInterval(() => ref.current(), ms);
    return () => clearInterval(t);
  }, [up, ms]);
}
