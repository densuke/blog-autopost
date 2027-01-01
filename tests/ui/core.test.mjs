// static/core.js の契約テスト
import { test } from 'node:test';
import assert from 'node:assert/strict';
import {
  isPostedStatus,
  statusKind,
  statusOptions,
  summarizeError,
  resolveSnsAccounts,
  toLocalInputValue,
  buildPostRequest,
  buildUpdateRequest,
  checkMediaFile,
  schedulePath,
  shouldOpenHelp,
  bulkActionState,
} from '../../static/core.js';

const POSTED = ['投稿済み', '投稿完了', '実行済み'];
const BASE_STATUSES = ['予約済み', '投稿済み', '失敗'].map((s) => ({ value: s, label: s }));
const LOCAL = '2030-03-04T05:06';
const ISO = new Date(LOCAL).toISOString();

test('isPostedStatus は投稿済み3語だけ真', () => {
  for (const s of POSTED) assert.equal(isPostedStatus(s), true, s);
  for (const s of ['予約済み', '失敗', 'スキップ', '未知', '', null, undefined]) {
    assert.equal(isPostedStatus(s), false, String(s));
  }
});

test('statusKind は4種に分類する', () => {
  for (const s of POSTED) assert.equal(statusKind(s), 'posted', s);
  assert.equal(statusKind('予約済み'), 'pending');
  assert.equal(statusKind('失敗'), 'failed');
  for (const s of ['スキップ', '未知', '', null]) assert.equal(statusKind(s), 'other', String(s));
});

test('statusOptions は基本3語のときそのまま返す', () => {
  for (const s of ['予約済み', '投稿済み', '失敗']) {
    assert.deepEqual(statusOptions(s), BASE_STATUSES);
  }
});

test('statusOptions は未知の値を現在の値として先頭に足す', () => {
  for (const s of ['投稿完了', '実行済み', 'スキップ', '未知']) {
    assert.deepEqual(statusOptions(s), [{ value: s, label: `${s}（現在の値）` }, ...BASE_STATUSES]);
  }
});

test('statusOptions は空値と非文字列に未選択を足す', () => {
  for (const s of ['', null, undefined, 1]) {
    assert.deepEqual(statusOptions(s), [
      { value: '', label: '状態を選択してください' },
      ...BASE_STATUSES,
    ]);
  }
});

test('summarizeError は空値に既定文言を返す', () => {
  for (const v of ['', null, undefined]) assert.equal(summarizeError(v), '送信に失敗しました');
});

test('summarizeError は h1 を title より優先し接頭辞を残す', () => {
  const msg = 'Mastodon: 503 <!DOCTYPE html><html><head><title>T</title></head><body><h1>\n  H </h1></body></html>';
  assert.equal(summarizeError(msg), 'Mastodon: 503 H');
});

test('summarizeError は h1 がなければ title、どちらもなければタグ除去', () => {
  assert.equal(summarizeError('<html><title>T</title><body>x</body></html>'), 'T');
  assert.equal(summarizeError('<html><body><p>a</p><p>b</p></body></html>'), 'a b');
});

test('summarizeError は 200 字で切り詰める', () => {
  assert.equal(summarizeError('a'.repeat(200)), 'a'.repeat(200));
  assert.equal(summarizeError('a'.repeat(201)), `${'a'.repeat(200)}…`);
  assert.equal(summarizeError('abcdef', 3), 'abc…');
});

test('resolveSnsAccounts は sns_accounts を優先する', () => {
  const accounts = [{ name: 'a', sns_type: 'x', label: 'X (a)' }];
  assert.deepEqual(resolveSnsAccounts({ sns_accounts: accounts, active_sns: ['Bluesky (b)'] }), accounts);
});

test('resolveSnsAccounts は空なら active_sns を貪欲一致で変換する', () => {
  assert.deepEqual(
    resolveSnsAccounts({ sns_accounts: [], active_sns: ['Mastodon (my(test))', 'Bluesky'] }),
    [
      { name: 'my(test)', sns_type: '', label: 'Mastodon (my(test))' },
      { name: 'Bluesky', sns_type: '', label: 'Bluesky' },
    ],
  );
});

test('resolveSnsAccounts は欠損に空配列を返す', () => {
  for (const v of [null, undefined, {}]) assert.deepEqual(resolveSnsAccounts(v), []);
});

test('toLocalInputValue はローカル時刻を往復できる', () => {
  assert.equal(toLocalInputValue(new Date(2030, 2, 4, 5, 6, 59)), LOCAL);
  assert.equal(toLocalInputValue(ISO), LOCAL);
});

test('toLocalInputValue は不正値に空文字を返す', () => {
  for (const v of ['', 'abc', null, undefined, new Date('x')]) {
    assert.equal(toLocalInputValue(v), '', String(v));
  }
});

const postInput = {
  text: '  本文  ',
  linkUrl: '',
  targets: ['a'],
  scheduleType: 'now',
  scheduledAtLocal: '',
  mediaPaths: [],
  sensitive: false,
  aiGenerated: false,
};
const postBody = {
  text: '本文',
  image_url: null,
  media_paths: null,
  link_url: null,
  targets: ['a'],
  schedule_type: 'now',
  scheduled_at: null,
  sensitive: false,
  ai_generated: false,
};

test('buildPostRequest は今すぐ投稿の body を作る', () => {
  assert.deepEqual(buildPostRequest(postInput), { ok: true, body: postBody });
});

test('buildPostRequest は次の枠では日時を送らない', () => {
  const result = buildPostRequest({ ...postInput, scheduleType: 'next', scheduledAtLocal: LOCAL });
  assert.deepEqual(result, { ok: true, body: { ...postBody, schedule_type: 'next' } });
});

test('buildPostRequest は日時指定と添付とリンクを含める', () => {
  const result = buildPostRequest({
    ...postInput,
    linkUrl: ' https://example.com/p ',
    scheduleType: 'custom',
    scheduledAtLocal: LOCAL,
    mediaPaths: ['m.png'],
    sensitive: true,
    aiGenerated: true,
  });
  assert.deepEqual(result, {
    ok: true,
    body: {
      ...postBody,
      media_paths: ['m.png'],
      link_url: 'https://example.com/p',
      schedule_type: 'custom',
      scheduled_at: ISO,
      sensitive: true,
      ai_generated: true,
    },
  });
});

test('buildPostRequest は本文、投稿先、日時の順に検証する', () => {
  const bad = { ...postInput, text: '  ', targets: [], scheduleType: 'custom' };
  assert.deepEqual(buildPostRequest(bad), { ok: false, field: 'text', message: '本文を入力してください' });
  assert.deepEqual(buildPostRequest({ ...bad, text: 'x' }), {
    ok: false,
    field: 'targets',
    message: '投稿先を1つ以上選択してください',
  });
  for (const scheduledAtLocal of ['', 'abc']) {
    assert.deepEqual(buildPostRequest({ ...bad, text: 'x', targets: ['a'], scheduledAtLocal }), {
      ok: false,
      field: 'scheduledAt',
      message: '予約日時を指定してください',
    });
  }
});

const updateInput = {
  text: ' 本文 ',
  scheduledAtLocal: LOCAL,
  targets: ['a'],
  status: '予約済み',
  mediaFiles: ['m.png'],
  linkUrl: '',
  aiGenerated: false,
};

test('buildUpdateRequest は sensitive を含まない7キーの body を作る', () => {
  assert.deepEqual(buildUpdateRequest(updateInput), {
    ok: true,
    body: {
      content: '本文',
      scheduled_at: ISO,
      target_sns: ['a'],
      status: '予約済み',
      media_files: ['m.png'],
      link_url: null,
      ai_generated: false,
    },
  });
});

test('buildUpdateRequest は添付がなければ null にし、リンクを保持する', () => {
  const result = buildUpdateRequest({
    ...updateInput,
    mediaFiles: undefined,
    linkUrl: 'https://example.com/p',
  });
  assert.equal(result.body.media_files, null);
  assert.equal(result.body.link_url, 'https://example.com/p');
});

test('旧語彙の状態は編集して保存しても変わらない', () => {
  const [current] = statusOptions('投稿完了');
  assert.equal(buildUpdateRequest({ ...updateInput, status: current.value }).body.status, '投稿完了');
});

test('buildUpdateRequest は本文、日時、投稿先、状態の順に検証する', () => {
  const bad = { ...updateInput, text: '', scheduledAtLocal: '', targets: [], status: '' };
  const fields = [
    [{}, 'text', '本文を入力してください'],
    [{ text: 'x' }, 'scheduledAt', '予約日時を指定してください'],
    [{ text: 'x', scheduledAtLocal: 'abc' }, 'scheduledAt', '予約日時を指定してください'],
    [{ text: 'x', scheduledAtLocal: LOCAL }, 'targets', '投稿先を1つ以上選択してください'],
    [{ text: 'x', scheduledAtLocal: LOCAL, targets: ['a'] }, 'status', '状態を選択してください'],
  ];
  for (const [fix, field, message] of fields) {
    assert.deepEqual(buildUpdateRequest({ ...bad, ...fix }), { ok: false, field, message });
  }
});

test('checkMediaFile は6形式と 10MiB ちょうどを通す', () => {
  const types = ['image/jpeg', 'image/png', 'image/gif', 'image/webp', 'video/mp4', 'video/quicktime'];
  for (const type of types) {
    assert.equal(checkMediaFile({ name: 'f', type, size: 10 * 1024 * 1024 }), null, type);
  }
});

test('checkMediaFile は超過と形式違いを拒否する', () => {
  assert.equal(
    checkMediaFile({ name: 'a.png', type: 'image/png', size: 10 * 1024 * 1024 + 1 }),
    'ファイルが大きすぎます（最大10MB）: a.png',
  );
  for (const type of ['image/svg+xml', '']) {
    assert.equal(checkMediaFile({ name: 'a', type, size: 1 }), '対応していないファイル形式です: a');
  }
});

test('schedulePath は ID をエンコードする', () => {
  for (const id of ['550e8400-e29b-41d4-a716-446655440000', 'post-1', 'a/b', '日本語', '?x#y']) {
    assert.equal(schedulePath(id), `/api/schedules/${encodeURIComponent(id)}`);
  }
  assert.equal(schedulePath('a/b'), '/api/schedules/a%2Fb');
  assert.equal(schedulePath('?x#y'), '/api/schedules/%3Fx%23y');
});

test('schedulePath は不正な ID を拒否する', () => {
  for (const id of ['', '.', '..', null]) {
    assert.throws(() => schedulePath(id), { message: '不正な予約IDです' }, String(id));
  }
});

const keyEvent = {
  key: '?',
  ctrlKey: false,
  metaKey: false,
  altKey: false,
  shiftKey: false,
  repeat: false,
  isComposing: false,
  defaultPrevented: false,
  keyCode: 191,
  target: { tagName: 'BODY' },
};
const ctx = { enabled: true, dialogOpen: false };

test('shouldOpenHelp は条件を満たすと真', () => {
  assert.equal(shouldOpenHelp(keyEvent, ctx), true);
  assert.equal(shouldOpenHelp({ ...keyEvent, shiftKey: true }, ctx), true);
  for (const type of ['checkbox', 'radio']) {
    assert.equal(shouldOpenHelp({ ...keyEvent, target: { tagName: 'INPUT', type } }, ctx), true, type);
  }
});

test('shouldOpenHelp は条件を1つ崩すと偽', () => {
  const broken = [
    { key: '/' },
    { ctrlKey: true },
    { metaKey: true },
    { altKey: true },
    { repeat: true },
    { isComposing: true },
    { defaultPrevented: true },
    { keyCode: 229 },
    { target: { tagName: 'TEXTAREA' } },
    { target: { tagName: 'SELECT' } },
    { target: { tagName: 'DIV', isContentEditable: true } },
    { target: { tagName: 'INPUT', type: 'text' } },
    { target: { tagName: 'INPUT', type: 'datetime-local' } },
  ];
  for (const change of broken) {
    assert.equal(shouldOpenHelp({ ...keyEvent, ...change }, ctx), false, JSON.stringify(change));
  }
  assert.equal(shouldOpenHelp(keyEvent, { ...ctx, enabled: false }), false);
  assert.equal(shouldOpenHelp(keyEvent, { ...ctx, dialogOpen: true }), false);
});

test('bulkActionState は0件のとき操作できない', () => {
  assert.deepEqual(bulkActionState([]), {
    selectedCount: 0,
    failedSelectedCount: 0,
    canRequeue: false,
    canDelete: false,
    hintText: '予約を選択すると一括操作できます',
  });
});

test('bulkActionState は失敗がなければ再試行できない', () => {
  const posts = [{ status: '予約済み' }, { status: '投稿済み' }, { status: 'スキップ' }];
  assert.deepEqual(bulkActionState(posts), {
    selectedCount: 3,
    failedSelectedCount: 0,
    canRequeue: false,
    canDelete: true,
    hintText: '3 件を選択中。再試行できる失敗予約はありません',
  });
});

test('bulkActionState は失敗件数を案内する', () => {
  const posts = [{ status: '失敗' }, { status: '失敗' }, { status: '予約済み' }];
  assert.deepEqual(bulkActionState(posts), {
    selectedCount: 3,
    failedSelectedCount: 2,
    canRequeue: true,
    canDelete: true,
    hintText: '3 件を選択中。うち 2 件を再試行できます',
  });
});
