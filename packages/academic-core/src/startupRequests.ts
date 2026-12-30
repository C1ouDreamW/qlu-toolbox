type Channel = 'stable' | 'alpha'
type Purpose = 'update' | 'beacon' | 'announcement' | 'config'
type RequestState = { successAt?: number; failedAt?: number; manualAt?: number; announcement?: unknown }
type RequestStorage = {
  getItem(key: string): string | null
  setItem(key: string, value: string): void | Promise<void>
}

const HOUR = 3_600_000
const RETRY_DELAY = 5 * 60_000
export const MANUAL_CHECK_HINT = '手动检查间隔为 30 秒，请稍后再试'

function recent(time: number | undefined, duration: number, now: number) {
  return time !== undefined && now - time < duration
}

export interface PublicAnnouncement {
  id: string
  title: string
  body: string
  level: 'info' | 'warning'
  url?: string
  expiresAt?: string
}

function validExpiry(value: unknown, now: number): value is string {
  if (typeof value !== 'string' || !/^\d{4}-\d{2}-\d{2}T(?:[01]\d|2[0-3]):[0-5]\d:[0-5]\d(?:\.\d+)?(?:Z|[+-]\d{2}:\d{2})$/.test(value) ||
      value.startsWith('0000') || !(Date.parse(value) > now)) return false
  const date = value.slice(0, 10)
  const parsed = new Date(`${date}T00:00:00Z`)
  return Number.isFinite(parsed.getTime()) && parsed.toISOString().slice(0, 10) === date
}

// null 仅表示协议明确的无公告；undefined 表示数据不可信。
function parseAnnouncement(raw: unknown, now: number): PublicAnnouncement | null | undefined {
  if (raw === null) return null
  const item = raw as Partial<PublicAnnouncement> | undefined
  if (!item || typeof item.id !== 'string' || !item.id.trim() ||
      typeof item.title !== 'string' || !item.title.trim() || typeof item.body !== 'string' || !item.body.trim() ||
      (item.level !== 'info' && item.level !== 'warning')) return undefined
  const expiresAt = item.expiresAt
  if (expiresAt != null && !validExpiry(expiresAt, now)) return undefined
  let url: string | undefined
  if (typeof item.url === 'string' && /^https:\/\/[^/@\\?#]+(?:[/?#]|$)/.test(item.url)) {
    try {
      const parsed = new URL(item.url)
      if (parsed.protocol === 'https:' && !parsed.username && !parsed.password) url = item.url
    } catch { /* 无效外链不影响公告正文。 */ }
  }
  return { id: item.id, title: item.title, body: item.body, level: item.level, url, expiresAt: expiresAt ?? undefined }
}

/** 只按启动或用户操作调度。读写由各端提供，不持久化更新清单和安装地址。 */
export function createStartupRequests(storage: RequestStorage) {
  const unsaved = new Map<string, RequestState>()
  const inFlight = new Set<string>()

  function record(channel: Channel, purpose: Purpose) {
    const key = `lumatile:request:${channel}:${purpose}`
    const now = Date.now()
    let raw = unsaved.get(key)
    if (!raw) {
      try { raw = JSON.parse(storage.getItem(key) ?? 'null') } catch { /* 无效缓存按首次请求处理。 */ }
    }
    const timestamp = (value?: number) =>
      value !== undefined && Number.isSafeInteger(value) && value >= 0 && value <= now ? value : undefined
    const successAt = timestamp(raw?.successAt)
    const failedAt = timestamp(raw?.failedAt)
    const manualAt = timestamp(raw?.manualAt)
    async function save(next: RequestState) {
      try {
        await storage.setItem(key, JSON.stringify(next))
        unsaved.delete(key)
      } catch { unsaved.set(key, next) }
    }
    return { key, now, successAt, failedAt, manualAt, announcement: raw?.announcement, save }
  }

  async function update<T>(channel: Channel, manual: boolean, check: () => Promise<T | null>, mandatory?: (item: T) => boolean) {
    const { key, now, successAt, failedAt, manualAt, save } = record(channel, 'update')
    if (inFlight.has(key) || (manual ? recent(manualAt, 30_000, now)
      : recent(successAt, 6 * HOUR, now) || recent(failedAt, RETRY_DELAY, now))) {
      return { status: 'cooldown' } as const
    }
    inFlight.add(key)
    try {
      if (manual) await save({ successAt, failedAt, manualAt: now })
      const item = await check()
      // 强制更新不可通过重启跳过；下次启动必须重新核验在线清单。
      await save({ successAt: item && mandatory?.(item) ? undefined : Date.now(), manualAt: manual ? now : manualAt })
      return { status: 'checked', item } as const
    } catch {
      if (!manual) await save({ failedAt: Date.now(), manualAt })
      return { status: 'failed' } as const
    } finally { inFlight.delete(key) }
  }

  async function beacon(send: () => Promise<boolean>) {
    const { key, now, successAt, failedAt, save } = record('stable', 'beacon')
    if (inFlight.has(key) || recent(failedAt, RETRY_DELAY, now) ||
        (successAt !== undefined && new Date(successAt).toDateString() === new Date(now).toDateString())) return
    inFlight.add(key)
    try {
      const sent = await send().catch(() => false)
      await save(sent ? { successAt: Date.now() } : { failedAt: Date.now() })
    } finally { inFlight.delete(key) }
  }

  async function announcement(channel: Channel, fetchItem: () => Promise<unknown>) {
    const { key, now, successAt, failedAt, announcement, save } = record(channel, 'announcement')
    if (inFlight.has(key) || recent(failedAt, RETRY_DELAY, now)) return null
    if (successAt !== undefined && recent(successAt, HOUR, now)) {
      // 以取得时刻复核缓存结构，已自然过期的公告在本轮缓存期内静默隐藏。
      const item = parseAnnouncement(announcement, successAt)
      if (item !== undefined) return item?.expiresAt && Date.parse(item.expiresAt) <= now ? null : item
    }
    inFlight.add(key)
    try {
      const raw = await fetchItem().catch(() => undefined)
      const item = parseAnnouncement(raw, Date.now())
      await save(item === undefined ? { failedAt: Date.now() } : { successAt: Date.now(), announcement: item })
      return item ?? null
    } finally { inFlight.delete(key) }
  }

  // 退避仅跳过联网；各端仍按原有 TTL、条件请求和离线规则读取配置。
  async function config<T>(channel: Channel, load: (cacheOnly: boolean) => Promise<{ value: T; failed: boolean }>) {
    const { key, now, failedAt, save } = record(channel, 'config')
    if (inFlight.has(key) || recent(failedAt, RETRY_DELAY, now)) return (await load(true)).value
    inFlight.add(key)
    try {
      const result = await load(false)
      if (result.failed) await save({ failedAt: Date.now() })
      else if (failedAt !== undefined) await save({})
      return result.value
    } catch (error) {
      await save({ failedAt: Date.now() })
      throw error
    } finally { inFlight.delete(key) }
  }

  return { update, beacon, announcement, config }
}
