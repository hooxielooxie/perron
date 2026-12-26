import { expect, mock, test } from 'claude-code/testing'

type On = Parameters<Parameters<typeof test>[1]>[1]

const WORK = { id: 'work-a', number: 2, name: 'Работа A', workspace: 'Northwind' }
const PROFILES = [
  { id: 'personal', number: 1, name: 'Личный', workspace: null, running: true, signedIn: true, fiveHours: 12, week: 30 },
  { ...WORK, running: false, signedIn: true, fiveHours: null, week: null },
]

// Stands for perron.exe and the engine; returns the commands it was asked to run.
function world(on: On, replies: Record<string, object>): string[][] {
  const ran: string[][] = []

  mock.env(on, {
    USERPROFILE: 'C:\\U',
    CLAUDE_CODE_EXECPATH: 'C:\\U\\.perron\\windows\\claude-1\\claude.exe',
    CLAUDE_CODE_ORGANIZATION_UUID: 'w1',
  })
  on('session.cwd', () => ({ value: 'D:\\work' }))
  on('session.start', (_, e) => ({ cwd: e.cwd }))
  on('command.register', () => ({ value: { command: 'perron' } }))
  on('tool.register', (_, e) => ({ value: { tool: `mcp__perron__${e.name}` } }))
  on('process.run', (_, e) => {
    const [exe, ...args] = e.argv
    const reply = replies[args[0] ?? ''] ?? { error: 'Нет такого' }

    expect(exe).toBe('C:\\U\\.perron\\bin\\perron.exe')
    ran.push(args)

    return {
      value: {
        exitCode: 'error' in reply ? 1 : 0,
        stdout: JSON.stringify(reply),
        stderr: '',
        isStdoutTruncated: false,
        isStderrTruncated: false,
      },
    }
  })

  return ran
}

test('the status line names the Claude this session belongs to', async ($, on) => {
  const shown: (string | undefined)[] = []
  world(on, { whoami: WORK })
  on('ui.status', (_, e) => {
    shown.push(e.text)

    return { value: undefined }
  })

  await $.session.start({ cwd: 'D:\\work', surface: 'desktop', isInteractive: true })

  expect(shown).toEqual(['2 · Работа A · Northwind'])
})

test('/perron lists every Claude and marks this one', async ($, on) => {
  world(on, { profiles: { profiles: PROFILES }, whoami: WORK })

  const { text } = await $.command.run({ command: 'perron', args: '' })

  expect(text).toMatch(/1\. Личный · open · 5 hours 12% · week 30%/)
  expect(text).toMatch(/2\. Работа A \(you are here\) · Northwind · closed/)
})

test('/perron says which Claude has the most room, if Perron knows', async ($, on) => {
  const replies = { profiles: { profiles: PROFILES, mostRoom: 'personal' as string | null | undefined }, whoami: WORK }
  world(on, replies)
  const list = async () => (await $.command.run({ command: 'perron', args: '' })).text

  expect(await list()).toMatch(/\nMost room now: 1\. Личный\n/)
  for (const unknown of [null, undefined, 'gone']) {
    replies.profiles.mostRoom = unknown
    expect(await list()).not.toMatch(/Most room/)
  }
})

test('/perron opens a window, a folder and a terminal by a name with spaces', async ($, on) => {
  const ran = world(on, { open: WORK, terminal: WORK })

  await $.command.run({ command: 'perron', args: 'Работа A' })
  await $.command.run({ command: 'perron', args: 'Работа A сюда' })
  await $.command.run({ command: 'perron', args: '2 терминал' })

  expect(ran).toEqual([
    ['open', 'Работа A'],
    ['open', 'Работа A', '--folder', 'D:\\work'],
    ['terminal', '2', '--folder', 'D:\\work'],
  ])
})

test('/perron says when sign-in answers would not come back through Perron', async ($, on) => {
  world(on, { login: { ...WORK, handlesLinks: false } })

  const { text } = await $.command.run({ command: 'perron', args: '2 вход' })

  expect(text).toMatch(/Choose Perron/)
})

test('an error from Perron is shown as it is', async ($, on) => {
  world(on, {})

  const { text } = await $.command.run({ command: 'perron', args: '9' })

  expect(text).toBe('Нет такого')
})

test('the model finds and reads another session', async ($, on) => {
  const ran = world(on, { sessions: { sessions: [{ id: 's1' }] }, read: { id: 's1', messages: [] } })

  const found = await $.tool.call({ tool: 'mcp__perron__sessions', query: 'отчёт' })
  const read = await $.tool.call({ tool: 'mcp__perron__read_session', id: 's1', last: 5 })

  // Claude Code refuses an object as a tool's result, but the test kit lets it pass.
  expect(found.result).toBe('{"sessions":[{"id":"s1"}]}')
  expect(read.result).toBe('{"id":"s1","messages":[]}')
  expect(ran).toEqual([
    ['sessions', '--limit', '30', '--query', 'отчёт'],
    ['read', 's1', '--last', '5'],
  ])
})

test('the mod speaks the language Perron is set to', async ($, on) => {
  world(on, { language: { language: 'ru' }, profiles: { profiles: PROFILES }, whoami: WORK })
  on('ui.status', () => ({ value: undefined }))

  await $.session.start({ cwd: 'D:\\work', surface: 'desktop', isInteractive: true })
  const { text } = await $.command.run({ command: 'perron', args: '' })

  expect(text).toMatch(/2\. Работа A \(вы здесь\) · Northwind · закрыт/)
})

test('the limits that came with an answer go to Perron', async ($, on) => {
  const ran = world(on, { measured: { ok: true } })
  on('session.measure', (_, e) => ({ changed: e.changed }))
  const measured = {
    context: { window: 200_000 },
    rateLimits: [
      { kind: 'five_hour', percentUsed: 46.5, resetsAt: '2026-03-03T12:50:00Z' },
      { kind: 'seven_day', percentUsed: 89 },
      { kind: 'spend_limit', percentUsed: 3 },
    ],
  }

  await $.session.measure({ ...measured, changed: ['context', 'rateLimits'] })
  await $.session.measure({ ...measured, changed: ['context'] })
  await $.session.measure({ ...measured, rateLimits: [], changed: ['rateLimits'] })

  expect(ran).toEqual([
    [
      'measured',
      ...['--workspace', 'w1', '--exec', 'C:\\U\\.perron\\windows\\claude-1\\claude.exe', '--config-dir', ''],
      ...['--five-hours', '46.5', '--five-hours-end', '2026-03-03T12:50:00Z', '--week', '89'],
    ],
  ])
})
