import { ref } from 'vue'

// State lives in the URL hash: #/<view>?key=value
function parse() {
  const [path, q] = location.hash.replace(/^#\/?/, '').split('?')
  return { view: path || 'mistakes', query: Object.fromEntries(new URLSearchParams(q ?? '')) as Record<string, string> }
}

export const route = ref(parse())
addEventListener('hashchange', () => (route.value = parse()))

export function setQuery(patch: Record<string, string | undefined>) {
  const q = new URLSearchParams(route.value.query)
  for (const [k, v] of Object.entries(patch)) v ? q.set(k, v) : q.delete(k)
  const s = q.toString()
  history.replaceState(null, '', `#/${route.value.view}${s ? `?${s}` : ''}`)
  route.value = parse()
}
