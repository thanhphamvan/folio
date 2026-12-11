const BREAK = /^<br\s*\/?>$/i

export function breaksInCells(node, inCell = false) {
  for (const child of node.children ?? []) {
    if (inCell && child.type === 'html' && BREAK.test(child.value)) {
      child.type = 'break'
      delete child.value
    } else {
      breaksInCells(child, inCell || child.type === 'tableCell')
    }
  }
}

export const cellBreak = (usual) => (node, parent, state, info) => {
  if (!state.stack.includes('tableCell')) return usual(node, parent, state, info)
  const rest = parent.children.slice(parent.children.indexOf(node))
  return parent.type === 'tableCell' && rest.every((next) => next.type === 'break') ? '' : '<br>'
}
