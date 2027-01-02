// 偽の SNS とフィード配信元。受け取った投稿を <run-dir>/evidence/sns.jsonl に残す。
// 本文に [FAIL] を含む投稿には 500 を返し、失敗時の表示を確かめられるようにする。
import { appendFileSync, readFileSync, writeFileSync } from 'node:fs';
import { createServer } from 'node:http';
import { join } from 'node:path';

const runDir = process.argv[2];
const record = join(runDir, 'evidence', 'sns.jsonl');
let seq = 0;

const routes = {
  'POST /api/v1/statuses': (id) => ({ id, url: `http://127.0.0.1/mastodon/${id}` }),
  'POST /api/v2/media': (id) => ({ id }),
  'POST /api/notes/create': (id) => ({ createdNote: { id } }),
  'POST /api/drive/files/create': (id) => ({ id }),
};

const server = createServer(async (req, res) => {
  const chunks = [];
  for await (const chunk of req) chunks.push(chunk);
  const raw = Buffer.concat(chunks);

  if (req.method === 'GET' && req.url === '/feed.xml') {
    res.writeHead(200, { 'Content-Type': 'application/rss+xml' });
    res.end(readFileSync(join(runDir, 'feed.xml')));
    return;
  }
  if (req.method === 'GET' && req.url.startsWith('/articles/')) {
    res.writeHead(200, { 'Content-Type': 'text/html; charset=utf-8' });
    res.end('<!DOCTYPE html><title>article</title>');
    return;
  }

  const isJson = (req.headers['content-type'] ?? '').startsWith('application/json');
  const body = isJson ? JSON.parse(raw) : { bytes: raw.length };
  const text = body.status ?? body.text ?? '';
  const reply = routes[`${req.method} ${req.url}`];
  const status = !reply ? 404 : text.includes('[FAIL]') ? 500 : 200;
  const { i: _token, ...logged } = body;
  appendFileSync(
    record,
    `${JSON.stringify({ at: new Date().toISOString(), method: req.method, path: req.url, status, body: logged })}\n`,
  );
  res.writeHead(status, { 'Content-Type': 'application/json' });
  res.end(JSON.stringify(status === 200 ? reply(String(++seq)) : { error: `stub ${status}` }));
});

server.listen(0, '127.0.0.1', () => {
  writeFileSync(join(runDir, 'stub.port'), String(server.address().port));
});
