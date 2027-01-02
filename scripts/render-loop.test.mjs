import assert from 'node:assert/strict';
import test from 'node:test';
import { standaloneRenderLoop } from '../static/render-loop.js';

function rig(frame) {
  const queue = [], errors = [];
  let halts = 0;
  const loop = standaloneRenderLoop({ frame, request: tick => queue.push(tick),
    halt: () => { halts++; }, report: error => errors.push(error) });
  return { loop, queue, errors, halts: () => halts };
}

test('schedules a single successor for a successful or skipped frame', () => {
  const seen = [];
  const { loop, queue, errors } = rig(t => seen.push(t));
  loop.start(); loop.start();
  assert.equal(queue.length, 1);
  queue.shift()(17);
  assert.deepEqual(seen, [17]);
  assert.equal(queue.length, 1);
  assert.deepEqual(errors, []);
});

test('stops on a thrown frame, reports the same exception and cannot rearm', () => {
  const root = new DOMException('Encoder failed', 'InvalidStateError');
  const { loop, queue, errors, halts } = rig(() => { throw root; });
  loop.start();
  queue.shift()(17);
  loop.deviceLost(); loop.start();
  assert.equal(errors.length, 1);
  assert.equal(errors[0], root);
  assert.equal(halts(), 1);
  assert.equal(queue.length, 0);
});

test('unexpected device loss stops even an already scheduled frame', () => {
  let frames = 0;
  const { loop, queue, errors, halts } = rig(() => { frames++; });
  loop.start(); loop.deviceLost();
  queue.shift()(17); loop.deviceLost();
  assert.equal(halts(), 1);
  assert.equal(frames, 0);
  assert.equal(queue.length, 0);
  assert.match(errors[0].message, /device lost/);
});

test('hidden document skips frame work while keeping the loop armed', () => {
  let hidden = true;
  const seen = [];
  const queue = [];
  const errors = [];
  const loop = standaloneRenderLoop({
    frame: (t) => seen.push(t),
    request: (tick) => queue.push(tick),
    halt: () => {},
    report: (error) => errors.push(error),
    isHidden: () => hidden,
  });
  loop.start();
  queue.shift()(17);
  assert.deepEqual(seen, []);
  assert.equal(queue.length, 1);
  hidden = false;
  queue.shift()(34);
  assert.deepEqual(seen, [34]);
  assert.deepEqual(errors, []);
});
