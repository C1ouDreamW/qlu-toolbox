import { API_ORIGIN } from '../../../packages/release-contract/update-contract.mjs'
import { buildInformation } from './build-info'

const FEEDBACK_URL = `${API_ORIGIN}/api/v1/feedback`
const REQUEST_TIMEOUT_MS = 10_000

export interface FeedbackInput {
  type: 'bug' | 'suggestion'
  content: string
  contact: string
}

export async function submitFeedback(input: FeedbackInput, appVersion: string): Promise<{ id: string }> {
  const controller = new AbortController()
  const timeout = window.setTimeout(() => controller.abort(), REQUEST_TIMEOUT_MS)
  try {
    const response = await fetch(FEEDBACK_URL, {
      method: 'POST',
      redirect: 'error',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({
        ...input,
        platform: 'android',
        appVersion,
        channel: buildInformation.channel,
        systemVersion: navigator.userAgent.slice(0, 120),
      }),
      signal: controller.signal,
    })
    const result = await response.json().catch(() => null) as { id?: unknown; detail?: unknown } | null
    if (response.status !== 201) throw new Error(typeof result?.detail === 'string' ? result.detail : `反馈服务返回 ${response.status}`)
    if (typeof result?.id !== 'string' || !result.id.trim()) throw new Error('反馈服务响应无效')
    return { id: result.id }
  } catch (error) {
    if (error instanceof DOMException && error.name === 'AbortError') throw new Error('发送超时，请检查网络后重试')
    throw error
  } finally {
    window.clearTimeout(timeout)
  }
}
