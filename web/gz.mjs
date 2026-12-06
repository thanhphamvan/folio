import { readFileSync, writeFileSync } from 'node:fs'
import { gzipSync } from 'node:zlib'

const sources = {
  'index.html': 'dist/index.html',
  'app.js': 'dist/app.js',
  'app.css': 'dist/app.css',
  'mermaid.js': 'node_modules/@mermaid-js/tiny/dist/mermaid.tiny.js',
}

for (const [name, from] of Object.entries(sources)) {
  const packed = gzipSync(readFileSync(from), { level: 9 })
  writeFileSync(`dist/${name}.gz`, packed)
  console.log(`dist/${name}.gz ${(packed.length / 1024).toFixed(0)} kB`)
}
