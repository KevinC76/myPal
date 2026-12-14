<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { api, day, type Drill, type DrillResult, type Goal, type Progress } from '../api'
import { route, setQuery } from '../route'

const goals = ref<Goal[] | null>(null)
const error = ref('')
const selected = computed(() => route.value.query.goal ?? '')
const goal = computed(() => goals.value?.find((g) => g.id === selected.value) ?? null)

async function load() {
  error.value = ''
  try {
    goals.value = await api<Goal[]>('/goals')
    if (!selected.value && goals.value.length) setQuery({ goal: goals.value[0].id })
  } catch (e) { error.value = (e as Error).message }
}
load()

// New goal
const form = ref({ text: '', lang: 'en', target_date: '' })
const creating = ref(false)
const createError = ref('')
async function create() {
  creating.value = true; createError.value = ''
  try {
    const g = await api<Goal>('/goals', { body: form.value })
    form.value.text = ''
    await load()
    setQuery({ goal: g.id })
  } catch (e) { createError.value = (e as Error).message }
  finally { creating.value = false }
}

// Practice and progress for the selected goal
const drills = ref<Drill[] | null>(null)
const answers = ref<Record<string, string>>({})
const results = ref<Record<string, DrillResult | 'busy'>>({})
const progress = ref<Progress[] | null>(null)
const drillError = ref('')

async function loadProgress() {
  progress.value = null
  if (selected.value) progress.value = await api<Progress[]>(`/goals/${selected.value}/progress`).catch(() => [])
}
watch(selected, () => { drills.value = null; results.value = {}; answers.value = {}; loadProgress() }, { immediate: true })

async function practice() {
  drillError.value = ''
  drills.value = null
  try { drills.value = await api<Drill[]>(`/goals/${selected.value}/drills`, { body: { n: 3 } }) }
  catch (e) { drillError.value = (e as Error).message; drills.value = [] }
  results.value = {}
}

async function answer(d: Drill, response?: string) {
  const r = response ?? answers.value[d.id] ?? ''
  if (!r.trim()) return
  results.value[d.id] = 'busy'
  try {
    results.value[d.id] = await api<DrillResult>(`/drills/${d.id}/answer`, { body: { response: r } })
    loadProgress()
  } catch (e) { results.value[d.id] = { correct: false, expected: '', feedback: (e as Error).message, next_review_days: 0 } }
}
const result = (id: string) => (typeof results.value[id] === 'object' ? (results.value[id] as DrillResult) : null)
</script>

<template>
  <section aria-labelledby="goals-h" class="stack">
    <div class="head-row">
      <h1 id="goals-h">Goals</h1>
      <p class="muted">Say what you want to get right. Practice comes from your own mistakes, and a pattern counts as improved when it shows up less in your real writing.</p>
    </div>

    <div class="split">
      <div class="stack">
        <div v-if="error" class="state state--error" role="alert"><p>{{ error }}</p><button type="button" class="btn btn--quiet" @click="load">Try again</button></div>
        <ul v-else-if="!goals" class="ruled-list" aria-busy="true"><li v-for="i in 2" :key="i" class="skeleton fix-row"><span /></li></ul>
        <p v-else-if="!goals.length" class="state muted">No goals yet. Write one below.</p>
        <ul v-else class="ruled-list goal-list">
          <li v-for="g in goals" :key="g.id">
            <a :href="`#/goals?goal=${g.id}`" :aria-current="g.id === selected ? 'true' : undefined">
              <span class="goal-list__text">{{ g.text }}</span>
              <span class="muted small">{{ g.lang }}, {{ g.patterns.length }} {{ g.patterns.length === 1 ? 'pattern' : 'patterns' }}{{ g.target_date ? `, by ${g.target_date}` : '' }}</span>
            </a>
          </li>
        </ul>

        <form class="well form" @submit.prevent="create">
          <h2>New goal</h2>
          <label class="field">
            <span>What do you want to get right?</span>
            <textarea v-model="form.text" name="goal" rows="2" required placeholder="Write formal English emails without article mistakes" />
          </label>
          <div class="form__row">
            <label class="field"><span>Language</span><input v-model="form.lang" name="lang" required maxlength="5" autocomplete="off" /></label>
            <label class="field"><span>Target date</span><input v-model="form.target_date" name="target_date" type="date" /></label>
          </div>
          <span class="helper error-text" role="alert">{{ createError }}</span>
          <button type="submit" class="btn" :disabled="creating || !form.text.trim()" :aria-busy="creating">{{ creating ? 'Matching your mistakes' : 'Create goal' }}</button>
        </form>
      </div>

      <div v-if="goal" class="stack">
        <div class="head-row">
          <h2>{{ goal.text }}</h2>
          <p class="muted small">Since {{ day(goal.created) }}</p>
        </div>

        <table v-if="progress?.length" class="table">
          <thead><tr><th scope="col">Pattern</th><th scope="col">Drills passed</th><th scope="col">Last 14 days</th><th scope="col">14 days before</th><th scope="col">Next review</th></tr></thead>
          <tbody>
            <tr v-for="p in progress" :key="p.pattern_id">
              <td>{{ p.description }} <span v-if="p.improved" class="tag tag--in">improving</span></td>
              <td class="num">{{ p.drills_passed }} of {{ p.drills_total }}</td>
              <td class="num">{{ p.recent }}</td>
              <td class="num">{{ p.previous }}</td>
              <td class="num">{{ p.due_in_days ? `in ${p.due_in_days} days` : 'now' }}</td>
            </tr>
          </tbody>
        </table>
        <p v-else-if="progress" class="muted">This goal has no patterns yet: make a few mistakes in this language first.</p>

        <div class="toolbar">
          <button type="button" class="btn" @click="practice">Practise now</button>
        </div>
        <p v-if="drillError" class="error-text">{{ drillError }}</p>
        <p v-else-if="drills && !drills.length" class="state muted">Nothing is due. Come back when a pattern’s next review arrives.</p>

        <ol v-if="drills?.length" class="drills">
          <li v-for="d in drills" :key="d.id" class="well drill">
            <p class="drill__prompt">{{ d.prompt }}</p>
            <div v-if="d.kind === 'choose'" class="actions">
              <button v-for="c in d.choices" :key="c" type="button" class="btn btn--quiet" :disabled="!!results[d.id]" @click="answer(d, c)">{{ c }}</button>
            </div>
            <form v-else class="form__row" @submit.prevent="answer(d)">
              <label class="field grow">
                <span class="visually-hidden">Your answer</span>
                <input v-model="answers[d.id]" :name="`answer-${d.id}`" autocomplete="off" :placeholder="d.kind === 'fix' ? 'The corrected sentence' : 'Your sentence'" :disabled="!!result(d.id)" />
              </label>
              <button type="submit" class="btn btn--quiet" :disabled="!!results[d.id]">Check</button>
            </form>
            <p v-if="results[d.id] === 'busy'" class="muted small" aria-busy="true">Checking</p>
            <p v-else-if="result(d.id)" class="small" role="status">
              <span class="tag" :class="result(d.id)!.correct ? 'tag--in' : 'tag--out'">{{ result(d.id)!.correct ? 'correct' : 'not yet' }}</span>
              {{ result(d.id)!.feedback }}
              <span v-if="result(d.id)!.correct" class="muted">Next review in {{ result(d.id)!.next_review_days }} days.</span>
            </p>
          </li>
        </ol>
      </div>
    </div>
  </section>
</template>
