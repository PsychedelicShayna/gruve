#!/usr/bin/env bun
// A source for the canvas: what is said in the Telegram groups a bot is in, one JSON line per message.
//
//   TELEGRAM_BOT_TOKEN=… bun telegram.js [CHAT_ID]
//
// The token comes from the environment only, never from an argument, and is never printed. With CHAT_ID only that group
// is printed. The bot listens (long polling of `getUpdates`) and never sends. See README.md beside this file.

import { endWithInput } from './input.js';

const POLL = 50; // seconds one poll is held open by the API
const PAUSE = 1000; // ms before a failed poll is tried again; doubles up to LONGEST_PAUSE
const LONGEST_PAUSE = 60_000;
const GROUPS = new Set(['group', 'supergroup']);

/** The wall time of this machine with its offset, `2026-01-27T09:14:00+01:00`: the canvas shows it as written. */
export function stamp(date) {
  const two = number => String(Math.trunc(Math.abs(number))).padStart(2, '0');
  const offset = -date.getTimezoneOffset();
  const day = `${String(date.getFullYear()).padStart(4, '0')}-${two(date.getMonth() + 1)}-${two(date.getDate())}`;
  const time = `${two(date.getHours())}:${two(date.getMinutes())}:${two(date.getSeconds())}`;
  return `${day}T${time}${offset < 0 ? '-' : '+'}${two(offset / 60)}:${two(offset % 60)}`;
}

/** Who wrote a message: the group or channel it was written as, else the person's name. */
export function sender(message) {
  if (message.sender_chat?.title) return message.sender_chat.title;
  const from = message.from ?? {};
  return [from.first_name, from.last_name].filter(Boolean).join(' ') || from.username || 'Someone';
}

/**
 * The line for one update, or null when it is nothing to show: only words (a text, or the caption of a picture or file)
 * said in a group, and with `only` set, in that group. An edited message is the same id again, which replaces it on the
 * canvas. Without `only` several groups share the feed, so each sender is followed by the group.
 */
export function line(update, only) {
  const message = update?.message ?? update?.edited_message;
  const chat = message?.chat;
  if (!chat || !GROUPS.has(chat.type)) return null;
  if (only && String(chat.id) !== only) return null;
  const text = message.text ?? message.caption;
  const id = `${chat.id}:${message.message_id}`;
  // An edit that took the words away withdraws them. For a message that never had any, this means nothing.
  if ((typeof text !== 'string' || !text) && update.edited_message) return { id, gone: true };
  if (typeof text !== 'string' || !text) return null;
  const from = only ? sender(message) : `${sender(message)} (${chat.title ?? chat.id})`;
  const written = Number.isFinite(message.date) ? { at: stamp(new Date(message.date * 1000)) } : {};
  return { id, from, text, ...written };
}

function leave(code, sentence) {
  console.error(`telegram: ${sentence}`);
  process.exit(code);
}

async function main() {
  endWithInput();
  const [only, ...more] = process.argv.slice(2);
  // Checked before anything else, and never echoed: a token pasted here by mistake must not reach a log.
  if (more.length || (only !== undefined && !/^-?\d+$/.test(only)))
    leave(2, 'usage: telegram.js [CHAT_ID], where CHAT_ID is the number of one group. The token is read from TELEGRAM_BOT_TOKEN.');
  const token = process.env.TELEGRAM_BOT_TOKEN;
  if (!token) leave(2, 'no token. Set TELEGRAM_BOT_TOKEN to the token of your bot where the canvas is started.');
  const api = (process.env.TELEGRAM_API || 'https://api.telegram.org').replace(/\/+$/, '');
  // Whatever is written for the person passes through here, so that no error text can carry the token along.
  const hidden = text => String(text).split(token).join('[token]');

  const named = new Set();
  let offset = 0;
  let pause = PAUSE;
  for (;;) {
    const asked = Date.now();
    let status = 0;
    let answer = null;
    let trouble = '';
    try {
      const response = await fetch(`${api}/bot${token}/getUpdates`, {
        method: 'POST',
        headers: { 'content-type': 'application/json' },
        body: JSON.stringify({ offset, timeout: POLL, allowed_updates: ['message', 'edited_message'] }),
        signal: AbortSignal.timeout((POLL + 15) * 1000),
      });
      status = response.status;
      answer = await response.json();
    } catch (error) {
      trouble = error?.message ?? String(error);
    }

    if (answer?.ok === true && Array.isArray(answer.result)) {
      pause = PAUSE;
      for (const update of answer.result) {
        // Asking with the next offset is what tells the API that these arrived.
        if (Number.isInteger(update?.update_id)) offset = Math.max(offset, update.update_id + 1);
        const message = line(update, only);
        if (!message) continue;
        const chat = (update.message ?? update.edited_message).chat;
        if (!only && !named.has(chat.id)) {
          named.add(chat.id);
          console.error(`telegram: the group "${hidden(chat.title ?? '')}" is ${chat.id}; pass that number to show only it.`);
        }
        console.log(JSON.stringify(message));
      }
      // An API that answers at once with nothing would otherwise be asked without a breath.
      if (!answer.result.length && Date.now() - asked < PAUSE) await Bun.sleep(PAUSE);
      continue;
    }

    // What starting again cannot mend ends with 2, and the canvas shows the feed as not connected.
    if (status === 401 || status === 404)
      leave(2, 'the bot API did not accept the token. Check TELEGRAM_BOT_TOKEN (BotFather shows the token of a bot).');
    if (status === 409)
      leave(2, 'another program already reads this bot, or a webhook is set for it. A bot can be read from one place only.');

    const reason = hidden(answer?.description ?? (trouble || `status ${status}`));
    const wait = Number.isFinite(answer?.parameters?.retry_after) ? answer.parameters.retry_after * 1000 : pause;
    console.error(`telegram: a poll failed (${reason}); trying again in ${Math.round(wait / 1000)} s.`);
    await Bun.sleep(wait);
    pause = Math.min(pause * 2, LONGEST_PAUSE);
  }
}

if (import.meta.main) await main();
