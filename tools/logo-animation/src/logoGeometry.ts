// 由 scripts/generate-branding.py 根据 assets/logo.svg 生成。
export const shapes = {
  topLeft: {
    bounds: [36, 72, 164, 178],
    radius: 26,
    color: "#0671ed",
  },
  topRight: {
    bounds: [212, 72, 164, 178],
    radius: 26,
    color: "#3fa3fa",
  },
  bottomLeft: {
    bounds: [36, 262, 164, 178],
    radius: 26,
    color: "#74bdfe",
  },
  bottomRight: {
    bounds: [304, 262, 172, 136],
    radius: 26,
    color: "#fbc12d",
  },
  lineTop: {
    bounds: [228, 283, 62, 18],
    radius: 9,
    color: "#0671ed",
  },
  lineMiddle: {
    bounds: [214, 321, 76, 18],
    radius: 9,
    color: "#0671ed",
  },
  lineBottom: {
    bounds: [228, 359, 62, 18],
    radius: 9,
    color: "#0671ed",
  },
  bottomBar: {
    bounds: [212, 410, 164, 30],
    path: "M222 410H366A10 10 0 0 1 376 420A20 20 0 0 1 356 440H232A20 20 0 0 1 212 420A10 10 0 0 1 222 410Z",
    color: "#0671ed",
  },
} as const;
export type ShapeName = keyof typeof shapes;
