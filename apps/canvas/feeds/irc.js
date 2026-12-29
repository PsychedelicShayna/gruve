#!/usr/bin/env bun
// A source for the canvas: what is said in one IRC channel, one JSON line per message.
//
//   bun irc.js SERVER[:PORT] NICK CHANNEL [--tls]
//
// It registers under NICK, joins CHANNEL, answers PING and listens. It never says anything. See README.md beside this file.

import { endWithInput } from './input.js';

const USAGE = 'usage: irc.js SERVER[:PORT] NICK CHANNEL [--tls]';
const LONGEST_LINE = 16 * 1024; // IRC lines are 512 bytes, 8191 with tags; more than this is no line
const QUIET = 120_000; // ms without a word from the server before it is asked whether it is there
const LOST = 300_000; // ms without a word before the connection counts as lost

/** The wall time of this machine with its offset, `2026-01-27T09:14:00+01:00`: the canvas shows it as written. */
export function stamp(date) {
  const two = number => String(Math.trunc(Math.abs(number))).padStart(2, '0');
  const offset = -date.getTimezoneOffset();
  const day = `${String(date.getFullYear()).padStart(4, '0')}-${two(date.getMonth() + 1)}-${two(date.getDate())}`;
  const time = `${two(date.getHours())}:${two(date.getMinutes())}:${two(date.getSeconds())}`;
  return `${day}T${time}${offset < 0 ? '-' : '+'}${two(offset / 60)}:${two(offset % 60)}`;
}

/** One line of the protocol, `[@tags] [:nick!user@host] COMMAND params [:last param]`, taken apart. */
export function parse(raw) {
  let rest = raw;
  if (rest.startsWith('@')) rest = rest.slice(rest.indexOf(' ') + 1 || rest.length).trimStart();
  let nick = '';
  if (rest.startsWith(':')) {
    const end = rest.indexOf(' ');
    if (end < 0) return { nick: '', command: '', params: [] };
    nick = rest.slice(1, end).split('!')[0];
    rest = rest.slice(end + 1);
  }
  const colon = rest.startsWith(':') ? 0 : rest.indexOf(' :');
  const params = (colon < 0 ? rest : rest.slice(0, colon)).split(' ').filter(Boolean);
  if (colon >= 0) params.push(rest.slice(colon + (colon ? 2 : 1)));
  return { nick, command: (params.shift() ?? '').toUpperCase(), params };
}

/** Text without colours, bold and the other marks of IRC clients, and without any other control character. */
export function plain(text) {
  return text
    .replace(/\x03(\d{1,2}(,\d{1,2})?)?/g, '')
    .replace(/\x04([0-9a-fA-F]{6}(,[0-9a-fA-F]{6})?)?/g, '')
    .replace(/[\x00-\x1f\x7f]/g, '');
}

/** Who said what, if this line is something said in `channel`; else null. An action ("/me …") begins with "* ". */
export function said({ nick, command, params }, channel) {
  if (command !== 'PRIVMSG' || params.length < 2 || !nick) return null;
  if (params[0].toLowerCase() !== channel.toLowerCase()) return null;
  let text = params[1];
  if (text.startsWith('\x01')) {
    // A request to the client. Only an action is something a person said.
    const action = /^\x01ACTION (.*?)\x01?$/s.exec(text);
    if (!action) return null;
    text = `* ${action[1]}`;
  }
  text = plain(text).trim();
  return text ? { from: plain(nick), text } : null;
}

function leave(code, sentence) {
  console.error(`irc: ${plain(String(sentence))}`);
  process.exit(code);
}

/** Server, port, nick and channel from the arguments, or null when they cannot be meant. */
export function setup(args) {
  const tls = args.includes('--tls');
  const [server, nick, room, ...more] = args.filter(arg => arg !== '--tls');
  if (!server || !nick || !room || more.length) return null;
  const address = /^(\[[^\]\s]+\]|[^:\s]+)(?::(\d{1,5}))?$/.exec(server);
  if (!address || /[\s,:!@#]/.test(nick) || /[\s,\x07]/.test(room)) return null;
  const hostname = address[1].replace(/^\[|\]$/g, '');
  const port = Number(address[2] ?? (tls ? 6697 : 6667));
  if (port < 1 || port > 65535) return null;
  return { hostname, port, tls, nick, channel: /^[#&+!]/.test(room) ? room : `#${room}` };
}

async function main() {
  endWithInput();
  const wanted = setup(process.argv.slice(2));
  if (!wanted) leave(2, `${USAGE}. For example: irc.js irc.example.org:6697 canvas '#team' --tls`);
  const { hostname, port, tls, nick, channel } = wanted;
  const where = `${hostname}:${port}`;

  // IRC gives a message no id, so one is made that no earlier run of this source has used.
  const run = Date.now().toString(36);
  let count = 0;
  let me = nick;
  let heard = Date.now();
  let rest = '';
  let skipping = false;
  const decoder = new TextDecoder();

  const take = (socket, raw) => {
    const message = parse(raw);
    const { command, params } = message;
    const last = params.at(-1) ?? '';
    const send = text => socket.write(`${text}\r\n`);
    switch (command) {
      case 'PING':
        return send(`PONG :${last}`);
      case '001': // welcome: registered, under the nick the server gives back
        me = params[0] || nick;
        return send(`JOIN ${channel}`);
      case '432':
        return leave(2, `the server does not accept the nick "${nick}". Pick another.`);
      case '433':
      case '436':
        // After a dropped connection the server holds the old one for minutes, under this very nick. So this is no end:
        // the canvas tries again after a pause that grows to a minute.
        return leave(1, `the nick "${nick}" is in use on ${where}. If this stays, pick another.`);
      case '464':
      case '465':
        return leave(2, `the server ${where} does not let this connection in: ${last}`);
      case '403':
      case '405':
      case '471':
      case '473':
      case '474':
      case '475':
      case '476':
      case '477':
      case '489':
        return leave(2, `could not join ${channel}: ${last}`);
      case 'JOIN':
        if (message.nick.toLowerCase() === me.toLowerCase()) console.error(`irc: joined ${channel} on ${where} as ${me}.`);
        return;
      case 'KICK':
        // Coming back uninvited would be rude; the person decides.
        if ((params[1] ?? '').toLowerCase() === me.toLowerCase()) leave(2, `removed from ${channel}: ${params[2] ?? 'no reason given'}`);
        return;
      case 'ERROR':
        return leave(1, `the server ${where} ended the connection: ${last}`);
      default: {
        const words = said(message, channel);
        if (words) console.log(JSON.stringify({ id: `${run}-${++count}`, ...words, at: stamp(new Date()) }));
      }
    }
  };

  const socket = await Bun.connect({
    hostname,
    port,
    tls,
    socket: {
      open(socket) {
        socket.write(`NICK ${nick}\r\nUSER ${nick} 0 * :${nick}\r\n`);
      },
      data(socket, chunk) {
        heard = Date.now();
        rest += decoder.decode(chunk, { stream: true });
        for (let end = rest.indexOf('\n'); end >= 0; end = rest.indexOf('\n')) {
          const raw = rest.slice(0, end).replace(/\r$/, '');
          rest = rest.slice(end + 1);
          if (skipping) skipping = false;
          else if (raw) take(socket, raw);
        }
        // A line without an end is dropped as it comes, never kept.
        if (rest.length > LONGEST_LINE) {
          rest = '';
          skipping = true;
        }
      },
      close() {
        leave(1, `the server ${where} closed the connection.`);
      },
      end() {
        leave(1, `the server ${where} closed the connection.`);
      },
      error(socket, error) {
        leave(1, `the connection to ${where} broke: ${error?.message ?? error}`);
      },
      connectError(socket, error) {
        leave(1, `could not connect to ${where}: ${error?.message ?? error}`);
      },
    },
  }).catch(error => leave(1, `could not connect to ${where}: ${error?.message ?? error}`));

  // A connection can die without a word. Ask after two quiet minutes, give up after five; the canvas starts it again.
  setInterval(() => {
    const quiet = Date.now() - heard;
    if (quiet > LOST) leave(1, `nothing heard from ${where} for five minutes.`);
    if (quiet > QUIET) socket.write('PING :canvas\r\n');
  }, 30_000);
}

if (import.meta.main) await main();
