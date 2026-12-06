import assert from 'node:assert/strict'
import { test } from 'node:test'
import { added } from '../src/changed.js'

const marks = (before, after) => [...added(before, after)].sort((a, b) => a - b)

test('equal lists have nothing new', () => {
  assert.deepEqual(marks([], []), [])
  assert.deepEqual(marks(['a', 'b'], ['a', 'b']), [])
})

test('everything is new against an empty list, nothing against a removed one', () => {
  assert.deepEqual(marks([], ['a', 'b']), [0, 1])
  assert.deepEqual(marks(['a', 'b'], []), [])
  assert.deepEqual(marks(['a', 'b', 'c'], ['a', 'c']), [])
})

test('an added and an edited line are new, their neighbours are not', () => {
  assert.deepEqual(marks(['a', 'b', 'c'], ['a', 'x', 'b', 'c']), [1])
  assert.deepEqual(marks(['a', 'b', 'c'], ['a', 'B', 'c']), [1])
  assert.deepEqual(marks(['a', 'b', 'c', 'd', 'e'], ['A', 'b', 'c', 'd', 'E', 'f']), [0, 4, 5])
})

test('among equal lines the one that changed is the one marked', () => {
  const before = ['Yes', 'No', 'Yes', 'Yes']
  assert.deepEqual(marks(before, ['Yes', 'Yes', 'Yes', 'Yes']), [1])
  assert.deepEqual(marks(['No', 'Yes', 'Yes'], ['Yes', 'Yes', 'Yes']).length, 1)
  assert.deepEqual(marks(['x', 'Yes', 'y', 'Yes', 'z'], ['x', 'Yes', 'y', 'Yes', 'Yes', 'z']).length, 1)
})

test('a moved line is new where it lands', () => {
  assert.deepEqual(marks(['a', 'b', 'c', 'd'], ['b', 'c', 'd', 'a']), [3])
})

test('what is kept is a longest common run, checked against a slow answer', () => {
  const longest = (left, right) => {
    const table = Array.from({ length: left.length + 1 }, () => new Array(right.length + 1).fill(0))
    for (let x = 1; x <= left.length; x++)
      for (let y = 1; y <= right.length; y++)
        table[x][y] = left[x - 1] === right[y - 1] ? table[x - 1][y - 1] + 1 : Math.max(table[x - 1][y], table[x][y - 1])
    return table[left.length][right.length]
  }
  let seed = 7
  const random = (below) => (seed = (seed * 1103515245 + 12345) % 2147483648) % below
  for (let round = 0; round < 400; round++) {
    const before = Array.from({ length: random(14) }, () => 'abcd'[random(4)])
    const after = Array.from({ length: random(14) }, () => 'abcd'[random(4)])
    const fresh = added(before, after)
    const kept = after.filter((_, at) => !fresh.has(at))
    assert.equal(kept.length, longest(before, after), `${before.join('')} -> ${after.join('')}`)
    let from = 0
    for (const line of kept) {
      from = before.indexOf(line, from) + 1
      assert.ok(from > 0, `${before.join('')} -> ${after.join('')}`)
    }
  }
})

test('two lists with nothing in common are all new, also past the work limit', () => {
  const before = Array.from({ length: 2000 }, (_, at) => `old ${at}`)
  const after = Array.from({ length: 2000 }, (_, at) => `new ${at}`)
  assert.equal(added(before, after).size, 2000)
  assert.deepEqual(marks(['same', ...before, 'end'], ['same', ...after, 'end']).slice(0, 2), [1, 2])
  assert.equal(added(['same', ...before, 'end'], ['same', ...after, 'end']).size, 2000)
})
