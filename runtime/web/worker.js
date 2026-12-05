// A Worker that runs one pat wasm module with pat_wasi.js, off the page's
// main thread (a program that sleeps busy-waits here, not in the page).
//
// In:  { wasm: ArrayBuffer, args: [str], stdin: str, files: {path: bytes} }
// Out: { fd: 1|2, text } for each write, then
//      { done: true, code, files: {path: Uint8Array} } or { done: true, error }
import { runPat } from "./pat_wasi.js";

self.onmessage = async ({ data }) => {
  try {
    const { code, fs } = await runPat(data.wasm, {
      args: data.args,
      stdin: data.stdin,
      files: data.files,
      stdout: text => text && self.postMessage({ fd: 1, text }),
      stderr: text => text && self.postMessage({ fd: 2, text }),
    });
    const files = {};
    for (const p of fs.list()) files[p] = fs.readFile(p);
    self.postMessage({ done: true, code, files });
  } catch (e) {
    self.postMessage({ done: true, error: String(e && e.message || e) });
  }
};
