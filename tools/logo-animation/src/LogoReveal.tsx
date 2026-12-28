import {
  AbsoluteFill,
  interpolate,
  useCurrentFrame,
  useVideoConfig,
} from "remotion";
import { blockState, progress, slideProgress, timeline } from "./animation";
import { shapes, type ShapeName } from "./logoGeometry";

const Shape = ({ name }: { name: ShapeName }) => {
  const shape = shapes[name];
  if ("path" in shape) return <path d={shape.path} fill={shape.color} />;
  const [x, y, width, height] = shape.bounds;
  return (
    <rect x={x} y={y} width={width} height={height} rx={shape.radius} fill={shape.color} />
  );
};

const Block = ({ name }: { name: "topRight" | "topLeft" | "bottomLeft" }) => {
  const frame = useCurrentFrame();
  const { fps } = useVideoConfig();
  const { opacity, scale } = blockState(frame, fps, timeline[name]);
  const [x, y, width, height] = shapes[name].bounds;
  return (
    <g
      opacity={opacity}
      style={{
        scale,
        transformOrigin: `${x + width / 2}px ${y + height / 2}px`,
        transformBox: "view-box",
      }}
    >
      <Shape name={name} />
    </g>
  );
};

export const TopRightBlock = () => <Block name="topRight" />;
export const TopLeftBlock = () => <Block name="topLeft" />;
export const BottomLeftBlock = () => <Block name="bottomLeft" />;

export const BottomRightBlock = () => {
  const frame = useCurrentFrame();
  const { fps } = useVideoConfig();
  const { opacity, scale } = blockState(frame, fps, timeline.bottomRight);
  const [x, y, width, height] = shapes.bottomRight.bounds;
  const [startX] = shapes.topRight.bounds;
  const [, startY, startWidth, startHeight] = shapes.bottomLeft.bounds;
  const shrink = progress(frame, timeline.shrink);
  const slide = slideProgress(frame);
  const rect = {
    x,
    y,
    width: interpolate(shrink, [0, 1], [startWidth, width]),
    height: interpolate(shrink, [0, 1], [startHeight, height]),
    rx: shapes.bottomRight.radius,
  };
  return (
    <g
      style={{
        translate: `${interpolate(slide, [0, 1], [startX - x, 0])}px ${interpolate(shrink, [0, 1], [startY - y, 0])}px`,
      }}
    >
      <g
        opacity={opacity}
        style={{
          scale,
          transformOrigin: `${x}px ${y}px`,
          transformBox: "view-box",
        }}
      >
        {slide < 1 && <rect {...rect} fill={shapes.topLeft.color} />}
        {slide > 0 && (
          <g mask={slide < 1 ? "url(#yellowReveal)" : undefined}>
            <rect {...rect} fill={shapes.bottomRight.color} />
          </g>
        )}
      </g>
    </g>
  );
};

const Line = ({ name }: { name: "lineTop" | "lineMiddle" | "lineBottom" }) => {
  const frame = useCurrentFrame();
  return (
    <g
      opacity={progress(frame, timeline[name])}
      style={{
        translate: `${interpolate(progress(frame, timeline[name]), [0, 1], [-10, 0])}px 0`,
      }}
    >
      <Shape name={name} />
    </g>
  );
};

export const CenterLines = () => (
  <>
    <Line name="lineTop" />
    <Line name="lineMiddle" />
    <Line name="lineBottom" />
  </>
);

export const BottomBar = () => {
  const frame = useCurrentFrame();
  const reveal = progress(frame, timeline.bottomBar);
  return (
    <g opacity={reveal} clipPath={reveal < 1 ? "url(#barReveal)" : undefined}>
      <Shape name="bottomBar" />
    </g>
  );
};

const Reveals = () => {
  const frame = useCurrentFrame();
  const [yellowX, , yellowWidth] = shapes.bottomRight.bounds;
  const [barX, barY, barWidth, barHeight] = shapes.bottomBar.bounds;
  const wipeEdge = interpolate(
    slideProgress(frame),
    [0, 1],
    [yellowX - 16, yellowX + yellowWidth + 16],
  );
  return (
    <defs>
      <linearGradient
        id="yellowWipe"
        gradientUnits="userSpaceOnUse"
        x1={wipeEdge - 8}
        x2={wipeEdge + 8}
        y1="0"
        y2="0"
      >
        <stop offset="0%" stopColor="white" />
        <stop offset="100%" stopColor="black" />
      </linearGradient>
      <mask
        id="yellowReveal"
        maskUnits="userSpaceOnUse"
        x="0"
        y="0"
        width="512"
        height="512"
      >
        <rect width="512" height="512" fill="url(#yellowWipe)" />
      </mask>
      <clipPath id="barReveal" clipPathUnits="userSpaceOnUse">
        <rect
          x={barX}
          y={barY}
          width={barWidth * progress(frame, timeline.bottomBar)}
          height={barHeight}
        />
      </clipPath>
    </defs>
  );
};

export type LogoRevealProps = { background: "transparent" | "white" };

export const LogoReveal = ({ background }: LogoRevealProps) => {
  const { width, height } = useVideoConfig();
  return (
    <AbsoluteFill
      style={{ backgroundColor: background === "white" ? "#fff" : undefined }}
    >
      <svg
        width={width}
        height={height}
        viewBox="0 0 512 512"
        aria-label="LumaTile Logo"
      >
        <Reveals />
        <TopRightBlock />
        <TopLeftBlock />
        <BottomLeftBlock />
        <BottomRightBlock />
        <CenterLines />
        <BottomBar />
      </svg>
    </AbsoluteFill>
  );
};
