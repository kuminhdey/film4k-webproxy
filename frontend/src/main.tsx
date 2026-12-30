import React from 'react';
import ReactDOM from 'react-dom/client';
import App from './App';
import { ErrorBoundary } from './components/ErrorBoundary';
import { recoverFromStaleChunk } from './utils/chunkRecovery';
import './index.css';

// Auto-recover when Vite fails to preload a hashed chunk after a new deploy
if (typeof window !== 'undefined') {
  window.addEventListener('vite:preloadError', (event) => {
    event.preventDefault();
    recoverFromStaleChunk();
  });
}

// Reset one-shot stale-chunk cache-heal latch after clean JS boot (`FE-05`)
try {
  sessionStorage.removeItem('bofilm_cache_healed');
} catch {
  // ignore private storage restrictions
}

ReactDOM.createRoot(document.getElementById('root')!).render(
  <React.StrictMode>
    <ErrorBoundary fallbackTitle="Đã xảy ra sự cố khi tải Bơ Film Avocado Cinema">
      <App />
    </ErrorBoundary>
  </React.StrictMode>
);

// PWA Service Worker Registration & Live Cache Busting
if (typeof window !== 'undefined' && 'serviceWorker' in navigator && import.meta.env.PROD) {
  // Guard reload so first-visit SW install (`skipWaiting` + `clients.claim`) NEVER forces a double-load (`ADM-02`)
  const hadExistingController = Boolean(navigator.serviceWorker.controller);
  let refreshing = false;
  navigator.serviceWorker.addEventListener('controllerchange', () => {
    if (hadExistingController && !refreshing) {
      refreshing = true;
      window.location.reload();
    }
  });

  window.addEventListener('load', () => {
    navigator.serviceWorker
      .register('/sw.js')
      .then((reg) => {
        // Check for updates on every page load
        reg.update().catch(() => {});
      })
      .catch((err) => {
        console.warn('PWA service worker registration failed:', err);
      });
  });

  // Global cache purger utility
  (window as unknown as { bofilmResetCache: () => Promise<void> }).bofilmResetCache = async () => {
    if ('serviceWorker' in navigator) {
      const regs = await navigator.serviceWorker.getRegistrations();
      for (const reg of regs) {
        await reg.unregister();
      }
    }
    if ('caches' in window) {
      const keys = await caches.keys();
      for (const key of keys) {
        await caches.delete(key);
      }
    }
    window.location.reload();
  };
}
