import { mount } from 'svelte';
import './app.css';
import App from './App.svelte';

// Apply cached or OS color scheme, glass tint & backdrop synchronously before first mount
// (CSP-safe, zero inline script, prevents bright startup flash).
if (typeof window !== 'undefined') {
  const readKey = (key: string) => {
    try {
      return window.localStorage.getItem(key);
    } catch {
      return null;
    }
  };
  const cachedTheme = readKey('windeck_theme');
  const resolved =
    cachedTheme === 'bebop' || cachedTheme === 'dark' || cachedTheme === 'light'
      ? cachedTheme
      : window.matchMedia?.('(prefers-color-scheme: dark)').matches
        ? 'dark'
        : 'light';
  const cachedTint = readKey('windeck_glass_tint');
  const tint =
    cachedTint === 'titanium' || cachedTint === 'warm' || cachedTint === 'dusk'
      ? cachedTint
      : 'dusk';
  const cachedBg = readKey('windeck_backdrop');
  const backdrop =
    resolved === 'bebop'
      ? 'solid'
      : cachedBg === 'mica' || cachedBg === 'solid' || cachedBg === 'acrylic'
        ? cachedBg
        : 'acrylic';

  const el = document.documentElement;
  el.setAttribute('data-theme', resolved);
  el.setAttribute('data-glass-tint', tint);
  el.setAttribute('data-backdrop', backdrop);
  el.setAttribute('data-backdrop-native', '0');
}

const app = mount(App, {
  target: document.getElementById('app')!,
});

export default app;
