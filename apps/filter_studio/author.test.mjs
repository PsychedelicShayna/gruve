// Exercise the actual Send and Stop handlers with controlled file and network timing.
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import {test} from 'node:test';
import {runInNewContext} from 'node:vm';

function editor(api) {
  const controls = {};
  const h = (tag, attrs = {}) => {
    const node = {value: '', children: [], files: [], append() {}, querySelectorAll: () => [], ...attrs};
    if (attrs['aria-label']) controls[attrs['aria-label']] = node;
    return node;
  };
  const button = (text, click) => controls[text] = {click};
  const script = readFileSync(new URL('web/author.js', import.meta.url), 'utf8');
  const author = runInNewContext(script + '\nnodeAuthor', {window: {addEventListener() {}}});
  const session = author({api, h, button, row() {}, code: h('textarea'), error: h('p'), dirty: () => false, update() {}});
  controls.Message.value = 'Please edit this';
  return {controls, session};
}

test('stopping during a file read prevents sending its contents', async () => {
  const calls = [];
  const {controls, session} = editor(async (_, path) => calls.push(path));
  const file = Promise.withResolvers();
  controls['Attach text files'].files = [{name: 'example', text: () => file.promise}];
  const sending = controls.Send.click();
  assert.equal(controls.Stop.disabled, false);
  controls.Stop.click();
  file.resolve('reference text');
  await sending;
  assert.deepEqual(calls, []);
  assert.equal(session.working, false);
  assert.equal(controls.Message.value, 'Please edit this');
});

test('a late response closes only the stopped chat and never polls it', async () => {
  const calls = [];
  const sent = Promise.withResolvers();
  const reply = Promise.withResolvers();
  const {controls, session} = editor(async (_, path, data) => {
    calls.push([path, data.chat]);
    if (path === '/api/chat/send') {
      sent.resolve();
      return reply.promise;
    }
  });
  const sending = controls.Send.click();
  await sent.promise;
  controls.Stop.click();
  reply.resolve({chat: 'old', model: 'test'});
  await sending;
  assert.deepEqual(calls, [['/api/chat/send', undefined], ['/api/chat/stop', 'old']]);
  assert.equal(session.working, false);
  assert.equal(controls.Message.value, 'Please edit this');
});
