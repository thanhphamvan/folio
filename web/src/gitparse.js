export function parseLog(text) {
  const rows = []
  for (const record of text.split('\x1e')) {
    const [first, ...rest] = record.split('\n')
    const [sha, date, author, ...subject] = first.split('\x1f')
    if (!sha) continue
    const name = rest.find((line) => line.trim()) ?? rows.at(-1)?.name ?? ''
    rows.push({ sha, date, author, subject: subject.join('\x1f'), name })
  }
  return rows
}

const KINDS = { ' ': 'same', '+': 'add', '-': 'del' }

export function parsePatch(text) {
  const pieces = []
  let inside = false
  for (const line of text.split('\n')) {
    if (line.startsWith('@@')) {
      inside = true
      pieces.push({ kind: 'hunk', text: line })
    } else if (inside && line === '~') {
      pieces.push({ kind: 'break', text: '\n' })
    } else if (inside && KINDS[line[0]]) {
      pieces.push({ kind: KINDS[line[0]], text: line.slice(1) })
    }
  }
  return pieces
}

export function parseStatus(text) {
  const code = text.slice(0, 2)
  if (!code.trim()) return 'clean'
  return code === '??' || code.includes('A') ? 'new' : 'changed'
}
