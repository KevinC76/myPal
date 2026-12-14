<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { api, CATEGORIES, day, label, type Example, type Mistake, type Pattern } from '../api'
import { route, setQuery } from '../route'

const emit = defineEmits<{ changed: [] }>()
const windows = [['7', '7 days'], ['30', '30 days'], ['90', '90 days'], ['all', 'All time']]
const days = computed(() => route.value.query.days ?? '30')
const lang = computed(() => route.value.query.lang ?? '')
const category = computed(() => route.value.query.category ?? '')
const showIgnored = computed(() => route.value.query.ignored === '1')

const patterns = ref<Pattern[] | null>(null)
const recent = ref<Mistake[] | null>(null)
const error = ref('')
const open = ref<Record<string, Example[] | 'loading' | string>>({})
const undo = ref<Pattern | null>(null)

async function load() {
  error.value = ''
  patterns.value = null
  const q = new URLSearchParams()
  if (days.value !== 'all') q.set('days', days.value)
  if (lang.value) q.set('lang', lang.value)
  if (category.value) q.set('category', category.value)
  if (showIgnored.value) q.set('all', 'true')
  try {
    const [p, m] = await Promise.all([api<Pattern[]>(`/patterns?${q}`), api<Mistake[]>('/mistakes?limit=12')])
    patterns.value = p
    recent.value = m
  } catch (e) { error.value = (e as Error).message }
}
watch(() => route.value.query, load, { immediate: true, deep: true })

const languages = computed(() => [...new Set((recent.value ?? []).map((m) => m.lang).concat((patterns.value ?? []).map((p) => p.lang)))].sort())

/** Day counts for the bar strip: the window's days (30 for all time), oldest first. */
function strip(p: Pattern) {
  const n = days.value === 'all' ? 30 : Number(days.value)
  const today = Math.floor(Date.now() / 86_400_000)
  const by = new Map(p.trend)
  return Array.from({ length: n }, (_, i) => by.get(today - n + 1 + i) ?? 0)
}
const peak = (p: Pattern) => Math.max(1, ...strip(p))
const pairs = (p: Pattern) => [...new Map(p.examples.map(([o, c]) => [`${o}\u0000${c}`, [o, c] as [string, string]])).values()].slice(0, 3)
/** Fewer in the last 14 days than the 14 before: from real occurrences, nothing else. */
function improving(p: Pattern) {
  const today = Math.floor(Date.now() / 86_400_000)
  let recentN = 0, before = 0
  for (const [d, c] of p.trend) {
    if (d > today - 14) recentN += c
    else if (d > today - 28) before += c
  }
  return before > 0 && recentN < before
}

async function toggleExamples(p: Pattern) {
  if (open.value[p.id]) { delete open.value[p.id]; return }
  open.value[p.id] = 'loading'
  try { open.value[p.id] = await api<Example[]>(`/patterns/${p.id}/examples`) }
  catch (e) { open.value[p.id] = (e as Error).message }
}

async function suppress(p: Pattern, on: boolean) {
  await api(`/patterns/${p.id}/suppress`, { body: { on } })
  undo.value = on ? p : null
  await load()
}

async function removePattern(p: Pattern) {
  if (!confirm(`Delete "${p.description}" and its ${p.count} remembered mistakes? This cannot be undone.`)) return
  await api('/delete', { body: { kind: 'pattern', id: p.id } })
  await load(); emit('changed')
}

async function removeMistake(m: Mistake) {
  await api('/delete', { body: { kind: 'mistake', id: m.id } })
  await load(); emit('changed')
}
</script>

<template>
  <section aria-labelledby="mistakes-h" class="stack">
    <div class="head-row">
      <h1 id="mistakes-h">Your recurring mistakes</h1>
      <p class="muted">Every mistake you make is remembered and grouped with the ones like it.</p>
    </div>

    <form class="filters" @submit.prevent>
      <fieldset class="seg">
        <legend class="visually-hidden">Time window</legend>
        <template v-for="[v, t] in windows" :key="v">
          <input :id="`w${v}`" type="radio" name="window" :value="v" :checked="days === v" @change="setQuery({ days: v })" />
          <label :for="`w${v}`">{{ t }}</label>
        </template>
      </fieldset>
      <label class="field field--inline">
        <span>Language</span>
        <select name="lang" :value="lang" @change="setQuery({ lang: ($event.target as HTMLSelectElement).value || undefined })">
          <option value="">All</option>
          <option v-for="l in languages" :key="l" :value="l">{{ l }}</option>
        </select>
      </label>
      <label class="field field--inline">
        <span>Category</span>
        <select name="category" :value="category" @change="setQuery({ category: ($event.target as HTMLSelectElement).value || undefined })">
          <option value="">All</option>
          <option v-for="c in CATEGORIES" :key="c" :value="c">{{ label(c) }}</option>
        </select>
      </label>
      <label class="check">
        <input type="checkbox" name="ignored" :checked="showIgnored" @change="setQuery({ ignored: ($event.target as HTMLInputElement).checked ? '1' : undefined })" />
        <span>Show ignored</span>
      </label>
    </form>

    <p v-if="undo" class="notice" role="status">
      “{{ undo.description }}” will no longer be flagged.
      <button type="button" class="link" @click="suppress(undo, false)">Undo</button>
    </p>

    <div v-if="error" class="state state--error" role="alert">
      <p>Could not load your mistakes: {{ error }}</p>
      <button type="button" class="btn btn--quiet" @click="load">Try again</button>
    </div>
    <ol v-else-if="!patterns" class="ledger" aria-busy="true" aria-label="Loading patterns">
      <li v-for="i in 3" :key="i" class="ledger__row skeleton"><span /><span /><span /></li>
    </ol>
    <div v-else-if="!patterns.length" class="state">
      <h2>Nothing to show for this window</h2>
      <p class="muted">Write in any app with myPal running: mistakes you make show up here, grouped by pattern. Or try a sentence in Improve.</p>
      <a class="btn btn--quiet" href="#/improve">Check a sentence</a>
    </div>
    <ol v-else class="ledger">
      <li v-for="p in patterns" :key="p.id" class="ledger__row">
        <p class="ledger__count num" :aria-label="`${p.count} ${p.count === 1 ? 'time' : 'times'}`">{{ p.count }}</p>
        <div class="ledger__main">
          <h2 class="ledger__title">{{ p.description }}</h2>
          <p class="ledger__pairs">
            <span v-for="([o, c], i) in pairs(p)" :key="i" class="pair"><del>{{ o }}</del> <ins>{{ c }}</ins></span>
          </p>
          <p class="muted small">{{ label(p.category) }}, {{ p.lang }}, last on {{ day(p.last_ts) }}</p>
          <div v-if="open[p.id]" class="examples">
            <p v-if="open[p.id] === 'loading'" class="muted small" aria-busy="true">Finding examples of correct use</p>
            <p v-else-if="typeof open[p.id] === 'string'" class="small error-text">{{ open[p.id] }}</p>
            <ul v-else class="examples__list">
              <li v-for="(x, i) in (open[p.id] as Example[])" :key="i">
                <span>{{ x.text }}</span>
                <span class="tag" :class="x.source === 'own' ? 'tag--in' : 'tag--out'">{{ x.source === 'own' ? 'yours' : 'generated' }}</span>
              </li>
            </ul>
          </div>
        </div>
        <div class="ledger__side">
          <svg class="strip" :viewBox="`0 0 ${strip(p).length * 4} 24`" preserveAspectRatio="none" role="img" :aria-label="`Occurrences per day over ${days === 'all' ? 30 : days} days`">
            <rect v-for="(c, i) in strip(p)" :key="i" :x="i * 4" :y="24 - Math.max(c ? 2 : 1.5, (c / peak(p)) * 24)" width="3" :height="Math.max(c ? 2 : 1.5, (c / peak(p)) * 24)" :class="c ? 'strip__on' : 'strip__off'" />
          </svg>
          <span class="muted small">Per day, last {{ days === 'all' ? 30 : days }} days</span>
          <span v-if="p.suppressed" class="tag tag--out">ignored</span>
          <span v-else-if="improving(p)" class="tag tag--in">improving</span>
          <div class="actions">
            <button type="button" class="btn btn--quiet btn--s" :aria-expanded="!!open[p.id]" @click="toggleExamples(p)">Examples</button>
            <button v-if="!p.suppressed" type="button" class="btn btn--quiet btn--s" @click="suppress(p, true)">Not a mistake</button>
            <button v-else type="button" class="btn btn--quiet btn--s" @click="suppress(p, false)">Flag again</button>
            <button type="button" class="link small" @click="removePattern(p)">Delete</button>
          </div>
        </div>
      </li>
    </ol>
  </section>

  <section v-if="recent?.length" aria-labelledby="recent-h" class="stack">
    <h2 id="recent-h">Recently remembered</h2>
    <table class="table">
      <thead><tr><th scope="col">Date</th><th scope="col">Mistake</th><th scope="col">App</th><th scope="col">Outcome</th><th scope="col"><span class="visually-hidden">Actions</span></th></tr></thead>
      <tbody>
        <tr v-for="m in recent" :key="m.id">
          <td class="num">{{ day(m.ts) }}</td>
          <td><span class="pair"><del>{{ m.original }}</del> <ins>{{ m.correction }}</ins></span><span class="muted small block">{{ m.sentence }}</span></td>
          <td class="muted small">{{ m.app || 'myPal' }}</td>
          <td><span class="tag" :class="m.outcome === 'accepted' ? 'tag--in' : 'tag--out'">{{ m.outcome }}</span></td>
          <td><button type="button" class="link small" :aria-label="`Delete ${m.original}`" @click="removeMistake(m)">Delete</button></td>
        </tr>
      </tbody>
    </table>
  </section>
</template>
