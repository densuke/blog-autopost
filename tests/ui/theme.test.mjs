// テーマ切替スクリプト (static/theme.js) とトークン定義 (static/theme.css) の検証テスト
import { test } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import vm from 'node:vm';
import { fileURLToPath } from 'node:url';

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');
const THEME_JS_PATH = path.join(ROOT, 'static/theme.js');
const THEME_CSS_PATH = path.join(ROOT, 'static/theme.css');

const EXPECTED_COLOR_TOKENS = [
  '--color-bg-page',
  '--color-bg-surface',
  '--color-bg-hover',
  '--color-text',
  '--color-text-sub',
  '--color-text-muted',
  '--color-border',
  '--color-divider',
  '--color-primary',
  '--color-on-primary',
  '--color-danger',
  '--color-on-danger',
  '--color-success',
  '--color-on-success',
  '--color-warning',
  '--color-on-warning',
  '--color-disabled-bg',
  '--color-disabled-text',
  '--color-focus-outline',
  '--color-focus-ring',
];

function createFakeButton(value) {
  const attrs = { 'data-theme-value': value };
  const listeners = {};
  return {
    getAttribute(name) {
      return Object.hasOwn(attrs, name) ? attrs[name] : null;
    },
    setAttribute(name, val) {
      attrs[name] = String(val);
    },
    addEventListener(type, fn) {
      (listeners[type] ||= []).push(fn);
    },
    click() {
      for (const fn of listeners.click || []) fn({ currentTarget: this });
    },
  };
}

function runThemeScript({
  stored = null,
  getThrows = false,
  setThrows = false,
  darkMatches = false,
  withButtons = true,
} = {}) {
  const rootAttrs = { 'data-theme': 'dark' };
  const docListeners = {};
  const mqListeners = [];
  const warnings = [];
  const store = new Map();
  if (stored !== null) store.set('blog-autopost-theme', stored);

  const buttons = withButtons
    ? ['auto', 'light', 'dark'].map((v) => createFakeButton(v))
    : [];

  const mq = {
    matches: darkMatches,
    addEventListener(type, fn) {
      if (type === 'change') mqListeners.push(fn);
    },
    removeEventListener(type, fn) {
      const idx = mqListeners.indexOf(fn);
      if (idx >= 0) mqListeners.splice(idx, 1);
    },
  };

  const document = {
    documentElement: {
      getAttribute(name) {
        return Object.hasOwn(rootAttrs, name) ? rootAttrs[name] : null;
      },
      setAttribute(name, val) {
        rootAttrs[name] = String(val);
      },
    },
    querySelectorAll(selector) {
      if (selector === '[data-theme-value]') return buttons;
      return [];
    },
    addEventListener(type, fn) {
      (docListeners[type] ||= []).push(fn);
    },
  };

  const localStorage = {
    getItem(key) {
      if (getThrows) throw new Error('storage read error');
      return store.has(key) ? store.get(key) : null;
    },
    setItem(key, val) {
      if (setThrows) throw new Error('storage write error');
      store.set(key, String(val));
    },
  };

  const context = {
    document,
    localStorage,
    matchMedia: () => mq,
    console: {
      warn: (...args) => warnings.push(args.join(' ')),
      error: () => {},
    },
  };
  context.window = context;

  const code = fs.readFileSync(THEME_JS_PATH, 'utf8');
  vm.runInNewContext(code, context, { filename: 'static/theme.js' });

  return {
    root: document.documentElement,
    buttons,
    store,
    warnings,
    context,
    dispatchDOMContentLoaded() {
      for (const fn of docListeners.DOMContentLoaded || []) fn();
    },
    triggerMediaChange(nextDark) {
      mq.matches = nextDark;
      for (const fn of mqListeners) fn({ matches: nextDark });
    },
  };
}

test('保存値 light / dark / 不正値 / なし / 読み出し例外 の5通りでテーマが確定する', () => {
  const light = runThemeScript({ stored: 'light', darkMatches: true });
  assert.equal(light.root.getAttribute('data-theme-pref'), 'light');
  assert.equal(light.root.getAttribute('data-theme'), 'light');

  const dark = runThemeScript({ stored: 'dark', darkMatches: false });
  assert.equal(dark.root.getAttribute('data-theme-pref'), 'dark');
  assert.equal(dark.root.getAttribute('data-theme'), 'dark');

  const invalid = runThemeScript({ stored: 'purple', darkMatches: true });
  assert.equal(invalid.root.getAttribute('data-theme-pref'), 'auto');
  assert.equal(invalid.root.getAttribute('data-theme'), 'dark');

  const none = runThemeScript({ stored: null, darkMatches: false });
  assert.equal(none.root.getAttribute('data-theme-pref'), 'auto');
  assert.equal(none.root.getAttribute('data-theme'), 'light');

  const readError = runThemeScript({ getThrows: true, darkMatches: true });
  assert.equal(readError.root.getAttribute('data-theme-pref'), 'auto');
  assert.equal(readError.root.getAttribute('data-theme'), 'dark');
});

test('window への公開や export が存在しない', () => {
  const env = runThemeScript({ stored: 'light' });
  assert.equal(env.context.THEME_STORAGE_KEY, undefined);
  assert.equal(env.context.applyStoredTheme, undefined);
  assert.equal(env.context.applyTailwindSlatePalette, undefined);
});

test('ボタンクリックで blog-autopost-theme に保存し aria-pressed を1つだけ true にする', () => {
  const env = runThemeScript({ stored: null, darkMatches: false });
  env.dispatchDOMContentLoaded();

  const [autoBtn, lightBtn, darkBtn] = env.buttons;
  assert.equal(autoBtn.getAttribute('aria-pressed'), 'true');
  assert.equal(lightBtn.getAttribute('aria-pressed'), 'false');
  assert.equal(darkBtn.getAttribute('aria-pressed'), 'false');

  darkBtn.click();
  assert.equal(env.store.get('blog-autopost-theme'), 'dark');
  assert.equal(env.root.getAttribute('data-theme-pref'), 'dark');
  assert.equal(env.root.getAttribute('data-theme'), 'dark');
  assert.equal(autoBtn.getAttribute('aria-pressed'), 'false');
  assert.equal(lightBtn.getAttribute('aria-pressed'), 'false');
  assert.equal(darkBtn.getAttribute('aria-pressed'), 'true');

  lightBtn.click();
  assert.equal(env.store.get('blog-autopost-theme'), 'light');
  assert.equal(env.root.getAttribute('data-theme-pref'), 'light');
  assert.equal(env.root.getAttribute('data-theme'), 'light');
  assert.equal(autoBtn.getAttribute('aria-pressed'), 'false');
  assert.equal(lightBtn.getAttribute('aria-pressed'), 'true');
  assert.equal(darkBtn.getAttribute('aria-pressed'), 'false');
});

test('テーマ切替ボタンが存在しないページでも DOMContentLoaded でエラーにならない', () => {
  const env = runThemeScript({ stored: 'dark', withButtons: false });
  assert.doesNotThrow(() => env.dispatchDOMContentLoaded());
  assert.equal(env.root.getAttribute('data-theme'), 'dark');
});

test('localStorage への保存例外時も警告を出して表示切替を継続する', () => {
  const env = runThemeScript({ stored: 'dark', setThrows: true });
  env.dispatchDOMContentLoaded();

  const [autoBtn, lightBtn, darkBtn] = env.buttons;
  lightBtn.click();

  assert.equal(env.warnings.length, 1);
  assert.equal(env.root.getAttribute('data-theme-pref'), 'light');
  assert.equal(env.root.getAttribute('data-theme'), 'light');
  assert.equal(autoBtn.getAttribute('aria-pressed'), 'false');
  assert.equal(lightBtn.getAttribute('aria-pressed'), 'true');
  assert.equal(darkBtn.getAttribute('aria-pressed'), 'false');
});

test('OS 設定変更には auto のときだけ追従し、light 固定時は追従しない', () => {
  const autoEnv = runThemeScript({ stored: null, darkMatches: false });
  autoEnv.dispatchDOMContentLoaded();
  assert.equal(autoEnv.root.getAttribute('data-theme'), 'light');

  autoEnv.triggerMediaChange(true);
  assert.equal(autoEnv.root.getAttribute('data-theme-pref'), 'auto');
  assert.equal(autoEnv.root.getAttribute('data-theme'), 'dark');

  autoEnv.triggerMediaChange(false);
  assert.equal(autoEnv.root.getAttribute('data-theme'), 'light');

  const lightEnv = runThemeScript({ stored: 'light', darkMatches: false });
  lightEnv.dispatchDOMContentLoaded();
  assert.equal(lightEnv.root.getAttribute('data-theme'), 'light');

  lightEnv.triggerMediaChange(true);
  assert.equal(lightEnv.root.getAttribute('data-theme-pref'), 'light');
  assert.equal(lightEnv.root.getAttribute('data-theme'), 'light');
});

test('theme.css のライトとダークで --color-* トークン名集合が一致し 20 種すべて揃う', () => {
  const css = fs.readFileSync(THEME_CSS_PATH, 'utf8');

  function extractTokens(themeName) {
    const re = new RegExp(`html\\[data-theme="${themeName}"\\]\\s*\\{([^}]*)\\}`);
    const match = css.match(re);
    assert.ok(match, `html[data-theme="${themeName}"] ブロックが見つかりません`);
    const names = [...match[1].matchAll(/(--color-[a-z-]+)\s*:/g)].map((m) => m[1]);
    assert.equal(new Set(names).size, names.length, `${themeName} に重複トークンがあります`);
    return new Set(names);
  }

  const lightTokens = extractTokens('light');
  const darkTokens = extractTokens('dark');

  assert.deepEqual([...lightTokens].sort(), [...darkTokens].sort());
  assert.deepEqual([...lightTokens].sort(), [...EXPECTED_COLOR_TOKENS].sort());
});
