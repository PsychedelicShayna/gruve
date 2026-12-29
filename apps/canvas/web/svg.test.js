// Run with `bun test web`.
import { expect, test } from 'bun:test';
import { Vector, paint } from './svg.js';

test('colours are written so that every reader of SVG understands them', () => {
  expect(paint('rgba(255,130,150,0.4)')).toEqual(['#ff8296', 0.4]);
  expect(paint('rgba(8,4,16,.28)')).toEqual(['#080410', 0.28]);
  expect(paint('#16131c')).toEqual(['#16131c', 1]);
});

test('what is moved and scaled on a canvas is moved and scaled in the SVG', () => {
  const ctx = new Vector();
  ctx.translate(10, 20);
  ctx.scale(2, 2);
  ctx.save();
  ctx.translate(5, 5);
  ctx.globalAlpha = 0.5;
  ctx.beginPath();
  ctx.roundRect(0, 0, 10, 10, 2);
  ctx.fillStyle = 'rgba(1,2,3,1)';
  ctx.fill();
  ctx.restore();
  ctx.beginPath();
  ctx.moveTo(0, 0);
  ctx.lineTo(4, 0);
  ctx.lineWidth = 3;
  ctx.stroke();
  expect(ctx.elements).toEqual([
    '<path d="M2 0h6a2 2 0 0 1 2 2v6a2 2 0 0 1 -2 2h-6a2 2 0 0 1 -2 -2v-6a2 2 0 0 1 2 -2Z" fill="#010203" opacity="0.5" transform="translate(20 30) scale(2)"/>',
    '<path d="M0 0L4 0" fill="none" stroke="#000" stroke-width="3" transform="translate(10 20) scale(2)"/>',
  ]);
});
