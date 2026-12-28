---
name: lumatile-release
description: >-
  一格有光（LumaTile）三端统一发版、版本号与渠道配置更新、发布预演及发版故障排查 SOP。
  仅在用户明确要求准备发布 Alpha/Stable 版本、修改发布开关、更新三端 changelog、创建发布标签或排查发布工作流时激活。
---

# LumaTile 三端统一发布与渠道维护 SOP

本技能收敛 [docs/releasing.md](../../../docs/releasing.md) 与 [config/README.md](../../../config/README.md) 的关键操作流程与红线，确保三端（Windows x64、macOS arm64、Android）共用版本号发布时不遗漏配置、不破坏签名与渠道隔离。

## 一、硬性红线（操作前必读）

1. **必须获得用户明确授权**：日常开发任务严禁修改版本号、更新日志、发布开关、线上清单或创建推送标签。
2. **唯一版本入口**：人工只改 [config/release-versions.json](../../../config/release-versions.json)；严禁手改 `package.json`、`package-lock.json`、`apps/mobile/package.json`、`apps/desktop/python/lumatile/__init__.py` 中的生成版本号。
3. **不可变发布与渠道隔离**：
   - 已公开的版本、GitHub Release 资产和标签**绝不覆盖替换**；修复问题必须递增版本号和原生构建号发新版。
   - 严禁将 Alpha APK 改名充当 Stable；Alpha 与 Stable 各自保持独立证书指纹与更新清单。
   - PR 和普通本地构建不接收 Alpha/Stable 长期签名密钥；不要打印环境变量或读取签名 Secret 排查问题。

## 二、准备新版本（Alpha / Stable）标准步骤

### Step 1：只读核对现状
检查当前分支、最近标签、版本配置与渠道开关：
```bash
git status -s
git tag --sort=-v:refname | head -n 10
```
同时读取：
- `config/release-versions.json`
- `config/release-migration.json`
- `changelogs/windows.md`、`changelogs/macos.md`、`changelogs/android.md`

### Step 2：更新版本与三端原生构建号
在 `config/release-versions.json` 中更新目标渠道（`alpha` 或 `stable`）：
- **共用 `version`**：Stable 使用 `major.minor.patch`；Alpha 使用 `major.minor.patch-alpha.N`（N 从 1 递增）。
- **三端原生构建号严格递增**：
  - `windows.buildNumber`（整数递增）
  - `macos.buildNumber`（整数递增）
  - `android.versionCode`（整数递增，必须高于此前同渠道已发布的 `versionCode`）

### Step 3：同步三份平台更新日志
分别更新 `changelogs/windows.md`、`changelogs/macos.md`、`changelogs/android.md`：
- 添加与目标 `version` 完全一致的非空条目：`## [<version>] - YYYY-MM-DD`。
- `scripts/prepare-release.mjs` 在带 `--tag` 校验时会提取三份日志，缺失或为空会导致发布失败。

### Step 4：核对发布开关与签名指纹
检查 `config/release-migration.json`：
- 确认目标渠道开关（`alphaPublishingEnabled` 或 `stablePublishingEnabled`）已按用户意图开启或关闭。
- 确认 `androidAlphaSigningSha256` 与 `androidSigningSha256` 均为公开 SHA-256 且彼此不同，未做任何无关改动。

### Step 5：本地只读预演与脚本校验
在仓库根目录运行：
```bash
npm run test:release
npm run release:prepare -- --platform windows --channel <alpha|stable> --check
npm run release:prepare -- --platform macos --channel <alpha|stable> --check
npm run release:prepare -- --platform android --channel <alpha|stable> --check
```
- `--check` 为只读校验，不会改写版本载体。
- 若另需验证标签提取逻辑，须确保改动已合入 `main` 且工作区干净后再操作。

### Step 6：提交、合入 `main` 与打标签（需用户确认）
1. 将本次发布准备改动原子化提交（例如 `chore(release): 准备三端 vX.Y.Z-alpha.N 测试版`），合并进 `main`。
2. 明确提醒用户：**发布工作流只信任已进入 `main` 的不可变提交**，未合入或未提交的修改不能触发发布。
3. 获用户明确同意后，在 `main` 目标提交上创建并推送共用标签：
   - Stable：`vX.Y.Z`
   - Alpha：`vX.Y.Z-alpha.N`

## 三、发布后核验与故障排障

1. **三端产物与清单核验**：
   - `Release LumaTile` 分别构建 Windows、macOS、Android 并独立签名 Android APK；三端齐全校验通过后公开同一条 GitHub Release（Stable 为 Latest，Alpha 为 prerelease）。
   - 自动推广签名 APK 到对应渠道自建源，并生成 `updates/android.json` 备用清单更新 PR。
2. **部署环节失败**：
   - 优先在**原 GitHub Actions 工作流**重试部署任务，不要删标签或重打同名标签；上传中断仅在摘要完全一致时补齐。
3. **线上发布发现问题**：
   - 立即先停推广（通过维护者控制台关闭 APK 分发或撤回公告），保留本次 workflow run、commit SHA 与 `SHA256SUMS`。
   - 用更高版本号与构建号走完整发布流程修复，不把回退伪装成正常升级。
4. **排查自建源或服务器状态**：
   - 涉及登录腾讯云主机核对 `/srv/data/lumatile/updates/` 或 Nginx 分发路由时，配合加载 `tencent-server-ops` 技能与 [deploy/server/README.md](../../../deploy/server/README.md)。
