import { expect, it, vi } from 'vitest'
import fixture from '../fixtures/diagnostics-v1.json'
import { DiagnosticDraft, type DiagnosticDraftApi } from './diagnosticDraft'

const snapshot = { id: '00000000-0000-4000-8000-000000000010', contents: JSON.stringify(fixture) }
const input = { type: 'bug' as const, content: '合成反馈', contact: '' }

function setup(overrides: Partial<DiagnosticDraftApi> = {}) {
  const api = {
    freeze: vi.fn().mockResolvedValue(snapshot),
    release: vi.fn().mockResolvedValue(undefined),
    save: vi.fn().mockResolvedValue('saved'),
    cooldown: vi.fn().mockResolvedValue(0),
    send: vi.fn().mockResolvedValue({ ok: false, code: 'unknownReceipt' }),
    ...overrides,
  }
  return { api, draft: new DiagnosticDraft(api) }
}

it('never sends for an unchecked or new draft, including after offline preview and download', async () => {
  const { api, draft } = setup()
  await draft.preview()
  expect(draft.info?.count).toBe(4)
  expect(draft.range).toBe(24)
  expect(draft.attached).toBe(false)
  await draft.save()
  expect(api.save).toHaveBeenCalledExactlyOnceWith(snapshot.id)
  await expect(draft.send(input)).resolves.toBeNull()
  draft.close()
  expect(api.release).toHaveBeenCalledExactlyOnceWith(snapshot.id)
  const reopened = new DiagnosticDraft(api)
  await reopened.loadCooldown()
  expect(reopened.attached).toBe(false)
  expect(api.send).not.toHaveBeenCalled()
})

it('invalidates confirmation on range changes, refresh and clear, but retries an unchanged submission', async () => {
  const { api, draft } = setup()
  await draft.preview()
  draft.attached = true
  await draft.send(input)
  await draft.send(input)
  const calls = vi.mocked(api.send).mock.calls
  expect(calls[0][1]).toBe(snapshot)
  expect(calls[1][2]).toBe(calls[0][2])
  draft.edited()
  await draft.send(input)
  expect(calls[2][2]).not.toBe(calls[1][2])
  draft.changeRange(72)
  expect(draft.snapshot).toBeNull()
  expect(draft.attached).toBe(false)
  await draft.preview()
  draft.attached = true
  await draft.preview()
  expect(draft.attached).toBe(false)
  vi.mocked(api.send).mockResolvedValueOnce({ ok: false, code: 'expiredSnapshot' })
  draft.attached = true
  await draft.send(input)
  expect(draft.snapshot).toBeNull()
  expect(draft.attached).toBe(false)
  expect(draft.error).toContain('重新预览')
})

it('distinguishes empty, picker cancellation and saving failure without sending', async () => {
  const { api, draft } = setup()
  vi.mocked(api.freeze).mockResolvedValueOnce({ ...snapshot, contents: JSON.stringify({ ...fixture, events: [] }) })
  await draft.preview()
  expect(draft.message).toContain('没有诊断记录')
  await draft.save()
  expect(api.save).not.toHaveBeenCalled()
  await draft.preview()
  vi.mocked(api.save).mockResolvedValueOnce('cancelled').mockRejectedValueOnce(new Error('storage unavailable'))
  await draft.save()
  expect(draft.message).toContain('取消保存')
  await draft.save()
  expect(draft.error).toContain('保存诊断日志失败')
  expect(api.send).not.toHaveBeenCalled()
})
