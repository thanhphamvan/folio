const LIMIT = 1500

export function added(before, after) {
  let head = 0
  let n = before.length
  let m = after.length
  while (head < n && head < m && before[head] === after[head]) head++
  while (n > head && m > head && before[n - 1] === after[m - 1]) {
    n--
    m--
  }
  n -= head
  m -= head
  const fresh = new Set()
  const all = () => {
    for (let y = 0; y < m; y++) fresh.add(head + y)
    return fresh
  }
  if (!n || !m) return all()

  const max = Math.min(n + m, LIMIT)
  const off = max + 1
  const reach = new Int32Array(2 * max + 3)
  const trace = []
  let steps = -1
  for (let d = 0; d <= max && steps < 0; d++) {
    trace.push(reach.slice(off - d, off + d + 1))
    for (let k = -d; k <= d; k += 2) {
      const down = k === -d || (k !== d && reach[off + k - 1] < reach[off + k + 1])
      let x = down ? reach[off + k + 1] : reach[off + k - 1] + 1
      let y = x - k
      while (x < n && y < m && before[head + x] === after[head + y]) {
        x++
        y++
      }
      reach[off + k] = x
      if (x >= n && y >= m) {
        steps = d
        break
      }
    }
  }
  if (steps < 0) return all()

  let x = n
  let y = m
  for (let d = steps; d > 0; d--) {
    const seen = trace[d]
    const k = x - y
    const down = k === -d || (k !== d && seen[k - 1 + d] < seen[k + 1 + d])
    const from = down ? k + 1 : k - 1
    x = seen[from + d]
    y = x - from
    if (down) fresh.add(head + y)
  }
  return fresh
}
