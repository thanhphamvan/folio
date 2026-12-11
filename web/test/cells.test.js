import { test } from 'node:test'
import assert from 'node:assert/strict'
import { breaksInCells, cellBreak } from '../src/cells.js'

const html = (value) => ({ type: 'html', value })
const text = (value) => ({ type: 'text', value })
const cell = (...children) => ({ type: 'tableCell', children })
const table = (...cells) => ({ type: 'table', children: [{ type: 'tableRow', children: cells }] })
const root = (...children) => ({ type: 'root', children })
const kinds = (node) => node.children.map((child) => child.type)

test('a <br> in a table cell becomes a line break, in each spelling', () => {
  for (const spelling of ['<br>', '<br/>', '<br />', '<BR>']) {
    const inside = cell(text('a'), html(spelling), text('b'))
    breaksInCells(root(table(inside)))
    assert.deepEqual(inside.children, [text('a'), { type: 'break' }, text('b')], spelling)
  }
})

test('a <br> inside bold text in a cell becomes a line break too', () => {
  const bold = { type: 'strong', children: [text('a'), html('<br>'), text('b')] }
  breaksInCells(root(table(cell(bold))))
  assert.deepEqual(kinds(bold), ['text', 'break', 'text'])
})

test('other html in a cell stays as it is', () => {
  const inside = cell(html('<b>'), text('a'), html('</b>'), html('<br clear="all">'))
  breaksInCells(root(table(inside)))
  assert.deepEqual(kinds(inside), ['html', 'text', 'html', 'html'])
  assert.equal(inside.children[3].value, '<br clear="all">')
})

test('a <br> outside a table stays html', () => {
  const paragraph = { type: 'paragraph', children: [text('a'), html('<br>'), text('b')] }
  const block = html('<br>')
  breaksInCells(root(paragraph, block, table(cell(text('c')))))
  assert.deepEqual(kinds(paragraph), ['text', 'html', 'text'])
  assert.equal(block.type, 'html')
})

const inCell = { stack: ['table', 'tableRow', 'tableCell', 'phrasing'] }

test('a line break is written as <br> inside a cell and the usual way elsewhere', () => {
  const calls = []
  const usual = (...args) => (calls.push(args), '\\\n')
  const write = cellBreak(usual)
  const node = { type: 'break' }
  assert.equal(write(node, cell(text('a'), node, text('b')), inCell, {}), '<br>')
  assert.equal(calls.length, 0)
  const state = { stack: ['paragraph', 'phrasing'] }
  const info = { before: 'a', after: 'b' }
  assert.equal(write(node, null, state, info), '\\\n')
  assert.deepEqual(calls, [[node, null, state, info]])
})

test('line breaks at the end of a cell are not written, so a save and a reopen agree', () => {
  const write = cellBreak(() => '\\\n')
  const [first, second, last] = [{ type: 'break' }, { type: 'break' }, { type: 'break' }]
  const parent = cell(text('a'), first, text('b'), second, last)
  assert.deepEqual(
    [first, second, last].map((node) => write(node, parent, inCell, {})),
    ['<br>', '', ''],
  )
  const only = { type: 'break' }
  assert.equal(write(only, cell(only), inCell, {}), '')
})
