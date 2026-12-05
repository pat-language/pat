// Runs a pat wasm module under pat_wasi.js in Node, as a browser page
// would: `node run_node.mjs prog.wasm [args...]`. Output goes to this
// process's stdout and stderr, standard input is read whole first, and a
// file the program opens for reading is taken from the current directory
// (written files stay in memory). The exit status is the program's; a trap
// exits with 134, as an abort would.
import { readFileSync, writeSync } from "node:fs";
import { basename } from "node:path";
import { PatHost } from "./pat_wasi.js";

const [file, ...rest] = process.argv.slice(2);
if (!file) { console.error("usage: node run_node.mjs prog.wasm [args...]"); process.exit(2); }
let stdin = new Uint8Array();
try { stdin = readFileSync(0); } catch { /* no standard input */ }
const host = new PatHost({
  args: [basename(file, ".wasm"), ...rest],
  stdin,
  rawOut: (fd, bytes) => writeSync(fd, bytes),
  open: path => { try { return readFileSync(path || "."); } catch { return null; } },
});
const module = new WebAssembly.Module(readFileSync(file));
const instance = new WebAssembly.Instance(module, host.imports());
let code;
try { code = host.start(instance); }
catch (e) { writeSync(2, `wasm trap: ${e.message}\n`); code = 134; }
process.exitCode = code;
