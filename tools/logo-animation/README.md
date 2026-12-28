# LumaTile Logo Reveal

React + TypeScript + Remotion；1080 × 1080，30 FPS，90 帧（3 秒），无音频。

## 目录

动画工程可独立安装依赖、预览和渲染。矢量几何由仓库中的品牌原稿生成。

```text
tools/logo-animation/
├── src/                 # React 组件、生成的矢量几何和时间轴
├── scripts/             # 时间轴检查
├── out/                 # MP4、透明 WebM/MOV
├── package.json         # 预览、检查、渲染命令
└── README.md
```

## 预览与导出

在此目录执行：

```powershell
npm ci
npm run dev
npm run check
npm run render:mp4
npm run render:webm
npm run render:mov
```

Studio 中 `LogoReveal` 使用透明画布，`LogoRevealWhite` 使用白底。两者共用同一动画，仅背景不同。Studio 的棋盘格是透明预览工具，不会被渲染进透明文件。

输出相对于本工程目录：

- `out/logo-reveal.mp4`：H.264 白底预览。普通 H.264 MP4 不保留 Alpha。
- `out/logo-reveal-transparent.webm`：VP9 + Alpha，适合支持透明 WebM 的浏览器。
- `out/logo-reveal-transparent.mov`：ProRes 4444 + Alpha，适合剪辑、合成，文件较大。

透明导出设置参考 [Remotion 官方说明](https://www.remotion.dev/docs/transparent-videos)。透明素材的播放支持取决于目标播放器；本工程没有接入 App 启动页或验证真机播放。

## 时间轴

`src/animation.ts` 的 `timeline` 集中定义帧区间。结束帧表示该段已完全完成；最终帧为 89。

| 帧区间 | 秒区间 | 动作 |
|---|---|---|
| 0 → 10 | 0.000 → 0.333 | 右上浅蓝块淡入，0.85 → 1 缩放 |
| 10 → 20 | 0.333 → 0.667 | 左上蓝块以同样方式出现 |
| 20 → 30 | 0.667 → 1.000 | 左下浅蓝块以同样方式出现 |
| 30 → 36 | 1.000 → 1.200 | 第四个蓝格出现，与右上格同列、左下格同行，组成等大的 2 × 2 网格 |
| 36 → 38 | 1.200 → 1.267 | 完整蓝色方格短暂停留 |
| 38 → 44 | 1.267 → 1.467 | 保持蓝色和列位置，调整为最终黄格的 172 × 136 尺寸 |
| 44 → 52 | 1.467 → 1.733 | 色块向右滑动，黄层从左向右覆盖蓝层 |
| 52 → 58 | 1.733 → 1.933 | 第一条短线从左侧 10 个原图单位处滑入、淡入 |
| 58 → 64 | 1.933 → 2.133 | 第二条短线滑入、淡入 |
| 64 → 70 | 2.133 → 2.333 | 第三条短线滑入、淡入 |
| 70 → 75 | 2.333 → 2.500 | 底部横条从左向右展开、淡入 |
| 75 → 90 | 2.500 → 3.000 | 完整矢量标志静止保持 0.5 秒 |

缩放使用无过冲的 `spring`；淡入及滑动使用 `interpolate` + `Easing.bezier`。结束帧强制精确归位，静止段没有微动。

## 图形与修改位置

`src/LogoReveal.tsx` 提供 `TopRightBlock`、`TopLeftBlock`、`BottomLeftBlock`、`BottomRightBlock`、`CenterLines`、`BottomBar` 六个独立组件。三个短线节点也分别独立声明。

动画色彩和几何由 [SVG 原稿](../../assets/logo.svg) 生成到 `src/logoGeometry.ts`，以 512 × 512 坐标映射到 1080 × 1080 导出画布。变色使用独立蓝黄图层和蒙版。定格使用同一组矢量元素，通过合成属性选择透明或白色背景。

更新原稿后，在仓库根目录执行以下命令生成动画几何与各端的静态品牌素材：

```shell
uv run --locked python -m playwright install chromium
uv run --locked --with pillow python scripts/generate-branding.py
```

`npm run check` 检查 TypeScript、ESLint、缩放边界、滑动端点和最终保持状态。README GIF 的生成入口见[展示素材说明](../../docs/readme/README.md)。
