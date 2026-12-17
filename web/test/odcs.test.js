import test from 'node:test'
import assert from 'node:assert/strict'
import { fields, parseContract } from '../src/odcs.js'

test('ODCS preserves nested field paths, physical types and constraints', () => {
  const data = parseContract(`---
kind: DataContract
apiVersion: v3.2.0
schema:
  - name: orders
    properties:
      - name: id
        logicalType: integer
        physicalType: bigint
        primaryKey: true
        required: true
        examples: [1, 20000000000000000000]
      - name: lines
        items:
          properties:
            - name: sku
              description: Item code
`)
  assert.deepEqual([...fields(data.schema[0].properties)], [
    ['id', 'integer / bigint', 'Primary key, Required', '', '1, 20000000000000000000'],
    ['lines', '', '', '', ''],
    ['lines[].sku', '', '', 'Item code', ''],
  ])
})

test('malformed YAML and other document kinds cannot render as contracts', () => {
  assert.throws(() => parseContract('schema: ['))
  assert.throws(() => parseContract('kind: Other\nschema: []'), /DataContract/)
})
