---
name: lumatile-dev
description: >-
  一格有光（LumaTile）研发实施、受影响面精准验证与原子化提交工作流。
  在新会话依据 .changes/<YYYY-MM-DD>-<slug>.md 施工，或在多端改动完成后执行影响面检查、
  版本注入脏改动排雷、高危 diff 复核与提交收口时激活。
---

# LumaTile 研发实施与自检收口工作流

本技能用于**会话 2（实施与收口阶段）**，也可用于非平凡直通车改动完成后的精准验证与排雷。目标是在单会话内干净地完成编码、精准验证与原子提交，无需额外手开 QA 会话。

## 一、启动检查与按单施工

1. **确认交接方案单**：
   - 若用户指定了 `.changes/<YYYY-MM-DD>-<slug>.md`，先完整读取并确认其状态为 `已确认`；若文档缺失或仍标为 `讨论中`，先向用户确认再写代码。
   - 若用户只说“按刚才的方案开始施工”而未给路径，先列出 `.changes/` 下最新文件并向用户确认目标，防止拿错旧方案。
2. **严守范围与按项打勾**：
   - 严格按方案单的 Non-Goals 与实施清单顺序推进，每完成一项即勾选 `[x]`。
   - 复用现有组件、服务与状态组织，不做无关重构、顺手格式化或未经要求的依赖引入。
3. **偏差刹车（强制）**：
   - 若施工中发现方案存在漏洞、遗漏了另一端同步、必须新增数据库迁移/改变接口契约或引入新依赖，**立刻暂停并向用户汇报原因与可选方案**；获批并同步更新方案单后再继续，严禁擅自偷改设计。

## 二、精准验证与多端排雷

代码改完后，按以下顺序完成自检（无需盲目跑全仓慢套件，也不要漏跑关联端）：

1. **运行本地影响面自检脚本**：
   ```bash
   node .agents/skills/lumatile-dev/scripts/check-impact.mjs
   ```
   - 如本次任务已包含若干本地提交，可传入 `--base <基准提交或分支>`（例如 `--base main` 或 `--base HEAD~2`）覆盖整批改动。
   - 完整命令对照也可随时查阅 [验证命令与排雷矩阵](./references/check-matrix.md)。
2. **执行脚本列出的受影响验证命令**：
   - 新增或修复的非平凡行为缺少测试覆盖时，就近补小型回归测试（客户端 Python 放 `tests/`，移动和共享包放源码同级 `*.test.ts`，服务端放 `backend/portal/` 或 `backend/tests/`）。
   - 相关检查全部通过且无新风险，不重复运行或扩大到无关平台构建。
3. **提交前 5 项必排雷**：
   - **版本注入脏 diff 检查**：若因执行 `npm run dev` / `mobile:build` 等触发了 `scripts/prepare-release.mjs`，仔细检查 `package.json`、`package-lock.json`、`apps/mobile/package.json`、`apps/desktop/python/lumatile/__init__.py` 的 diff——只清理本次注入产生的无关改动，**严禁使用 `git reset --hard` 或覆盖真实依赖修改**。
   - **Android 资源同步顺序**：修改了 `apps/mobile/src/`、`apps/mobile/webview-scripts/` 或相关 `packages/*` 且要跑 Android Gradle 验证时，必须先 `npm run mobile:build` 再 `npm run mobile:sync`，然后才跑 `./gradlew`。
   - **契约与类型同步**：修改 `backend/openapi.yaml` 后必须运行 `npm run build --workspace @lumatile/console`（会自动触发 `generate:api` 并做类型检查）。
   - **协议与安全净空**：确认 Python Worker 未往 `stdout` 打印普通日志（诊断只写 `stderr`）；确认无账号、密码、Cookie、真实成绩、`build-info.json`、数据库、签名材料或未脱敏日志进入待提交改动。
   - **最小必要文档同步**：仅当改了接口契约（`backend/openapi.yaml`）或实际目录/命令/运维发布流程（`AGENTS.md`、`deploy/server/README.md`、`docs/releasing.md`、`config/README.md`）时顺手更新；不额外创建总结报告或验收清单文档。

## 三、高危改动轻量复核（替代手动第 3 会话）

若方案单标记 `高危复核：是`，或 `check-impact.mjs` 输出了**高危区提示**（命中安全隔离/鉴权、本地存储/DB 迁移、或发布/更新/签名链路）：

- 在最终提交前，在当前会话内调用一次只读 `research` 子代理，将方案单路径和当前 `git diff` 范围交给它，要求从“第二双眼睛”视角只读检查：
  1. 是否遗漏方案单目标、验收边界或另一端同步；
  2. 是否破坏安全隔离、原子写入/事务兼容、或误触发布/版本红线；
  3. 是否存在未覆盖的明显边界用例或脏文件。
- 收到复核意见后，修复实质问题并复跑受影响测试，再进入提交。

## 四、原子化提交与简洁汇报

1. 按根目录 `AGENTS.md` 的 Conventional Commits 规范执行原子化提交（一个提交对应一个清晰逻辑面；确认 `.changes/` 未被暂存）。
2. 完成汇报保持简洁，明确列出三件事：
   - 本次修改的核心内容与提交记录；
   - 实际执行且通过的验证命令；
   - 尚未完成的跨平台或真机验证项（如 Windows x64 打包、校园网真机登录、真机覆盖安装等）。
