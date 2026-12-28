# LumaTile 验证命令与排雷矩阵

按修改路径选择对应检查命令（默认均在仓库根目录执行；与 CI 保持一致）。优先使用 `node .agents/skills/lumatile-dev/scripts/check-impact.mjs` 自动推导本次改动所需命令。

## 一、按受影响模块查验证命令

| 受影响路径 | 推荐验证命令 | 注意事项 |
| --- | --- | --- |
| `apps/desktop/src/` | `npm run typecheck`、`npm run build` | 改到调用 Electron IPC 时加跑 `npm run test:desktop` |
| `apps/desktop/electron/` | `npm run typecheck`、`npm run test:desktop` | `test:desktop` 已包含 `npm run build:electron`；运行开发态前需重编并重启 Electron |
| `apps/desktop/python/`、`tests/test_*.py` | `uv run --locked --directory apps/desktop/python python -B -m unittest discover -s ../../../tests -v` | 可用 `-p 'test_<module>.py'` 缩小范围；`stdout` 严禁混入普通日志 |
| `apps/mobile/src/`、`apps/mobile/webview-scripts/` | `npm run test:mobile`、`npm run mobile:build` | `mobile:build` 已含类型检查与 webview 脚本构建，且会触发 Debug 版本注入，提交前核对 diff |
| `apps/mobile/android/` | 先 `npm run mobile:build && npm run mobile:sync`（若改过 Web/共享包），再在 `apps/mobile/android/` 执行 `./gradlew lintDebug testDebugUnitTest assembleDebug` | Windows 使用 `./gradlew.bat`；签名冲突只处理 Debug 应用，绝不卸载 Stable |
| `packages/academic-core/` | `npm test --workspace @lumatile/academic-core` | 同时检查 `apps/desktop/python/lumatile/modules/` 对应规则是否需同步，并视需要跑 `npm run typecheck` 与 `npm run test:mobile` |
| `packages/schedule-ui/` | `npm test --workspace @lumatile/schedule-ui` | 同步检查桌面与移动消费方的类型检查 |
| `packages/update-notes/` | `npm test --workspace @lumatile/update-notes` | 同步检查更新弹窗相关测试 |
| `packages/contracts/`、`packages/school-web/` | 受影响消费方的类型检查、单测与 `tests/test_schedule_*.py` | 共享包不引入 Electron、Capacitor 或 UI 依赖 |
| `backend/` | `LUMATILE_SECRET_KEY=local-tests uv run --python 3.12 --directory backend --locked python manage.py test portal`<br>`LUMATILE_SECRET_KEY=local-tests uv run --python 3.12 --directory backend --locked python manage.py makemigrations --check --dry-run`<br>`uv run --python 3.12 --directory backend --locked python -m unittest test_jobs`<br>`uv run --python 3.12 --directory backend --locked python -B -m unittest discover -s tests -v` | 改了 `backend/openapi.yaml` 必须同步验证 Console |
| `frontend/console/`、`backend/openapi.yaml` | `npm run build --workspace @lumatile/console`、`npm test --workspace @lumatile/console` | `build` 内含 `pretypecheck -> generate:api`；交互/路由大改按需跑 `npm run test:e2e --workspace @lumatile/console` |
| `frontend/website/` | `node --test frontend/website/tests/downloads.test.mjs` | 涉及部署脚本时加跑 `bash -n deploy/server/deploy-web.sh` |
| `deploy/server/` | 对应脚本 `bash -n deploy/server/<script>.sh`；完整 Compose 校验见 `bash deploy/server/check-compose.sh`（需 Linux Docker Compose 环境） | 涉及 Nginx/Compose 变更时核对 `deploy/server/README.md` |
| `config/release-*.json`、`packages/release-contract/`、`scripts/*release*` 等 | `npm run test:release` | 涉及 `.github/scripts/` 加跑 `node --test .github/scripts/affected-ci.test.mjs` |
| `pyproject.toml` / `uv.lock` 或 `backend/pyproject.toml` / `backend/uv.lock` | `uv lock --check`（后端需加 `--directory backend`） | 同步确认对应 lock 文件未漂移 |
| 仅 `*.md` 纯文档改动 | 检查 `git diff`、相对路径链接与命令准确性 | 无需运行构建或测试套件 |

## 二、常见提交前排雷清单

1. **版本注入污染**：`npm run dev`、`npm run mobile:build`、`npm run dist:*` 会调用 `scripts/prepare-release.mjs` 修改：
   - `package.json`
   - `package-lock.json`
   - `apps/mobile/package.json`
   - `apps/desktop/python/lumatile/__init__.py`
   提交前务必 `git diff` 核对这些文件，只剔除本次注入产生的 Debug 版本号或打包元数据改动，保留用户原有或真实依赖改动。
2. **忽略文件与敏感物**：确保 `.changes/`、`build-info.json`、`frontend/console/src/api/schema.d.ts`、`.env`、keystore、安装包、真实成绩与未脱敏日志未进入暂存区。
3. **无全仓 Lint**：根仓库没有统一的 `npm run lint` 或全仓 Prettier，不要虚构命令或顺手格式化无关代码。
