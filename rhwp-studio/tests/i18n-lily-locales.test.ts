// [lily] 번역 대기 언어(de·es·fr·it·pt·vi·pl·sv) JSON 카탈로그와 en → ko 폴백.
// 키 짝 맞춤은 이 파일이 지킨다 — 번역가가 값만 채우고 키·차례를 건드리지 않았는지.
import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { dirname, join } from 'node:path';

import {
  getEffectiveLocale,
  hasTranslation,
  isSupportedLocale,
  normalizeLocale,
  registerCatalog,
  resetCatalogs,
  setLocale,
  t,
} from '../src/i18n/core.ts';
import { resolveLocale } from '../src/i18n/resolve.ts';
import ko from '../src/i18n/locales/ko.ts';

const rootDir = dirname(dirname(fileURLToPath(import.meta.url)));
const PENDING = ['de', 'es', 'fr', 'it', 'pt', 'vi', 'pl', 'sv'] as const;
const placeholders = (s: string) => (s.match(/\{[^}]*\}/g) ?? []).sort().join(',');

function withCatalogs(fn: () => void): void {
  resetCatalogs();
  try {
    fn();
  } finally {
    resetCatalogs();
  }
}

for (const loc of PENDING) {
  test(`${loc}.json 은 ko.ts 와 같은 키를 같은 차례로 가지고, 값은 문자열이다`, () => {
    const data = JSON.parse(readFileSync(join(rootDir, 'src/i18n/locales', `${loc}.json`), 'utf8')) as Record<string, unknown>;
    assert.deepEqual(Object.keys(data), Object.keys(ko));
    const k = ko as Record<string, string>;
    for (const [key, value] of Object.entries(data)) {
      assert.equal(typeof value, 'string', key);
      if (value !== '') assert.equal(placeholders(value as string), placeholders(k[key]!), `${loc} ${key}: 자리표시자가 ko 와 달라요`);
    }
  });
}

test('여덟 언어를 지원 로케일로 받는다(?lang=·저장값)', () => {
  for (const loc of PENDING) {
    assert.ok(isSupportedLocale(loc));
    assert.equal(normalizeLocale(`${loc}-XX`), loc);
    assert.equal(resolveLocale({ search: `?lang=${loc}` }), loc);
  }
});

test('locale-init.js 의 지원 목록이 core.ts 와 같다', () => {
  const src = readFileSync(join(rootDir, 'public', 'locale-init.js'), 'utf8');
  const list = /const supported = \[([^\]]*)\]/.exec(src)?.[1] ?? '';
  const codes = [...list.matchAll(/'([a-z]+)'/g)].map((m) => m[1]!);
  assert.deepEqual(codes, ['ko', 'en', 'ja', ...PENDING]);
  for (const c of codes) assert.ok(isSupportedLocale(c), c);
});

test('빈 값·없는 키는 en → ko → 키 순으로 물러난다', () => {
  withCatalogs(() => {
    registerCatalog('ko', { a: '가', b: '나', c: '다' });
    registerCatalog('en', { a: 'A', b: '' });
    registerCatalog('de', { a: '', c: 'C-de' });
    setLocale('de');
    assert.equal(t('a'), 'A');      // de 빈 값 → en
    assert.equal(t('b'), '나');     // de 없음, en 빈 값 → ko
    assert.equal(t('c'), 'C-de');
    assert.equal(t('zzz'), 'zzz');
    assert.ok(!hasTranslation('a', 'de'));
    assert.ok(hasTranslation('c', 'de'));
  });
});

test('ja 의 빠진 키도 ko 가 아니라 en 으로 물러난다', () => {
  withCatalogs(() => {
    registerCatalog('ko', { a: '가' });
    registerCatalog('en', { a: 'A' });
    registerCatalog('ja', {});
    setLocale('ja');
    assert.equal(t('a'), 'A');
  });
});

test('ko 로케일은 en 을 보지 않는다', () => {
  withCatalogs(() => {
    registerCatalog('ko', { a: '가' });
    registerCatalog('en', { a: 'A', b: 'B' });
    setLocale('ko');
    assert.equal(t('a'), '가');
    assert.equal(t('b'), 'b');
  });
});

test('값이 모두 빈 카탈로그의 실효 로케일은 en(화면이 영어니까), en 도 비면 ko', () => {
  withCatalogs(() => {
    registerCatalog('ko', { a: '가' });
    registerCatalog('en', { a: 'A' });
    registerCatalog('fr', { a: '' });
    setLocale('fr');
    assert.equal(getEffectiveLocale(), 'en');
    registerCatalog('fr', { a: 'Un' });
    assert.equal(getEffectiveLocale(), 'fr');
    registerCatalog('fr', { a: '' });
    registerCatalog('en', { a: '' });
    assert.equal(getEffectiveLocale(), 'ko');
  });
});
