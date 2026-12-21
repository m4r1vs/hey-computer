// Hey Computer PWA Service Worker
// Strictly handles lifecycle and Web Push notifications.
// NEVER caches /api/*, /v1/*, HTML, or authenticated payloads.

self.addEventListener('install', () => {
  self.skipWaiting();
});

self.addEventListener('activate', (event) => {
  event.waitUntil(self.clients.claim());
});

function sanitizeNotificationUrl(raw) {
  if (
    typeof raw !== 'string' ||
    !raw.startsWith('/') ||
    raw.startsWith('//') ||
    raw.includes('\\')
  ) {
    return '/#/threads';
  }
  try {
    const u = new URL(raw, self.location.origin);
    if (u.origin !== self.location.origin) {
      return '/#/threads';
    }
    return u.pathname + u.search + u.hash;
  } catch {
    return '/#/threads';
  }
}

self.addEventListener('push', (event) => {
  let title = 'Hey Computer';
  let body = 'New update available.';
  let tag = 'hc-notification';
  let url = '/#/threads';

  if (event.data) {
    try {
      const payload = event.data.json();
      if (payload && typeof payload === 'object') {
        if (typeof payload.title === 'string' && payload.title.trim()) {
          title = payload.title.slice(0, 120);
        }
        if (typeof payload.body === 'string' && payload.body.trim()) {
          body = payload.body.slice(0, 240);
        }
        if (typeof payload.tag === 'string' && payload.tag.trim()) {
          tag = payload.tag.slice(0, 64);
        }
        url = sanitizeNotificationUrl(payload.url);
      }
    } catch {
      try {
        const text = event.data.text();
        if (text && text.trim()) {
          body = text.trim().slice(0, 240);
        }
      } catch {
        // Ignore unreadable push body.
      }
    }
  }

  event.waitUntil(
    self.registration.showNotification(title, {
      body,
      tag,
      icon: '/icons/icon-192.png',
      badge: '/icons/icon-192.png',
      data: { url },
    })
  );
});

self.addEventListener('notificationclick', (event) => {
  event.notification.close();
  const targetPath = sanitizeNotificationUrl(event.notification.data && event.notification.data.url);
  const targetUrl = new URL(targetPath, self.location.origin).href;

  event.waitUntil(
    self.clients.matchAll({ type: 'window', includeUncontrolled: true }).then((clients) => {
      for (const client of clients) {
        if (client.url.startsWith(self.location.origin) && 'focus' in client) {
          return client.focus().then((focused) => {
            if (focused && 'navigate' in focused) {
              return focused.navigate(targetUrl).catch(() => focused);
            }
            return focused;
          });
        }
      }
      if (self.clients.openWindow) {
        return self.clients.openWindow(targetUrl);
      }
      return undefined;
    })
  );
});
