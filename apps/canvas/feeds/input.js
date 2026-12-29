// What the sources share so that none outlives the canvas: a source ends when its standard input ends.
//
// The canvas starts each source with a pipe as its standard input, writes nothing to it and keeps it open. However the
// canvas ends, also killed or crashed, the pipe ends with it, and that is the one sign a source can rely on. A source
// that was started by hand has a terminal or nothing as its input, and is left alone.

import { fstatSync } from 'node:fs';

/** Whether this input is one that somebody holds open: a pipe or a socket, and not a terminal, a file or nothing. */
export const held = stat => stat.isFIFO() || stat.isSocket();

/**
 * Ends the program with 0 as soon as its standard input ends, if that is a pipe. Returns whether it watches. Watching
 * keeps no program running that has nothing else to do, so a source that finishes still ends by itself.
 */
export function endWithInput({ stdin = process.stdin, stat = () => fstatSync(0), exit = () => process.exit(0) } = {}) {
  try {
    if (!held(stat())) return false;
  } catch {
    return false;
  }
  for (const over of ['end', 'close', 'error']) stdin.on(over, () => exit());
  // Whatever is written to it is nothing a source reads.
  stdin.resume();
  stdin.unref?.();
  return true;
}
