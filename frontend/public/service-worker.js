const cacheName = "tracksmith-offline-v1";
const offlinePage = "/offline.html";
const offlineScript = "/offline.js";

self.addEventListener("install", (event) => {
  event.waitUntil(
    caches
      .open(cacheName)
      .then((cache) => cache.addAll([offlinePage, offlineScript]))
      .then(() => self.skipWaiting()),
  );
});

self.addEventListener("activate", (event) => {
  event.waitUntil(self.clients.claim());
});

self.addEventListener("fetch", (event) => {
  const url = new URL(event.request.url);
  if (url.origin !== self.location.origin || event.request.method !== "GET")
    return;
  if (
    event.request.mode === "navigate" &&
    (url.pathname === "/" || url.pathname === "/index.html")
  ) {
    event.respondWith(
      fetch(event.request).catch(async () => {
        const cache = await caches.open(cacheName);
        return (await cache.match(offlinePage)) ?? Response.error();
      }),
    );
  } else if (url.pathname === offlineScript) {
    event.respondWith(
      caches.open(cacheName).then(async (cache) =>
        (await cache.match(offlineScript)) ?? fetch(event.request),
      ),
    );
  }
});
