import assert from 'node:assert/strict';
import { readdirSync, readFileSync } from 'node:fs';
import { test } from 'node:test';
import { parse } from 'svelte/compiler';
import ts from 'typescript';
import { en } from './en.ts';

const src = new URL('../', import.meta.url);

/** Pierwszy argument każdego `t(…)`; `null`, gdy to nie jest literał. */
function calls(file: string, code: string): (string | null)[] {
  const out: (string | null)[] = [];
  if (file.endsWith('.ts')) {
    const visit = (n: ts.Node) => {
      if (ts.isCallExpression(n) && ts.isIdentifier(n.expression) && n.expression.text === 't') {
        const a = n.arguments[0];
        out.push(a && ts.isStringLiteralLike(a) ? a.text : null);
      }
      ts.forEachChild(n, visit);
    };
    visit(ts.createSourceFile(file, code, ts.ScriptTarget.Latest, true));
    return out;
  }
  const visit = (n: any) => {
    if (!n || typeof n !== 'object') return;
    if (n.type === 'CallExpression' && n.callee.type === 'Identifier' && n.callee.name === 't') {
      const a = n.arguments[0];
      out.push(a?.type === 'Literal' && typeof a.value === 'string' ? a.value : null);
    }
    for (const v of Object.values(n)) visit(v);
  };
  visit(parse(code, { modern: true }));
  return out;
}

test('każdy klucz t() jest w en.ts', () => {
  const files = readdirSync(src, { recursive: true, encoding: 'utf8' }).filter(
    (f) => /\.(ts|svelte)$/.test(f) && !/(\.test|mock|i18n|[\\/]en)\.ts$/.test(f),
  );
  const missing: string[] = [];
  let count = 0;
  for (const file of files) {
    for (const key of calls(file, readFileSync(new URL(file.replaceAll('\\', '/'), src), 'utf8'))) {
      count++;
      if (key === null) missing.push(`${file}: t() bez literału`);
      else if (!Object.hasOwn(en, key)) missing.push(`${file}: ${key}`);
    }
  }
  assert.ok(count > 0);
  assert.deepEqual(missing, []);
});
