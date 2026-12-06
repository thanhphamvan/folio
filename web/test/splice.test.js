import { test } from 'node:test'
import assert from 'node:assert/strict'
import { cutHeader, splice, styleOf } from '../src/splice.js'

const spansOf = (source) =>
  [...source.matchAll(/\S[\s\S]*?(?=\n[ \t]*\n|\s*$)/g)].map((m) => ({ start: m.index, end: m.index + m[0].length }))

const tidyRow = (line) =>
  '| ' +
  line
    .trim()
    .replace(/^\||\|$/g, '')
    .split('|')
    .map((cell) => (/^\s*:?-+:?\s*$/.test(cell) ? '-' : cell.trim()))
    .join(' | ') +
  ' |'

const tidy = (block) => {
  if (/^\[[^\]]+\]:/.test(block)) return null
  if (block.startsWith('|')) return block.split('\n').map(tidyRow).join('\n')
  return block.replace(/^(\s*)[-+] /gm, '$1* ').replace(/[ \t]+$/gm, '')
}

const open = (source) => {
  const spans = spansOf(source)
  const keys = spans.map((span) => tidy(source.slice(span.start, span.end)))
  return { spans, keys, shown: keys.filter((key) => key !== null) }
}

const save = (source, edit) => {
  const { spans, keys, shown } = open(source)
  return splice(source, spans, keys, edit(shown))
}

const messy = '\n# Title  \n\n\n- one\n-   two\n\nPlain   text.   \n\n\n\n+ last'

test('a save with no edit gives back the same bytes', () => {
  for (const source of [messy, messy + '\n', messy + '\n\n\n', '# only\n', 'no newline at the end', '', '\n']) {
    assert.equal(save(source, (shown) => shown), source)
  }
})

test('an edited block is the only text that changes', () => {
  const out = save(messy + '\n', (shown) => shown.map((block, at) => (at === 2 ? 'New text.' : block)))
  assert.equal(out, '\n# Title  \n\n\n- one\n-   two\n\nNew text.\n\n\n\n+ last\n')
})

test('an added block leaves its neighbours alone', () => {
  const source = '# A  \n\n\n-  b\n\nc\n'
  assert.equal(
    save(source, (shown) => [shown[0], 'new', shown[1], shown[2]]),
    '# A  \n\nnew\n\n-  b\n\nc\n',
  )
  assert.equal(
    save(source, (shown) => ['new', ...shown]),
    'new\n\n# A  \n\n\n-  b\n\nc\n',
  )
  assert.equal(
    save(source, (shown) => [...shown, 'new']),
    '# A  \n\n\n-  b\n\nc\n\nnew\n',
  )
})

test('a removed block leaves its neighbours alone', () => {
  const source = '# A  \n\n\n-  b\n\nc\n'
  assert.equal(
    save(source, (shown) => [shown[0], shown[2]]),
    '# A  \n\nc\n',
  )
  assert.equal(
    save(source, () => []),
    '\n',
  )
})

test('a moved block keeps its bytes', () => {
  const source = '# A  \n\n-  b\n\nc   \n'
  assert.equal(
    save(source, (shown) => [shown[1], shown[0], shown[2]]),
    '-  b\n\n# A  \n\nc   \n',
  )
})

test('equal blocks keep their own bytes in order', () => {
  const source = '- a\n\n+ a\n\nx\n'
  assert.equal(
    save(source, (shown) => shown),
    source,
  )
  assert.equal(
    save(source, (shown) => [...shown, 'y']),
    '- a\n\n+ a\n\nx\n\ny\n',
  )
})

test('text the editor does not show is never dropped', () => {
  const source = 'See [docs][d].  \n\n[d]: https://example.com\n\n-  kept\n'
  assert.equal(
    save(source, (shown) => shown),
    source,
  )
  assert.equal(
    save(source, (shown) => ['See [docs](https://example.com) now.', shown[1]]),
    'See [docs](https://example.com) now.\n\n[d]: https://example.com\n\n-  kept\n',
  )
  assert.equal(
    save(source, (shown) => [shown[0], 'changed']),
    'See [docs][d].  \n\n[d]: https://example.com\n\nchanged\n',
  )
  assert.equal(
    save(source, (shown) => [shown[1]]),
    '[d]: https://example.com\n\n-  kept\n',
  )
  assert.equal(
    save('[d]: https://example.com\n', () => ['new']),
    '[d]: https://example.com\n\nnew\n',
  )
})

test('an edited table cell changes one row', () => {
  const table = '| Feature   | Done |\n|-----------|:----:|\n| Share     | yes  |\n| Sync      | no   |'
  const source = '# Plan\n\n' + table + '\n\nend\n'
  const out = save(source, (shown) => [shown[0], shown[1].replace('| Sync | no |', '| Sync | later |'), shown[2]])
  assert.equal(out, source.replace('| Sync      | no   |', '| Sync | later |'))
})

test('a table with a new column is written whole', () => {
  const source = '| a | b |\n|---|---|\n| 1 | 2 |\n'
  const next = '| a | b | c |\n| - | - | - |\n| 1 | 2 | 3 |'
  assert.equal(
    save(source, () => [next]),
    next + '\n',
  )
})

test('a yaml header is cut off whole and the rest is the body', () => {
  assert.deepEqual(cutHeader('---\nname: x\nstatus: open\n---\n\n# Body\n'), {
    header: '---\nname: x\nstatus: open\n---\n',
    body: '\n# Body\n',
  })
  assert.deepEqual(cutHeader('﻿---\na: 1\n---\nBody'), { header: '﻿---\na: 1\n---\n', body: 'Body' })
  assert.deepEqual(cutHeader('---\n---\nBody'), { header: '---\n---\n', body: 'Body' })
  assert.deepEqual(cutHeader('---\na: 1\n---'), { header: '---\na: 1\n---', body: '' })
  assert.deepEqual(cutHeader('# No header\n\n---\n\ntext\n'), { header: '', body: '# No header\n\n---\n\ntext\n' })
  assert.deepEqual(cutHeader('---\nnever closed\n'), { header: '', body: '---\nnever closed\n' })
})

test('the list and rule marks of the file are found', () => {
  assert.deepEqual(styleOf('# T\n\n- a\n- b\n\n***\n'), { bullet: '-', rule: '*' })
  assert.deepEqual(styleOf('  * a\n\n---\n'), { bullet: '*', rule: '-' })
  assert.deepEqual(styleOf('plain\n'), { bullet: '-', rule: '-' })
})
