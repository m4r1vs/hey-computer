import {
  getVapidKey,
  sendTestPush,
  subscribePushServer,
  unsubscribePushServer,
} from './api';

export interface PushStatus {
  supported: boolean;
  serverEnabled: boolean;
  permission: NotificationPermission | 'unsupported';
  subscribed: boolean;
}

/**
 * Decodes a base64url-encoded VAPID public key (65-byte uncompressed SEC1 P-256 point)
 * into a Uint8Array backed by a concrete ArrayBuffer for PushManager.subscribe().
 */
export function urlBase64ToUint8Array(base64String: string): Uint8Array<ArrayBuffer> {
  const trimmed = base64String.trim();
  const padding = '='.repeat((4 - (trimmed.length % 4)) % 4);
  const base64 = (trimmed + padding).replace(/-/g, '+').replace(/_/g, '/');
  const rawData = atob(base64);
  const buffer = new ArrayBuffer(rawData.length);
  const outputArray = new Uint8Array(buffer);
  for (let i = 0; i < rawData.length; i += 1) {
    outputArray[i] = rawData.charCodeAt(i);
  }
  return outputArray;
}

export function isPushSupported(): boolean {
  return (
    typeof window !== 'undefined' &&
    'serviceWorker' in navigator &&
    'PushManager' in window &&
    'Notification' in window
  );
}

export async function registerServiceWorker(): Promise<ServiceWorkerRegistration | null> {
  if (!isPushSupported()) return null;
  try {
    return await navigator.serviceWorker.register('/sw.js', { scope: '/' });
  } catch {
    return null;
  }
}

export async function getPushStatus(): Promise<PushStatus> {
  const supported = isPushSupported();
  let serverEnabled = false;
  try {
    const keyInfo = await getVapidKey();
    serverEnabled = keyInfo.enabled && Boolean(keyInfo.public_key);
  } catch {
    serverEnabled = false;
  }

  if (!supported) {
    return {
      supported: false,
      serverEnabled,
      permission: 'unsupported',
      subscribed: false,
    };
  }

  let subscribed = false;
  try {
    const reg = await navigator.serviceWorker.getRegistration('/');
    if (reg) {
      const sub = await reg.pushManager.getSubscription();
      subscribed = sub !== null;
    }
  } catch {
    subscribed = false;
  }

  return {
    supported: true,
    serverEnabled,
    permission: Notification.permission,
    subscribed,
  };
}

export async function enablePushNotifications(label = 'Dashboard PWA'): Promise<PushStatus> {
  if (!isPushSupported()) {
    throw new Error('Web Push is not supported in this browser.');
  }
  const keyInfo = await getVapidKey();
  if (!keyInfo.enabled || !keyInfo.public_key) {
    throw new Error('Web Push is not enabled on the server.');
  }

  const permission = await Notification.requestPermission();
  if (permission !== 'granted') {
    throw new Error('Notification permission was not granted.');
  }

  const reg =
    (await navigator.serviceWorker.getRegistration('/')) ?? (await registerServiceWorker());
  if (!reg) {
    throw new Error('Failed to register service worker.');
  }

  const readyReg = await navigator.serviceWorker.ready;
  let sub = await readyReg.pushManager.getSubscription();
  if (!sub) {
    sub = await readyReg.pushManager.subscribe({
      userVisibleOnly: true,
      applicationServerKey: urlBase64ToUint8Array(keyInfo.public_key),
    });
  }

  const json = sub.toJSON();
  const p256dh = json.keys?.p256dh;
  const auth = json.keys?.auth;
  if (!sub.endpoint || !p256dh || !auth) {
    throw new Error('Browser push subscription did not include required encryption keys.');
  }

  await subscribePushServer({
    endpoint: sub.endpoint,
    keys: { p256dh, auth },
    label,
  });

  return getPushStatus();
}

export async function disablePushNotifications(): Promise<PushStatus> {
  if (!isPushSupported()) {
    return getPushStatus();
  }
  const reg = await navigator.serviceWorker.getRegistration('/');
  if (reg) {
    const sub = await reg.pushManager.getSubscription();
    if (sub) {
      try {
        await unsubscribePushServer(sub.endpoint);
      } finally {
        await sub.unsubscribe().catch(() => {});
      }
    }
  }
  return getPushStatus();
}

export async function triggerTestPush(): Promise<number> {
  const res = await sendTestPush();
  return res.delivered;
}
