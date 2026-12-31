# 服务端公开契约

一格有光（LumaTile）的服务端、公开官网与维护者控制台已拆分至独立私有仓库维护。本仓库仅包含客户端及发布工具，并通过本文档约定的公开 HTTP/JSON 契约与 GitHub Release 产物与服务端解耦对接。

- **主服务域名**：`https://api.lumatile.cn`
- **历史兼容域名**：`https://lumatile.ishua.cloud`（仅用于兼容已发布旧客户端）
- **客户端官方下载入口**：`https://lumatile.cn`
- **公开渠道**：`stable`、`alpha`（`debug` 渠道关闭在线更新、公告、热更新配置与匿名统计）

> 隐私底线：服务端绝不收集、中转或存储用户的教务账号、密码、Cookie、课表或成绩数据。本文档仅描述面向客户端的公开只读数据面与匿名上报接口，不包含任何私有管理接口。

## 一、旧版客户端的兼容端点（`v2.0.4` 等）

服务端在隔离兼容层持续为已发布的旧版客户端提供以下端点：

| 用途 | 方法与地址 | 请求 / 响应要点 |
| --- | --- | --- |
| 反馈提交 | `POST https://api.lumatile.cn/v1/feedback-submissions` | JSON 请求体：`type`（`"bug"` \| `"suggestion"`）、`content`（2–2000 字符）、`contact`（0–120 字符）、`platform`（`"desktop"` \| `"android"`）、`appVersion`、`systemVersion`，可选 `channel`。成功返回 `201 { "id": "..." }`；错误返回含 `detail` 字段的 JSON。更早版本使用的 `POST https://lumatile.ishua.cloud/api/feedback` 服务端仍保留兼容。 |
| 渠道公告 | `GET https://api.lumatile.cn/{stable\|alpha}/announcement.json` | 有生效公告时返回旧扁平 schema v1 JSON：`{ "schemaVersion": 1, "id": "...", "title": "...", "body": "...", "level": "info" \| "warning", "url"?: "https://...", "expiresAt"?: "RFC3339" }`。无公告时返回 `404`。 |
| Android 直连开关 | `GET https://api.lumatile.cn/android/distribution.json` | 返回 `{ "mode": "server" \| "website", ... }`；开关关闭或请求失败时客户端回退至官网 / GitHub 下载。 |
| Android 更新清单 | `GET https://api.lumatile.cn/{stable\|alpha}/android.json` | schema v1 清单，与 GitHub 备用清单 `updates/android.json` / `updates/android-alpha.json` 指向同一已签名 APK；客户端共同校验 `applicationId`、`versionCode`、`sha256`、`size` 与 `apkUrl`。 |
| 匿名活跃心跳 | `GET https://lumatile.ishua.cloud/beacon/{desktop\|android}` | 查询参数：`v`、`os`、`arch`（桌面端）、`id`（随机安装 UUID）。返回 `204 No Content`，不含任何个人或学业数据。 |
| 下载页跳转 | `https://lumatile.cn/download/#download-{windows\|mac\|android}` | 桌面端更新提示及移动端外链跳转入口。 |

## 二、现行统一公开契约

### 通用约定

- **编码与错误格式**：UTF-8 JSON；API 错误响应统一遵循 RFC 7807 Problem Details（`application/problem+json`），包含 `type`、`title`、`status`、`code`、`detail`。
- **静态直出与缓存**：`/public/...` 与 `/releases/...` 均为公开只读静态资源；除 `distribution.json` 使用 `Cache-Control: no-store` 外，其余清单支持 `ETag` / `If-None-Match` 条件请求与 `Cache-Control: no-cache`。
- **平台与分组标识**：分端清单 `platform` 为 `android`、`windows-x64`、`macos-arm64`；直连开关组为 `android` 与 `desktop`。

### 端点总览

| 用途 | 方法与路径（`https://api.lumatile.cn`） | 响应与行为说明 |
| --- | --- | --- |
| 全局双独立直连策略 | `GET /public/distribution.json` | `Cache-Control: no-store`。返回 `schemaVersion: 1`、`updatedAt` 与 `groups.android`、`groups.desktop`（各含 `mode: "server" \| "website"`、`websiteUrl`）。 |
| 渠道三端聚合清单 | `GET /public/channels/{channel}/releases.json` | 一次返回该渠道 `android`、`windows-x64`、`macos-arm64` 生效版本、更新说明与各资产明细（含 `filename`、`size`、`sha256`、`hosted`、`directUrl`、`githubUrl`）。 |
| 分端更新清单 | `GET /public/channels/{channel}/releases/{platform}.json` | 返回单平台生效清单，附加顶层 `schemaVersion: 1`、`channel`、`platform`、`commit`；Android 附 `applicationId`、`versionCode`，桌面端附 `buildNumber`、`nativeBuildVersion`。 |
| 安装包直连下载 | `GET /releases/{tag}/{filename}` | `.apk` 受 `android` 开关控制，`.exe` 与 `.dmg` 受 `desktop` 开关控制；开关关闭返回 `503`。Windows 便携版 `.zip` 不托管（`hosted: false`、`directUrl: null`），请求返回 `404`，始终使用 GitHub Release 下载。 |
| 通用热更新配置包 | `GET /public/channels/{channel}/config.json` | 纯声明式配置数据（Data-only JSON），单渠道上限 `256 KiB`，详见下文。 |
| 统一渠道公告 | `GET /public/channels/{channel}/announcement.json` | 始终返回 `200`。有生效公告时返回 `{ "schemaVersion": 1, "active": true, "announcement": { ... } }`；无公告时返回 `{ "schemaVersion": 1, "active": false, "announcement": null }`。 |
| 匿名反馈提交 | `POST /api/v1/feedback` | 请求体上限 `16 KiB`（超限返回 `413`），实施防刷限流；字段与兼容路由一致，`platform` 支持 `"desktop"` \| `"android"` \| `"windows"` \| `"macos"`；成功返回 `201 { "id": "..." }`。 |
| 诊断上传准入 | `POST /api/v1/feedback/diagnostics/prepare` | 用户主动附带诊断时调用，请求最多 `1 KiB`；`200` 返回短期票据或同一提交的成功回执。 |
| 带诊断提交 | `POST /api/v1/feedback/with-diagnostics` | 必须先获票据；未压缩的 UTF-8 JSON 最多 `512 KiB`，其中快照最多 `496 KiB`。成功返回 `201 { "id": "...", "diagnosticsAccepted": true }`。 |
| 新版匿名活跃心跳 | `GET /api/v1/telemetry/beacon` | 查询参数：`client`、`channel`、`v`、`os`、`arch`（仅桌面端）、`id`（匿名 UUID）。返回 `204 No Content`。 |
| 公开探活 | `GET /api/v1/health` | 正常返回 `200 { "status": "ok" }`，异常返回 `503`。 |

### 用户主动附带诊断（v1）

- 纯文字反馈沿用原路径、字段与限流，不含任何诊断参数。两条诊断路径只用主域、无重定向和自动重试。没有用户本次勾选并提交，就不发起诊断联网；旧服务端没有准入路径时不发送大包，也不自动改发文字。
- 快照 `{schemaVersion:1,rangeHours:1|24|72|168,truncated,events}` 使用[客户端白名单](../packages/contracts/src/diagnostics.ts)。上传要求 1–4096 条；本机可以预览空结果但不会上传。导出保存完全相同的快照，不含表单。
- 将 `{feedback,diagnostics}` 冻结为紧凑 UTF-8。申请只传两个独立的小写 UUIDv4（`quotaKey`、`requestId`）及整个正文的 `bodyBytes`、`bodySha256`（SHA-256 小写十六进制）。`quotaKey` 独立于统计 ID，按安装和渠道在本机临时保留 24 小时。
- 收到 `200 {ticket,expiresIn:120}` 后原样发送冻结正文；票据只放 `X-Diagnostics-Ticket` 请求头。收到 `200 {id,diagnosticsAccepted:true}` 表示同次提交已成功，不重发大包。Android 通过主 WebView 的无凭据请求发送，服务端需允许其本地来源并暴露 `Retry-After`。
- `413` 提示缩短范围。`429` 按 `Retry-After` 秒数在本机保存等待期限；上传阶段至少等待一个票据有效期，兼容旧入口在认领票据前限流。申请阶段 `409` 若带正整数 `Retry-After`，仅对当前提交倒计时；无此头时只提示冲突。倒计时结束不自动重发。回执不明时保留表单，由用户以同一请求 ID、同一字节手动重试；修改表单或快照则换 ID。在线保留诊断 30 天，原文字反馈独立。

### 客户端启动请求

首次同意使用须知及后续启动时按需请求，不轮询。按渠道和用途在本机记录请求时间；自动请求失败后至少退避 5 分钟，热配置仍可读取合法旧缓存。Android 重新开启更新或统计开关时也遵守相同限制。

- 仅 Stable 开启匿名统计时发送心跳，收到 `204` 才计入本地自然日的成功次数，每日一次。
- 有效更新检查结果使自动检查暂停 6 小时；手动检查独立限频 30 秒，成功后刷新自动检查时间。Android 强制更新在下次启动重新核验，不缓存 APK 地址。安装时仍实时读取下载策略。
- 有效公告和明确的无公告结果均缓存 1 小时，展示前仍检查有效期和已读状态；无效响应不按无公告处理。热配置继续按 `ttlSeconds` 重验。

### `distribution.json` 示例

```json
{
  "schemaVersion": 1,
  "updatedAt": "2026-12-30T00:00:00Z",
  "groups": {
    "android": {
      "mode": "website",
      "websiteUrl": "https://lumatile.cn/download/#download-android"
    },
    "desktop": {
      "mode": "website",
      "websiteUrl": "https://lumatile.cn/download/#download-windows"
    }
  }
}
```

### `releases.json` 与 `releases/{platform}.json` 要点

- `artifacts` 按资产角色组织：Android 为 `apk`，Windows 为 `installer`（`hosted: true`）与 `portable`（`.zip`，`hosted: false`、`directUrl: null`），macOS 为 `dmg`。
- 每个资产对象包含：`filename`、`size`、`sha256`、`hosted`、`directUrl`、`githubUrl`。
- 客户端先校验自建分端清单，有效结果直接采用。清单不可用时才检查 GitHub 备用源。手动检查失败时可前往 `https://lumatile.cn`。
- Android 在用户下载时查询 `groups.android.mode`。`server` 优先使用 `directUrl`，仅传输或 HTTP 失败可回退至 `githubUrl`。`website` 及策略读取失败时直接使用 `githubUrl`。安装前仍严格校验 APK 的身份、版本号、签名和 SHA-256。

### `config.json` 通用热更新配置包

顶层信封结构：

```json
{
  "schemaVersion": 1,
  "channel": "stable",
  "revision": 12,
  "publishedAt": "2026-12-30T00:00:00Z",
  "ttlSeconds": 21600,
  "modules": {
    "<moduleKey>": {
      "schemaVersion": 1,
      "minClientVersion": "2.1.0",
      "maxClientVersion": null,
      "data": {}
    }
  }
}
```

- `schemaVersion`：顶层信封版本，当前固定为 `1`。
- `revision`：渠道单调递增修订号。
- `ttlSeconds`：建议客户端缓存有效期（范围 `300`–`604800`，默认 `21600` 秒即 6 小时），配合 `ETag` / `If-None-Match` 实现低流量增量更新。
- `modules`：按 `camelCase` `moduleKey` 组织的模块字典，每个模块包含独立的 `schemaVersion`、`minClientVersion`、`maxClientVersion` 与 `data`；严禁包含可执行代码或脚本。

一期内置模块：

1. **`academicCalendar`**（校历、学期、放假与调休补课）
   - `currentTerm`：`{ academicYear, semester }`（`academicYear` 形如 `YYYY-(YYYY+1)`，`semester` 为 `"1"` 或 `"2"`）。
   - `terms`：学期列表，每项含 `academicYear`、`semester`、`startDate`（`YYYY-MM-DD`）、`endDate`（`>= startDate`）、`totalWeeks`（`1`–`30`），`(academicYear, semester)` 唯一。
   - `holidays`：放假列表，每项含 `startDate`、`endDate`、`name`、`suspendClasses`（默认 `true`）。
   - `adjustments`：调休补课列表，每项含 `date`（唯一，不得与 `holidays` 冲突）、`label`、`sourceDate`、`sourceWeek`（正整数）、`actsAsWeekday`（`1` 周一至 `7` 周日）。
2. **`links`**（外部渠道与帮助入口）
   - 包含 `qqGroup`、`baiduPan`、`helpDoc`、`extra`；非空链接均为合法 `https://` URL，不含凭据。

**客户端宽容解析与离线回退准则（强制）**：

1. **忽略未知模块与未知字段**：仅解析当前客户端支持的 `moduleKey` 与已知字段，不得因服务端新增模块或字段报错。
2. **模块级故障隔离**：某个模块的 `schemaVersion` 不支持、当前版本不在 `[minClientVersion, maxClientVersion]` 区间内或载荷校验失败时，仅跳过该模块并回退本地缓存或内置默认值，不影响其他模块。
3. **离线静默与本地优先级**：联网失败、超时或响应非法时完全静默使用本地缓存或内置默认配置，不阻塞启动、不弹窗打扰。优先级固定为：**用户对单份课表的手动设置 > 本地缓存的合法远程模块 > 客户端内置默认值**。

桌面端缓存过期后使用 `If-None-Match` 重验。Android 使用 `fetch` 的 `cache: 'no-cache'` 交由 WebView 自动重验，避免手工发送条件请求头触发 CORS 预检。两端均限制配置包为 `256 KiB`，并按渠道隔离缓存。
