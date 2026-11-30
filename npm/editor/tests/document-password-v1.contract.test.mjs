import test from 'node:test';
import assert from 'node:assert/strict';

import { RhwpEditor } from '../index.js';

// [lily] document-password-v1: 암호는 줄 때만 싣고, 없으면 예전 요청과 같다
test('password is sent only when given (loadFile, exportHwp, exportHwpx, security)', async () => {
  const requests = [];
  const transport = {
    request(method, params) {
      requests.push({ method, params });
      return Promise.resolve(method.startsWith('export') ? new Uint8Array([1]) : { pageCount: 1 });
    },
  };
  const editor = new RhwpEditor({}, transport);
  const data = new Uint8Array([1]);
  await editor.loadFile(data, 'a.hwp');
  await editor.loadFile(data, 'b.hwp', { password: '암호' });
  await editor.exportHwp();
  await editor.exportHwp({ password: '암호' });
  await editor.exportHwpx({ password: '암호' });
  await editor.security.set(true);
  await editor.security.get();

  assert.equal('password' in requests[0].params, false);
  assert.equal(requests[1].params.password, '암호');
  assert.deepEqual(requests[2].params, {});
  assert.deepEqual(requests[3], { method: 'exportHwp', params: { password: '암호' } });
  assert.deepEqual(requests[4], { method: 'exportHwpx', params: { password: '암호' } });
  assert.deepEqual(requests[5], { method: 'security.set', params: { requiresPasswordForSave: true } });
  assert.equal(requests[6].method, 'security.get');
});
