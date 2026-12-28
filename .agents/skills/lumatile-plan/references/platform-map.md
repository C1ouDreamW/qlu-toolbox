# LumaTile 多端联动与红线速查

本表用于规划阶段快速扫描多端波及面，以及实施阶段识别高危改动。

## 一、多端联动对照表

| 改动位置 | 必须顺手核对的关联端 / 文件 | 常见遗漏点 |
| --- | --- | --- |
| `packages/academic-core/` | `apps/desktop/src/`、`apps/mobile/src/` 及共享合成样本 | 学年、学期、导出字段、GPA 或学分规则变更需核对双端语义 |
| `packages/school-web/` | 桌面 `school_window.rs`、Android 教务 Activity 与 `apps/mobile/scripts/build-webview-assets.mjs` | 确认两端采集和解析兼容 |
| `packages/contracts/`、`packages/schedule-ui/`、`packages/update-notes/` | `apps/desktop/src/` 与 `apps/mobile/src/` | 共享包保持平台无关，并验证双端类型与行为 |
| `apps/desktop/src-tauri/` | `apps/desktop/src/{bridge.ts,types.ts,store.ts}`、`capabilities/main.json` | 核对 IPC 契约、最小权限和 `AppPaths` |
| `apps/mobile/src/`、`apps/mobile/webview-scripts/` | `apps/mobile/android/`（原生插件与同步资源） | 测原生 APK 或 Android 单测前必须先执行 `npm run mobile:build` 再 `npm run mobile:sync` |
| `backend/portal/`、`backend/openapi.yaml` | `frontend/console/src/api/`（`npm run generate:api` 自动生成 `schema.d.ts`） | 改后端接口必须同步 `backend/openapi.yaml` 并验证 Console 构建与测试；改模型必须补齐迁移并用 `makemigrations --check --dry-run` 校验 |
| `frontend/website/` | `deploy/server/deploy-web.sh`、`frontend/website/tests/downloads.test.mjs` | 官网直接部署 `public/`，下载入口受渠道配置与自建源逻辑影响 |
| `packages/release-contract/`、`config/release-*.json`、`scripts/*release*` | `apps/desktop/src-tauri/src/network.rs`、`apps/mobile/src/update/`、`tests/*.test.mjs` | 涉及三端版本身份、更新清单和渠道隔离，日常开发严禁擅自改版本号或打开发布开关 |

## 二、高危区清单（命中任一项即标记 `高危复核：是`）

实施阶段完成改动后、提交前，若命中以下任一类别，须在会话内部调用一次只读 `research` 子代理复核 `git diff`：

1. **安全隔离与鉴权边界**
   - 桌面 Tauri 主窗口 capability、独立教务窗口与原生消息校验：`apps/desktop/src-tauri/`
   - Android 受限教务 WebView 与原生安全/插件：`apps/mobile/android/**/*Security*.kt`、`*Activity*.kt`、`*Plugin*.kt`、`AndroidManifest.xml`（教务页绝不能进入带 Capacitor 权限的主 WebView）
   - 服务端认证、会话、CORS/CSRF 与权限：`backend/portal/{auth_api,console_api,middleware}.py`、`backend/config/settings.py`
2. **持久化存储与数据迁移**
   - 桌面本地路径与原子写入：`apps/desktop/src-tauri/src/{identity,storage,workbook}.rs`
   - Android Room 数据库与仓库：`apps/mobile/android/**/*Database*.kt`、`*Repository*.kt`
   - Django 模型与迁移：`backend/portal/models.py`、`backend/portal/migrations/`
3. **发布、更新与签名链路**
   - `config/release-*.json`、`packages/release-contract/`、`updates/`、`scripts/*release*`、`scripts/*signing*`、`scripts/*manifest*`、`.github/workflows/release-*.yml`
   - 客户端更新校验：`apps/desktop/src-tauri/src/network.rs`、`apps/mobile/src/update/`、`apps/mobile/android/**/AppUpdatePlugin.kt`
