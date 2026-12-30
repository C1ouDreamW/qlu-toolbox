# LumaTile 验证命令与排雷矩阵

按修改路径选择对应检查命令（默认均在仓库根目录执行；与 CI 保持一致）。优先使用 `node .agents/skills/lumatile-dev/scripts/check-impact.mjs` 自动推导本次改动所需命令。

## 一、按受影响模块查验证命令

| 受影响路径 | 推荐验证命令 | 注意事项 |
| --- | --- | --- |
| `apps/desktop/src/` | `npm run typecheck`、`npm run build` | 改到 Tauri 桥接时加跑 `npm run test:desktop` |
| `apps/desktop/src-tauri/` | `npm run test:desktop` | 修改原生 IPC 时同步检查前端桥接和 `capabilities/main.json` |
| `tests/test_android_schedule_capture.py`、`tests/test_mobile_update_dialog_ui.py` | `uv run --locked --group tooling python -B -m unittest discover -s tests -v` | 可选浏览器回归，更新弹窗用例需要启用更新检查的移动端构建 |
| `apps/mobile/src/`、`apps/mobile/webview-scripts/` | `npm run test:mobile`、`npm run mobile:build` | `mobile:build` 已含类型检查与 webview 脚本构建，且会触发 Debug 版本注入，提交前核对 diff |
| `apps/mobile/android/` | 先 `npm run mobile:build && npm run mobile:sync`（若改过 Web/共享包），再在 `apps/mobile/android/` 执行 `./gradlew lintDebug testDebugUnitTest assembleDebug` | Windows 使用 `./gradlew.bat`；签名冲突只处理 Debug 应用，绝不卸载 Stable |
| `packages/academic-core/` | `npm test --workspace @lumatile/academic-core` | 核对桌面和 Android 语义，按影响检查 `npm run typecheck` 与 `npm run test:mobile` |
| `packages/schedule-ui/` | `npm test --workspace @lumatile/schedule-ui` | 同步检查桌面与移动消费方的类型检查 |
| `packages/update-notes/` | `npm test --workspace @lumatile/update-notes` | 同步检查更新弹窗相关测试 |
| `packages/contracts/`、`packages/school-web/` | 受影响消费方的类型检查、桌面和 Android 验证 | 共享包保持平台无关 |
| `config/release-*.json`、`packages/release-contract/`、`scripts/*release*` 等 | `npm run test:release` | 涉及 `.github/scripts/` 加跑 `node --test .github/scripts/affected-ci.test.mjs` |
| `pyproject.toml` / `uv.lock` | `uv lock --check` | 同步确认 lock 文件未漂移 |
| 仅 `*.md` 纯文档改动 | 检查 `git diff`、相对路径链接与命令准确性 | 无需运行构建或测试套件 |

## 二、常见提交前排雷清单

1. **版本注入污染**：桌面端只生成 Git 忽略的 Tauri 配置与元数据。`npm run mobile:build` 会更新 `apps/mobile/package.json` 和 `package-lock.json` 的版本字段。提交前检查 diff，只剔除本次注入，保留用户原有或真实依赖改动。
2. **忽略文件与敏感物**：确保 `.changes/`、`build-info.json`、`.env`、keystore、安装包、真实成绩与未脱敏日志未进入暂存区。
3. **无全仓 Lint**：根仓库没有统一的 `npm run lint` 或全仓 Prettier，不要虚构命令或顺手格式化无关代码。
