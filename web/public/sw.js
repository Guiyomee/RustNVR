// Minimal service worker for RustNVR.
//
// Its only purpose is to make the interface an installable web app (PWA):
// browsers show "Install" and open it full-screen (standalone) only when a
// service worker with a fetch handler is registered. RustNVR is a live view of
// its own server, so this worker caches nothing — it always goes to the
// network, which also means a new version is picked up immediately with no
// stale UI to clear. It takes control of open pages as soon as it activates.

self.addEventListener('install', () => {
  self.skipWaiting();
});

self.addEventListener('activate', (event) => {
  event.waitUntil(self.clients.claim());
});

// Pass-through fetch handler: required for the install prompt, caches nothing.
self.addEventListener('fetch', () => {
  // Let the request go to the network as usual.
});
