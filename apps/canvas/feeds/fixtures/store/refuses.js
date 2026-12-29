// A source for the tests of the store that cannot run as it is set up: it adds a line to MARK for every run, says why on
// stderr and ends with 2.
import { appendFileSync } from 'node:fs';

appendFileSync(process.argv[2], 'run\n');
console.error('no token: this stand-in never has one');
process.exitCode = 2;
