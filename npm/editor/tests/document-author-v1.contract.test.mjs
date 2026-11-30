import test from 'node:test';
import assert from 'node:assert/strict';

import { RhwpEditor } from '../index.js';

// [lily] document-author-v1: 저장 작성자 — 이름을 그대로 싣는다(빈 이름 = 작성자를 남기지 않음)
test('author.set / author.get requests', async () => {
  const requests = [];
  const transport = {
    request(method, params) {
      requests.push({ method, params });
      return Promise.resolve({ name: params?.name ?? null });
    },
  };
  const editor = new RhwpEditor({}, transport);
  await editor.author.set('홍길동');
  await editor.author.set('');
  await editor.author.get();
  await editor.author.set('홍길동', { creator: true });
  await editor.author.set('홍길동', { creator: false });

  assert.deepEqual(requests[0], { method: 'author.set', params: { name: '홍길동' } });
  assert.deepEqual(requests[1], { method: 'author.set', params: { name: '' } });
  assert.equal(requests[2].method, 'author.get');
  assert.deepEqual(requests[3].params, { name: '홍길동', creator: true });
  assert.deepEqual(requests[4].params, { name: '홍길동' });
});
