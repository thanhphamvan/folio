import { parse } from 'yaml'

export function parseContract(text) {
  const contract = parse(text, { intAsBigInt: true })
  if (contract?.kind !== 'DataContract' || !Array.isArray(contract.schema)) {
    throw new Error('Expected kind: DataContract and a schema list.')
  }
  return contract
}

// Examples may be scalars or objects; BigInt (intAsBigInt) has no JSON form.
const show = value => typeof value === 'object' && value !== null
  ? JSON.stringify(value, (_, v) => typeof v === 'bigint' ? v.toString() : v)
  : String(value)

export function* fields(properties = [], prefix = '') {
  for (const field of properties) {
    const name = prefix + (field.name ?? field.physicalName ?? '—')
    const type = [field.logicalType, field.physicalType].filter(Boolean).join(' / ')
    const rules = [field.primaryKey && 'Primary key', field.required && 'Required', field.unique && 'Unique']
    const examples = (field.examples ?? []).map(show).join(', ')
    yield [name, type, rules.filter(Boolean).join(', '), field.description ?? '', examples]
    yield* fields(field.properties, name + '.')
    yield* fields(field.items?.properties, name + '[].')
  }
}

export function contractView(h, text) {
  const source = h('details', {}, h('summary', {}, 'Source YAML'), h('pre', {}, text))
  const article = h('article', { className: 'contract' })
  try {
    const data = parseContract(text)
    const meta = [
      'ODCS ' + (data.apiVersion ?? ''), data.domain, data.dataProduct,
      data.version != null && 'Version ' + data.version, data.status,
    ]
    article.append(h('small', {}, meta.filter(Boolean).join(' · ')), h('h1', {}, data.name ?? data.id ?? 'Data contract'))
    const description = data.description
    if (typeof description === 'string') article.append(h('p', {}, description))
    for (const key of ['purpose', 'usage', 'limitations']) {
      if (description?.[key]) article.append(h('p', {}, h('strong', {}, key + ' · '), description[key]))
    }
    for (const object of data.schema) {
      article.append(h('h2', {}, object.name ?? object.physicalName ?? 'Schema'))
      if (object.description) article.append(h('p', {}, object.description))
      const head = ['Field', 'Type', 'Constraints', 'Description', 'Examples']
      const table = h('table', {}, h('thead', {}, h('tr', {}, ...head.map(label => h('th', {}, label)))))
      const body = h('tbody')
      for (const row of fields(object.properties)) {
        body.append(h('tr', {}, ...row.map(value => h('td', {}, String(value)))))
      }
      table.append(body)
      if (body.childElementCount) article.append(h('div', {}, table))
    }
  } catch (error) {
    article.replaceChildren(h('p', { role: 'alert' }, 'Cannot preview this contract. ' + error.message))
    source.open = true
  }
  article.append(source)
  return article
}
