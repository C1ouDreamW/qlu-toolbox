import assert from "node:assert/strict";
import {
  blockState,
  progress,
  slideProgress,
  timeline,
} from "../src/animation.ts";

for (const name of [
  "topRight",
  "topLeft",
  "bottomLeft",
  "bottomRight",
] as const) {
  const range = timeline[name];
  assert.deepEqual(blockState(range[0], 30, range), {
    opacity: 0,
    scale: 0.85,
  });
  assert.deepEqual(blockState(range[1], 30, range), { opacity: 1, scale: 1 });
  let last = 0.85;
  for (let frame = range[0]; frame <= range[1]; frame++) {
    const state = blockState(frame, 30, range);
    assert(
      state.scale >= last && state.scale <= 1,
      `${name}: scale must settle without overshoot`,
    );
    last = state.scale;
  }
}
assert.equal(progress(38, timeline.shrink), 0);
assert.equal(progress(44, timeline.shrink), 1);
for (let frame = 36; frame <= 44; frame++) {
  assert.deepEqual(blockState(frame, 30, timeline.bottomRight), {
    opacity: 1,
    scale: 1,
  });
  assert.equal(
    slideProgress(frame),
    0,
    "Slide and color change must wait until shrinking finishes",
  );
}
assert.equal(slideProgress(44), 0);
assert.equal(slideProgress(52), 1);
assert(slideProgress(48) > 0 && slideProgress(48) < 1);
for (const frame of [timeline.hold[0], timeline.hold[1] - 1]) {
  for (const range of Object.values(timeline).slice(0, -1))
    assert.equal(progress(frame, range), 1);
  assert.equal(slideProgress(frame), 1);
}
console.log(
  "Animation checks passed: tile hold, shrink before slide/wipe, final hold.",
);
