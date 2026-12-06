import { test } from 'node:test'
import assert from 'node:assert/strict'
import { parseLog, parsePatch, parseStatus } from '../src/gitparse.js'

test('a log gives one row per commit with the name the file had then', () => {
  const log =
    '\x1eaaaaaaa1\x1f2026-12-05T10:00:00+07:00\x1fThanh\x1f[docs] Edit | with \x1f odd text\n\ndocs/new.md\n' +
    '\x1ebbbbbbb2\x1f2026-12-04T09:00:00+07:00\x1fThanh\x1fmoved\n\ndocs/new.md\n' +
    '\x1eccccccc3\x1f2026-12-01T08:00:00+07:00\x1fAn\x1ffirst\n\ndocs/old.md\n'
  assert.deepEqual(parseLog(log), [
    { sha: 'aaaaaaa1', date: '2026-12-05T10:00:00+07:00', author: 'Thanh', subject: '[docs] Edit | with \x1f odd text', name: 'docs/new.md' },
    { sha: 'bbbbbbb2', date: '2026-12-04T09:00:00+07:00', author: 'Thanh', subject: 'moved', name: 'docs/new.md' },
    { sha: 'ccccccc3', date: '2026-12-01T08:00:00+07:00', author: 'An', subject: 'first', name: 'docs/old.md' },
  ])
})

test('a commit with no file line takes the name of the newer commit', () => {
  const log = '\x1eaaaaaaa1\x1fd\x1fa\x1fone\n\nx.md\n\x1ebbbbbbb2\x1fd\x1fa\x1ftwo\n'
  assert.deepEqual(
    parseLog(log).map((row) => row.name),
    ['x.md', 'x.md'],
  )
  assert.deepEqual(parseLog(''), [])
})

test('a word diff becomes kept, added and removed pieces', () => {
  const patch =
    'diff --git a/docs/a.md b/docs/a.md\nindex 1111111..2222222 100644\n--- a/docs/a.md\n+++ b/docs/a.md\n' +
    '@@ -1,3 +1,3 @@\n # Title\n~\n The \n-old\n+new\n  word\n~\n+-- a dash line\n~\n\\ No newline at end of file\n'
  assert.deepEqual(parsePatch(patch), [
    { kind: 'hunk', text: '@@ -1,3 +1,3 @@' },
    { kind: 'same', text: '# Title' },
    { kind: 'break', text: '\n' },
    { kind: 'same', text: 'The ' },
    { kind: 'del', text: 'old' },
    { kind: 'add', text: 'new' },
    { kind: 'same', text: ' word' },
    { kind: 'break', text: '\n' },
    { kind: 'add', text: '-- a dash line' },
    { kind: 'break', text: '\n' },
  ])
  assert.deepEqual(parsePatch(''), [])
})

test('a status line says what git knows about the file', () => {
  assert.equal(parseStatus(''), 'clean')
  assert.equal(parseStatus(' M docs/a.md\n'), 'changed')
  assert.equal(parseStatus('M  docs/a.md\n'), 'changed')
  assert.equal(parseStatus('?? docs/a.md\n'), 'new')
  assert.equal(parseStatus('A  docs/a.md\n'), 'new')
})
