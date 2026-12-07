import { mount } from 'svelte';
import './app.css';
import App from './App.svelte';

// Apply OS color scheme synchronously before first mount (CSP-safe, zero inline script).
if (typeof window !== 'undefined' && window.matchMedia?.('(prefers-color-scheme: dark)').matches) {
  document.documentElement.setAttribute('data-theme', 'dark');
}

const app = mount(App, {
  target: document.getElementById('app')!,
});

export default app;
