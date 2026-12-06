const HEADER = /^﻿?---[ \t]*\r?\n(?:[\s\S]*?\r?\n)?(?:---|\.\.\.)[ \t]*(?:\r?\n|$)/

export function cutHeader(text) {
  const header = text.match(HEADER)?.[0] ?? ''
  return { header, body: text.slice(header.length) }
}

export function styleOf(body) {
  return {
    bullet: body.match(/^[ \t]*([-*+])[ \t]+\S/m)?.[1] ?? '-',
    rule: body.match(/^ {0,3}([-*_])(?:[ \t]*\1){2,}[ \t]*$/m)?.[1] ?? '-',
  }
}

const isTable = (lines) => lines.length > 1 && lines.every((line) => /^\s*\|/.test(line))

function reuseRows(block, original, key) {
  const [fresh, kept, keys] = [block, original, key].map((text) => text.split('\n'))
  if (!isTable(fresh) || !isTable(kept) || kept.length !== keys.length) return block
  const spare = new Map()
  keys.forEach((line, at) => spare.set(line, [...(spare.get(line) ?? []), kept[at]]))
  return fresh.map((line) => spare.get(line)?.shift() ?? line).join('\n')
}

export function splice(source, spans, keys, next) {
  const shown = spans.map((_, at) => at).filter((at) => keys[at] !== null)
  if (!shown.length) {
    if (!next.length) return source
    return (source.trim() ? source.trimEnd() + '\n\n' : '') + next.join('\n\n') + '\n'
  }
  const count = shown.length
  const text = shown.map((at) => source.slice(spans[at].start, spans[at].end))
  const tailEnd = shown.map((at, v) => spans[(shown[v + 1] ?? spans.length) - 1].end)
  const tail = shown.map((at, v) => source.slice(spans[at].end, tailEnd[v]))
  const gap = shown.map((at, v) => source.slice(tailEnd[v], v + 1 < count ? spans[shown[v + 1]].start : source.length))
  const head = source.slice(0, spans[shown[0]].start)

  const spare = new Map()
  shown.forEach((at, v) => spare.set(keys[at], [...(spare.get(keys[at]) ?? []), v]))
  const place = next.map((block) => spare.get(block)?.shift() ?? -1)
  const taken = new Set(place.filter((v) => v >= 0))
  const edited = new Set()
  let last = -1
  place.forEach((v, j) => {
    const guess = last + 1
    if (v < 0 && guess < count && !taken.has(guess)) {
      place[j] = guess
      taken.add(guess)
      edited.add(j)
    }
    if (place[j] >= 0) last = place[j]
  })

  const strays = (from) => {
    let found = ''
    for (let v = from; v < count && !taken.has(v); v++) found += tail[v]
    return found
  }
  const lead = strays(0).trim()
  let out = head + (lead ? lead + '\n\n' : '')
  next.forEach((block, j) => {
    const v = place[j]
    if (v < 0) out += block
    else out += (edited.has(j) ? reuseRows(block, text[v], keys[shown[v]]) : text[v]) + tail[v] + strays(v + 1)
    if (j + 1 < next.length) out += v >= 0 && place[j + 1] === v + 1 ? gap[v] : '\n\n'
  })
  return out + gap[count - 1]
}
