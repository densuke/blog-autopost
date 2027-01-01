// static/ 配下の静的ファイル構成・HTML契約・CSS/JS制約の検証テスト
import { test } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');
const STATIC_DIR = path.join(ROOT, 'static');

const EXPECTED_FILES = [
  'index.html',
  'login.html',
  'theme.css',
  'dashboard.css',
  'theme.js',
  'core.js',
  'ui.js',
  'app.js',
  'compose.js',
  'schedules.js',
  'edit.js',
];

const HTML_FILES = ['index.html', 'login.html'];
const CSS_FILES = ['theme.css', 'dashboard.css'];
const JS_FILES = EXPECTED_FILES.filter((f) => f.endsWith('.js'));
const ES_MODULES = ['app.js', 'compose.js', 'schedules.js', 'edit.js', 'ui.js', 'core.js'];

const ALLOWED_IMPORTS = {
  'app.js': new Set(['compose.js', 'schedules.js', 'core.js', 'ui.js']),
  'schedules.js': new Set(['edit.js', 'core.js', 'ui.js']),
  'compose.js': new Set(['core.js', 'ui.js']),
  'edit.js': new Set(['core.js', 'ui.js']),
  'ui.js': new Set(),
  'core.js': new Set(),
};

function readStatic(name) {
  return fs.readFileSync(path.join(STATIC_DIR, name), 'utf8');
}

function countLines(text) {
  if (text.length === 0) return 0;
  return text.replace(/\r?\n$/, '').split(/\r?\n/).length;
}

function stripHtmlComments(html) {
  return html.replace(/<!--[\s\S]*?-->/g, '');
}

function stripCssComments(css) {
  return css.replace(/\/\*[\s\S]*?\*\//g, '');
}

function stripJsComments(source) {
  return source.replace(
    /"(?:\\.|[^"\\])*"|'(?:\\.|[^'\\])*'|`(?:\\.|[^`\\])*`|\/\/[^\n]*|\/\*[\s\S]*?\*\//g,
    (match) => (match.startsWith('//') || match.startsWith('/*') ? '' : match),
  );
}

function extractTags(html) {
  return [...stripHtmlComments(html).matchAll(/<([a-zA-Z][a-zA-Z0-9-]*)((?:"[^"]*"|'[^']*'|[^>"'])*)>/g)].map((m) => ({
    tag: m[1].toLowerCase(),
    attrs: m[2] ?? '',
    raw: m[0],
    index: m.index ?? 0,
  }));
}

function extractAttrValues(attrs, attrName) {
  const re = new RegExp(`(?:^|\\s)${attrName}\\s*=\\s*(?:"([^"]*)"|'([^']*)'|([^\\s"'=<>\`]+))`, 'gi');
  return [...attrs.matchAll(re)].map((m) => m[1] ?? m[2] ?? m[3] ?? '');
}

function stripQuotedValues(attrs) {
  return attrs.replace(/"[^"]*"|'[^']*'/g, '""');
}

function collectHtmlIds(html) {
  const ids = [];
  for (const { attrs } of extractTags(html)) {
    for (const val of extractAttrValues(attrs, 'id')) {
      ids.push(val);
    }
  }
  return ids;
}

function collectAssetRefs(html) {
  const refs = [];
  for (const { attrs } of extractTags(html)) {
    for (const attr of ['src', 'href']) {
      for (const val of extractAttrValues(attrs, attr)) {
        refs.push({ attr, val });
      }
    }
  }
  return refs;
}

function extractExports(code) {
  const exported = new Set();
  for (const m of code.matchAll(/\bexport\s+(?:async\s+)?function\s+([A-Za-z_$][\w$]*)/g)) {
    exported.add(m[1]);
  }
  for (const m of code.matchAll(/\bexport\s+(?:const|let|var|class)\s+([A-Za-z_$][\w$]*)/g)) {
    exported.add(m[1]);
  }
  for (const m of code.matchAll(/\bexport\s*\{([^}]+)\}/g)) {
    for (const part of m[1].split(',')) {
      const trimmed = part.trim();
      if (!trimmed) continue;
      const asMatch = trimmed.match(/^[A-Za-z_$][\w$]*\s+as\s+([A-Za-z_$][\w$]*)$/);
      exported.add(asMatch ? asMatch[1] : trimmed);
    }
  }
  if (/\bexport\s+default\b/.test(code)) {
    exported.add('default');
  }
  return exported;
}

test('1. static/ 直下は指定の11ファイルのみでサブディレクトリがない', () => {
  const entries = fs.readdirSync(STATIC_DIR, { withFileTypes: true });
  const nonFiles = entries.filter((e) => !e.isFile()).map((e) => e.name);
  assert.deepEqual(nonFiles, [], `ファイル以外のエントリが存在します: ${nonFiles.join(', ')}`);

  const actual = entries.map((e) => e.name).sort();
  const expected = [...EXPECTED_FILES].sort();
  assert.deepEqual(actual, expected);
});

test('2. JS 合計 1,400 行以下、theme.css 350 行以下、dashboard.css 400 行以下', () => {
  const jsLines = JS_FILES.reduce((sum, f) => sum + countLines(readStatic(f)), 0);
  const themeLines = countLines(readStatic('theme.css'));
  const dashboardLines = countLines(readStatic('dashboard.css'));

  assert.ok(jsLines <= 1400, `JS 合計行数が上限を超えています: ${jsLines} > 1400`);
  assert.ok(themeLines <= 350, `theme.css の行数が上限を超えています: ${themeLines} > 350`);
  assert.ok(dashboardLines <= 400, `dashboard.css の行数が上限を超えています: ${dashboardLines} > 400`);
});

test('3. 両 HTML の src と href は同一オリジン実在ファイルか存在するページ内リンクのみ', () => {
  const existing = new Set(EXPECTED_FILES);

  for (const file of HTML_FILES) {
    const html = readStatic(file);
    const idSet = new Set(collectHtmlIds(html));
    const refs = collectAssetRefs(html);

    for (const { attr, val } of refs) {
      if (val.startsWith('#')) {
        const targetId = val.slice(1);
        assert.ok(targetId.length > 0 && idSet.has(targetId), `${file}: ${attr}="${val}" の参照先 ID がありません`);
        continue;
      }
      assert.ok(
        val.startsWith('/') && !val.startsWith('//'),
        `${file}: 外部または不正な ${attr} が含まれています: ${val}`,
      );
      const rel = val.slice(1).split(/[?#]/)[0];
      assert.ok(existing.has(rel), `${file}: ${attr}="${val}" の実在ファイルが static/ にありません`);
    }
  }
});

test('4. 本文のある <script>、<style>、style=、on*=、placeholder= が両 HTML にない', () => {
  for (const file of HTML_FILES) {
    const cleaned = stripHtmlComments(readStatic(file));

    for (const m of cleaned.matchAll(/<script\b[^>]*>([\s\S]*?)<\/script>/gi)) {
      assert.equal(m[1].trim(), '', `${file}: 本文のある <script> が禁止されています`);
    }
    assert.equal(/<style\b/i.test(cleaned), false, `${file}: <style> タグが禁止されています`);

    for (const { raw, attrs } of extractTags(cleaned)) {
      const bareAttrs = stripQuotedValues(attrs);
      assert.equal(/\sstyle\s*=/i.test(bareAttrs), false, `${file}: style 属性が禁止されています: ${raw}`);
      assert.equal(/\son[a-z]+\s*=/i.test(bareAttrs), false, `${file}: on* イベント属性が禁止されています: ${raw}`);
      assert.equal(/\splaceholder\s*=/i.test(bareAttrs), false, `${file}: placeholder 属性が禁止されています: ${raw}`);
    }
  }
});

test('5. 両 HTML それぞれで id 重複がなく、for / aria-labelledby / aria-describedby の参照先が存在する', () => {
  for (const file of HTML_FILES) {
    const html = readStatic(file);
    const ids = collectHtmlIds(html);
    const seen = new Set();
    const dupes = [];
    for (const id of ids) {
      assert.ok(id.length > 0, `${file}: 空の id 属性があります`);
      if (seen.has(id)) dupes.push(id);
      seen.add(id);
    }
    assert.deepEqual(dupes, [], `${file}: id が重複しています: ${dupes.join(', ')}`);

    for (const { tag, attrs } of extractTags(html)) {
      const refLists = [];
      if (tag === 'label') refLists.push(...extractAttrValues(attrs, 'for'));
      refLists.push(...extractAttrValues(attrs, 'aria-labelledby'));
      refLists.push(...extractAttrValues(attrs, 'aria-describedby'));

      for (const rawList of refLists) {
        const targets = rawList.trim().split(/\s+/).filter(Boolean);
        assert.ok(targets.length > 0, `${file}: 空の参照属性があります (<${tag}>)`);
        for (const target of targets) {
          assert.ok(seen.has(target), `${file}: 参照先 ID "${target}" が存在しません (<${tag}>)`);
        }
      }
    }
  }
});

test('6. 全 JS の getElementById / byId リテラル ID がすべて static/index.html に存在する', () => {
  const indexIds = new Set(collectHtmlIds(readStatic('index.html')));
  const idCallRe = /\b(?:document\.)?(?:getElementById|byId)\s*\(\s*(['"])([^'"]+)\1\s*\)/g;

  for (const file of JS_FILES) {
    const code = stripJsComments(readStatic(file));
    for (const m of code.matchAll(idCallRe)) {
      const id = m[2];
      assert.ok(indexIds.has(id), `${file}: 参照 ID "${id}" が static/index.html に存在しません`);
    }
  }
});

test('7. 全 JS に innerHTML / outerHTML / insertAdjacentHTML / document.write / .style がない', () => {
  for (const file of JS_FILES) {
    const code = stripJsComments(readStatic(file));
    assert.equal(/\b(?:innerHTML|outerHTML|insertAdjacentHTML)\b/.test(code), false, `${file}: HTML 挿入 API が禁止されています`);
    assert.equal(/\bdocument\s*\.\s*write\b/.test(code), false, `${file}: document.write が禁止されています`);
    assert.equal(/\.style(?![\w$])/.test(code), false, `${file}: .style プロパティアクセスが禁止されています`);
  }
});

test('8. static/ 配下の全 HTML・CSS・JS に絵文字がない', () => {
  for (const file of EXPECTED_FILES) {
    const content = readStatic(file);
    const match = content.match(/\p{Extended_Pictographic}/u);
    assert.equal(match, null, `${file}: 絵文字が含まれています: ${match?.[0]}`);
  }
});

test('9. CSS で参照される var(--...) が theme.css で定義済みで、url( と @import がない', () => {
  const themeCssRaw = readStatic('theme.css');
  const themeCss = stripCssComments(themeCssRaw);
  const definedVars = new Set([...themeCss.matchAll(/(--[a-zA-Z0-9-]+)\s*:/g)].map((m) => m[1]));

  for (const file of CSS_FILES) {
    const raw = readStatic(file);
    assert.equal(/url\s*\(|@import\b/i.test(raw), false, `${file}: url( または @import が禁止されています`);

    const cleaned = stripCssComments(raw);
    for (const m of cleaned.matchAll(/var\(\s*(--[a-zA-Z0-9-]+)/g)) {
      const varName = m[1];
      assert.ok(definedVars.has(varName), `${file}: 未定義の CSS 変数 ${varName} が参照されています`);
    }
  }
});

test('10. ES Module の import が一方向依存規則に従い、import した名前が相手側で export されている', () => {
  const exportsByFile = new Map();
  for (const file of ES_MODULES) {
    exportsByFile.set(file, extractExports(stripJsComments(readStatic(file))));
  }

  for (const file of ES_MODULES) {
    const code = stripJsComments(readStatic(file));
    const allowed = ALLOWED_IMPORTS[file];

    for (const m of code.matchAll(/\bimport\s*(['"])([^'"]+)\1/g)) {
      assert.fail(`${file}: 副作用のみの import は許可されていません: ${m[2]}`);
    }

    for (const m of code.matchAll(/\bimport(?=\s|[{*])([\s\S]*?)\bfrom\s*(['"])([^'"]+)\2/g)) {
      const spec = m[1].trim();
      const targetPath = m[3];
      assert.ok(targetPath.startsWith('./'), `${file}: 相対パス以外の import は禁止されています: ${targetPath}`);
      const targetFile = targetPath.slice(2);
      assert.ok(allowed.has(targetFile), `${file}: ${targetFile} への依存は許可されていません`);

      const targetExports = exportsByFile.get(targetFile);
      assert.ok(targetExports, `${file}: import 先 ${targetFile} が見つかりません`);

      const namedMatch = spec.match(/\{([^}]*)\}/);
      if (namedMatch) {
        for (const item of namedMatch[1].split(',')) {
          const trimmed = item.trim();
          if (!trimmed) continue;
          const asMatch = trimmed.match(/^([A-Za-z_$][\w$]*)\s+as\s+[A-Za-z_$][\w$]*$/);
          const importedName = asMatch ? asMatch[1] : trimmed;
          assert.ok(
            targetExports.has(importedName),
            `${file}: ${targetFile} から import した "${importedName}" が export されていません`,
          );
        }
      }
      const rest = spec.replace(/\{[^}]*\}/, '').replace(/,/g, '').trim();
      if (rest && !rest.startsWith('*')) {
        assert.ok(
          targetExports.has('default'),
          `${file}: ${targetFile} から default import していますが default export がありません`,
        );
      }
    }
  }
});

test('11. static/login.html が参照する資産が /theme.js と /theme.css だけ', () => {
  const refs = collectAssetRefs(readStatic('login.html')).map((r) => r.val).sort();
  assert.deepEqual(refs, ['/theme.css', '/theme.js']);
});

test('12. ログアウトが method="post" の <form action="/logout"> だけで /logout への <a> リンクがない', () => {
  for (const file of HTML_FILES) {
    const cleaned = stripHtmlComments(readStatic(file));
    for (const { tag, attrs, raw, index } of extractTags(cleaned)) {
      const bare = stripQuotedValues(attrs);
      assert.equal(/\sformmethod(?=\s|=|\/|$)/i.test(bare), false, `${file}: formmethod 属性は禁止です: ${raw}`);
      for (const fa of extractAttrValues(attrs, 'formaction')) {
        assert.equal(fa.toLowerCase().includes('/logout'), false, `${file}: formaction による /logout 指定は禁止です: ${raw}`);
      }
      if (tag === 'a') {
        for (const href of extractAttrValues(attrs, 'href')) {
          assert.equal(href.toLowerCase().includes('/logout'), false, `${file}: /logout への <a> リンクは禁止です: ${raw}`);
        }
      }
      if (tag === 'form') {
        const actions = extractAttrValues(attrs, 'action');
        if (actions.some((a) => a.toLowerCase() === '/logout')) {
          const methods = extractAttrValues(attrs, 'method').map((m) => m.toLowerCase());
          assert.deepEqual(methods, ['post'], `${file}: /logout フォームは method="post" のみ許可です: ${raw}`);
          const endIdx = cleaned.slice(index).search(/<\/form\s*>/i);
          assert.ok(endIdx !== -1, `${file}: /logout フォームが閉じられていません`);
          const inner = cleaned.slice(index + raw.length, index + endIdx);
          for (const innerTag of extractTags(inner)) {
            assert.notEqual(innerTag.tag, 'form', `${file}: /logout フォームが次のフォーム開始前に閉じられていません`);
            const innerBare = stripQuotedValues(innerTag.attrs);
            assert.equal(/\sformaction(?=\s|=|\/|$)/i.test(innerBare), false, `${file}: /logout フォーム内の formaction 上書きは禁止です: ${innerTag.raw}`);
          }
        }
      }
    }
  }

  const indexLogoutForms = extractTags(readStatic('index.html')).filter(
    ({ tag, attrs }) => tag === 'form' && extractAttrValues(attrs, 'action').includes('/logout'),
  );
  assert.equal(indexLogoutForms.length, 1, 'index.html に /logout の POST フォームが1つ必要です');
});

test('13. 旧紫配色・外部フレームワーク残骸が static/ 全体で 0 件', () => {
  const forbidden = /(?:tailwindcss|daisyui|glass-panel|applyTailwindSlatePalette|schedules-tbody|#4c1d95|#ede9fe)/i;
  for (const file of EXPECTED_FILES) {
    const match = readStatic(file).match(forbidden);
    assert.equal(match, null, `${file}: 旧実装の残骸 "${match?.[0]}" が残っています`);
  }
});
