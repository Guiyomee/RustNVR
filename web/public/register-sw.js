// Registers the PWA service worker. In its own file (not inline in the page)
// because the Content-Security-Policy is script-src 'self' with no
// 'unsafe-inline': an inline script would be blocked. The path "sw.js" is
// relative, so it also works behind the Home Assistant ingress prefix.
if ('serviceWorker' in navigator) {
  window.addEventListener('load', function () {
    navigator.serviceWorker.register('sw.js').catch(function () {});
  });
}
