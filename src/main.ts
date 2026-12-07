import { mount } from 'svelte';
import './app.css';
import App from './App.svelte';

// Apply cached or OS color scheme synchronously before first mount (CSP-safe, zero inline script).
if (typeof window !== 'undefined') {
  const cached = (() => {
    try {
      return window.localStorage.getItem('windeck_theme');
    } catch {
      return null;
    }
  })();
  if (cached === 'bebop' || cached === 'dark' || cached === 'light') {
    document.documentElement.setAttribute('data-theme', cached);
  } else if (window.matchMedia?.('(prefers-color-scheme: dark)').matches) {
    document.documentElement.setAttribute('data-theme', 'dark');
  }
}

const app = mount(App, {
  target: document.getElementById('app')!,
});

export default app;
