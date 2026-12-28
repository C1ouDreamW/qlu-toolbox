# LumaTile 多端联动与红线速查

本表用于规划阶段快速扫描多端波及面，以及实施阶段识别高危改动。

## 一、多端联动对照表

| 改动位置 | 必须顺手核对的关联端 / 文件 | 常见遗漏点 |
| --- | --- | --- |
| `packages/academic-core/` | `apps/desktop/python/lumatile/modules/`（`gpa_calculator`、`credit_report`、`schedule_io`、`schedule_import`）及 `tests/` 合成样本 | 桌面端仍保留 Python 对应规则；变更学年、学期、导出字段、GPA 或学分逻辑时需明确双端是否同步（但不顺带迁移整套实现） |
| `packages/school-web/` | 桌面端 `apps/desktop/python/lumatile/modules/schedule_import/` 与移动端 `apps/mobile/webview-scripts/` | 教务 DOM 规则变更影响两端采集与解析，需同时看两端调用方与测试 |
| `packages/contracts/`、`packages/schedule-ui/`、`packages/update-notes/` | `apps/desktop/src/` 与 `apps/mobile/src/` | 共享包禁止引入 Electron、Capacitor 或平台特定 UI 依赖；改完需同时检查桌面与移动类型检查/测试 |
| `apps/desktop/electron/`（`main.ts` / `preload.cts` / `bridge.ts`） | `apps/desktop/src/types.ts`、`apps/desktop/src/store.ts`、`apps/desktop/python/lumatile/bridge.py` | 增改 IPC 方法或事件必须同步整条调用链；修改 Electron TS 后需重新 `npm run build:electron` |
| `apps/desktop/python/` | `tests/test_*.py`、`apps/desktop/electron/bridge.ts` | `stdout` 仅用于逐行 JSON 协议，诊断日志只能写 `stderr`；文件路径复用 `AppPaths` |
| `apps/mobile/src/`、`apps/mobile/webview-scripts/` | `apps/mobile/android/`（原生插件与同步资源） | 测原生 APK 或 Android 单测前必须先执行 `npm run mobile:build` 再 `npm run mobile:sync` |
| `backend/portal/`、`backend/openapi.yaml` | `frontend/console/src/api/`（`npm run generate:api` 自动生成 `schema.d.ts`） | 改后端接口必须同步 `backend/openapi.yaml` 并验证 Console 构建与测试；改模型必须补齐迁移并用 `makemigrations --check --dry-run` 校验 |
| `frontend/website/` | `deploy/server/deploy-web.sh`、`frontend/website/tests/downloads.test.mjs` | 官网直接部署 `public/`，下载入口受渠道配置与自建源逻辑影响 |
| `packages/release-contract/`、`config/release-*.json`、`scripts/*release*` | `apps/desktop/electron/updates.ts`、`apps/mobile/src/update/`、`tests/*.test.mjs` | 涉及三端版本身份、更新清单和渠道隔离，日常开发严禁擅自改版本号或打开发布开关 |

## 二、高危区清单（命中任一项即标记 `高危复核：是`）

实施阶段完成改动后、提交前，若命中以下任一类别，须在会话内部调用一次只读 `research` 子代理复核 `git diff`：

1. **安全隔离与鉴权边界**
   - Electron 进程隔离与特权入口：`apps/desktop/electron/{main.ts,preload.cts,bridge.ts}`（保持 `contextIsolation: true`、`nodeIntegration: false`、`sandbox: true`）
   - Android 受限教务 WebView 与原生安全/插件：`apps/mobile/android/**/*Security*.kt`、`*Activity*.kt`、`*Plugin*.kt`、`AndroidManifest.xml`（教务页绝不能进入带 Capacitor 权限的主 WebView）
   - 服务端认证、会话、CORS/CSRF 与权限：`backend/portal/{auth_api,console_api,middleware}.py`、`backend/config/settings.py`
2. **持久化存储与数据迁移**
   - 桌面本地数据与原子写入：`apps/desktop/python/lumatile/core/{paths,schedules,settings}.py`
   - Android Room 数据库与仓库：`apps/mobile/android/**/*Database*.kt`、`*Repository*.kt`
   - Django 模型与迁移：`backend/portal/models.py`、`backend/portal/migrations/`
3. **发布、更新与签名链路**
   - `config/release-*.json`、`packages/release-contract/`、`updates/`、`scripts/*release*`、`scripts/*signing*`、`scripts/*manifest*`、`.github/workflows/release-*.yml`
   - 客户端更新校验：`apps/desktop/electron/updates.ts`、`apps/mobile/src/update/`、`apps/mobile/android/**/AppUpdatePlugin.kt`
