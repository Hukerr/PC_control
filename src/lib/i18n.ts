import type { AppLanguage } from './types';

const CJK_RE = /[\u4e00-\u9fff]/;
const SKIP_TAGS = new Set(['SCRIPT', 'STYLE', 'NOSCRIPT', 'TEXTAREA', 'PRE']);
const TRANSLATABLE_ATTRS = ['title', 'placeholder', 'aria-label'] as const;

type TranslatorFn = (zh: string) => string;

let activeLang: AppLanguage = 'zh-CN';
let loadSeq = 0;
let cachedTranslator: TranslatorFn | null = null;
let observer: MutationObserver | null = null;
let applying = false;

// Original Chinese baselines so switching back to zh-CN restores 100% cleanly.
const origText = new WeakMap<Text, string>();
const lastTranslatedText = new WeakMap<Text, string>();
const trackedTexts = new Set<Text>();

const origAttrs = new WeakMap<Element, Map<string, string>>();
const lastTranslatedAttrs = new WeakMap<Element, Map<string, string>>();
const trackedAttrEls = new Set<Element>();

export function getCurrentLanguage(): AppLanguage {
  return activeLang;
}

export function isEnglish(): boolean {
  return activeLang === 'en-US';
}

export function normalizeLanguage(lang: string | null | undefined): AppLanguage {
  return lang === 'en-US' ? 'en-US' : 'zh-CN';
}

function isSkippedElement(el: Element | null): boolean {
  let cur: Element | null = el;
  while (cur) {
    if (SKIP_TAGS.has(cur.tagName)) return true;
    if (cur.hasAttribute('data-no-i18n')) return true;
    if ((cur as HTMLElement).isContentEditable) return true;
    cur = cur.parentElement;
  }
  return false;
}

function translatePreservingSpace(raw: string, fn: TranslatorFn): string {
  const m = raw.match(/^(\s*)([\s\S]*?)(\s*)$/);
  if (!m || !m[2]) return raw;
  const translated = fn(m[2]);
  if (translated === m[2]) return raw;
  return `${m[1]}${translated}${m[3]}`;
}

function processTextNode(node: Text, fn: TranslatorFn) {
  const current = node.data;
  if (!current || !CJK_RE.test(current)) return;
  if (lastTranslatedText.get(node) === current) return;
  if (isSkippedElement(node.parentElement)) return;

  origText.set(node, current);
  const next = translatePreservingSpace(current, fn);
  if (next !== current) {
    node.data = next;
    lastTranslatedText.set(node, next);
    trackedTexts.add(node);
  }
}

function processElementAttrs(el: Element, fn: TranslatorFn) {
  if (isSkippedElement(el)) return;
  for (const attr of TRANSLATABLE_ATTRS) {
    const val = el.getAttribute(attr);
    if (!val || !CJK_RE.test(val)) continue;
    let lastMap = lastTranslatedAttrs.get(el);
    if (lastMap?.get(attr) === val) continue;

    let origMap = origAttrs.get(el);
    if (!origMap) {
      origMap = new Map();
      origAttrs.set(el, origMap);
    }
    origMap.set(attr, val);

    const next = translatePreservingSpace(val, fn);
    if (next !== val) {
      el.setAttribute(attr, next);
      if (!lastMap) {
        lastMap = new Map();
        lastTranslatedAttrs.set(el, lastMap);
      }
      lastMap.set(attr, next);
      trackedAttrEls.add(el);
    }
  }
}

function walkSubtree(root: Node, fn: TranslatorFn) {
  if (root.nodeType === Node.TEXT_NODE) {
    processTextNode(root as Text, fn);
    return;
  }
  if (root.nodeType !== Node.ELEMENT_NODE && root.nodeType !== Node.DOCUMENT_FRAGMENT_NODE) {
    return;
  }
  if (root.nodeType === Node.ELEMENT_NODE) {
    const el = root as Element;
    if (isSkippedElement(el)) return;
    processElementAttrs(el, fn);
  }
  const walker = document.createTreeWalker(
    root,
    NodeFilter.SHOW_ELEMENT | NodeFilter.SHOW_TEXT,
  );
  let cur: Node | null = walker.nextNode();
  while (cur) {
    if (cur.nodeType === Node.TEXT_NODE) {
      processTextNode(cur as Text, fn);
    } else if (cur.nodeType === Node.ELEMENT_NODE) {
      processElementAttrs(cur as Element, fn);
    }
    cur = walker.nextNode();
  }
}

function pruneDisconnected() {
  if (trackedTexts.size > 1200) {
    for (const node of trackedTexts) {
      if (!node.isConnected) trackedTexts.delete(node);
    }
  }
  if (trackedAttrEls.size > 600) {
    for (const el of trackedAttrEls) {
      if (!el.isConnected) trackedAttrEls.delete(el);
    }
  }
}

function stopObserverAndRestore() {
  if (observer) {
    observer.disconnect();
    observer = null;
  }
  for (const node of trackedTexts) {
    const orig = origText.get(node);
    if (orig !== undefined && node.isConnected && node.data === lastTranslatedText.get(node)) {
      node.data = orig;
    }
    lastTranslatedText.delete(node);
  }
  trackedTexts.clear();

  for (const el of trackedAttrEls) {
    const origMap = origAttrs.get(el);
    const lastMap = lastTranslatedAttrs.get(el);
    if (origMap && el.isConnected) {
      for (const [attr, origVal] of origMap) {
        if (el.getAttribute(attr) === lastMap?.get(attr)) {
          el.setAttribute(attr, origVal);
        }
      }
    }
    lastTranslatedAttrs.delete(el);
  }
  trackedAttrEls.clear();
}

function startEnglishObserver(fn: TranslatorFn) {
  if (typeof document === 'undefined' || !document.body) return;
  applying = true;
  try {
    walkSubtree(document.body, fn);
  } finally {
    applying = false;
  }

  if (observer) {
    observer.takeRecords();
    return;
  }

  observer = new MutationObserver((records) => {
    if (applying || activeLang !== 'en-US') return;
    applying = true;
    try {
      for (const r of records) {
        if (r.type === 'characterData' && r.target.nodeType === Node.TEXT_NODE) {
          processTextNode(r.target as Text, fn);
        } else if (r.type === 'attributes' && r.target.nodeType === Node.ELEMENT_NODE) {
          processElementAttrs(r.target as Element, fn);
        } else if (r.type === 'childList') {
          for (const added of r.addedNodes) {
            walkSubtree(added, fn);
          }
        }
      }
      pruneDisconnected();
    } finally {
      observer?.takeRecords();
      applying = false;
    }
  });

  observer.observe(document.body, {
    childList: true,
    subtree: true,
    characterData: true,
    attributes: true,
    attributeFilter: [...TRANSLATABLE_ATTRS],
  });
}

export async function applyAppLanguage(rawLang: string | null | undefined): Promise<void> {
  const lang = normalizeLanguage(rawLang);
  activeLang = lang;
  const seq = ++loadSeq;

  if (typeof document !== 'undefined') {
    document.documentElement.lang = lang;
    document.documentElement.setAttribute('data-lang', lang);
  }
  try {
    window.localStorage.setItem('windeck_lang', lang);
  } catch {
    // ignore storage errors
  }

  if (lang === 'zh-CN') {
    stopObserverAndRestore();
    return;
  }

  if (!cachedTranslator) {
    const mod = await import('./i18n-en');
    cachedTranslator = mod.translateZhToEn;
  }
  if (seq !== loadSeq || activeLang !== 'en-US') return;
  startEnglishObserver(cachedTranslator);
}

export function destroyI18n() {
  loadSeq += 1;
  if (observer) {
    observer.disconnect();
    observer = null;
  }
}
