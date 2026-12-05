// pat_wasi.js — run a pat program compiled with `patc --target wasm` in a
// web page (or Node), without a WASI runtime.
//
// The module imports WASI preview 1 (wasi_snapshot_preview1). This file
// supplies the calls pat's runtime makes, over an in-memory file system
// whose root is the program's current directory (the "." a wasmtime
// `--dir=.` would preopen). Standard output and error go to callbacks;
// standard input is a byte string given up front.
//
//   import { runPat } from "./pat_wasi.js";
//   const res = await runPat(await (await fetch("hello.wasm")).arrayBuffer(), {
//     args: ["hello"], stdout: s => out.textContent += s,
//     stderr: s => err.textContent += s,
//     files: { "data.csv": "a,b\n1,2\n" },
//   });
//   res.code;                    // the exit status
//   res.fs.readText("plot.svg"); // a file the program wrote
//
// A call this host does not supply returns ENOSYS (52), which pat's
// runtime reports as the usual I/O error. Sleeping (poll_oneoff on a
// clock) busy-waits: run a program that sleeps in a Worker, not on a
// page's main thread.

const E = { SUCCESS: 0, BADF: 8, EXIST: 20, INVAL: 28, ISDIR: 31, NOENT: 44, NOSYS: 52, NOTDIR: 54, NOTEMPTY: 55, SPIPE: 70 };
const FT = { CHAR: 2, DIR: 3, FILE: 4 };
const OFLAG = { CREAT: 1, DIRECTORY: 2, EXCL: 4, TRUNC: 8 };
const FDFLAG_APPEND = 1;
const ALL_RIGHTS = 0x1fffffffn;

class Exit extends Error {
  constructor(code) { super(`exit ${code}`); this.code = code; }
}

// The in-memory file system: normalised paths relative to the root ("" is
// the root itself) mapped to a directory or a file's bytes.
export class MemFS {
  constructor(files = {}) {
    this.nodes = new Map([["", { type: FT.DIR }]]);
    for (const [p, data] of Object.entries(files)) this.writeFile(p, data);
  }
  static norm(path) {
    const out = [];
    for (const part of path.split("/")) {
      if (part === "" || part === ".") continue;
      if (part === "..") { if (out.length === 0) return null; out.pop(); }
      else out.push(part);
    }
    return out.join("/");
  }
  parent(p) { const i = p.lastIndexOf("/"); return i < 0 ? "" : p.slice(0, i); }
  writeFile(path, data) {
    const p = MemFS.norm(path);
    const bytes = typeof data === "string" ? new TextEncoder().encode(data) : new Uint8Array(data);
    let d = this.parent(p), missing = [];
    while (!this.nodes.has(d)) { missing.push(d); d = this.parent(d); }
    for (const m of missing) this.nodes.set(m, { type: FT.DIR });
    this.nodes.set(p, { type: FT.FILE, data: bytes, size: bytes.length });
  }
  readFile(path) {
    const n = this.nodes.get(MemFS.norm(path));
    return n && n.type === FT.FILE ? n.data.slice(0, n.size) : null;
  }
  readText(path) {
    const b = this.readFile(path);
    return b === null ? null : new TextDecoder().decode(b);
  }
  list() { return [...this.nodes.keys()].filter(k => this.nodes.get(k).type === FT.FILE).sort(); }
}

export class PatHost {
  // opts: args (argv, argv[0] included), env (an object), stdin (a string or
  // bytes), files (path -> string or bytes) or fs (a MemFS), stdout and
  // stderr (called with decoded text), open (path -> bytes or null: a file
  // the program opens for reading that the file system lacks; the Node
  // runner reads it from disk).
  constructor(opts = {}) {
    this.args = opts.args ?? ["main"];
    this.env = Object.entries(opts.env ?? {}).map(([k, v]) => `${k}=${v}`);
    const stdin = opts.stdin ?? "";
    this.stdin = typeof stdin === "string" ? new TextEncoder().encode(stdin) : new Uint8Array(stdin);
    this.stdinPos = 0;
    this.fs = opts.fs ?? new MemFS(opts.files ?? {});
    this.fallback = opts.open ?? null;
    const dec = [new TextDecoder(), new TextDecoder()];
    const out = [opts.stdout ?? (() => {}), opts.stderr ?? (() => {})];
    this.emit = (fd, bytes) => out[fd - 1](dec[fd - 1].decode(bytes, { stream: true }));
    this.rawOut = opts.rawOut ?? null; // (fd, bytes): bypasses decoding
    // fd 3 is the preopened root; files open from 4 on.
    this.fds = new Map([
      [0, { kind: "stdin" }], [1, { kind: "out" }], [2, { kind: "out" }],
      [3, { kind: "dir", path: "", preopen: "." }],
    ]);
    this.nextFd = 4;
    this.memory = null;
  }

  get view() { return new DataView(this.memory.buffer); }
  get bytes() { return new Uint8Array(this.memory.buffer); }
  str(ptr, len) { return new TextDecoder().decode(this.bytes.subarray(ptr, ptr + len)); }
  iovs(ptr, n) {
    const v = this.view, r = [];
    for (let i = 0; i < n; i++) r.push([v.getUint32(ptr + 8 * i, true), v.getUint32(ptr + 8 * i + 4, true)]);
    return r;
  }
  resolve(dirfd, ptr, len) {
    const d = this.fds.get(dirfd);
    if (!d || d.kind !== "dir") return [E.BADF, null];
    const rel = this.str(ptr, len);
    const p = MemFS.norm(rel.startsWith("/") ? rel : (d.path ? d.path + "/" : "") + rel);
    return p === null ? [E.NOENT, null] : [E.SUCCESS, p];
  }
  filestat(ptr, type, size) {
    const v = this.view;
    for (let i = 0; i < 64; i += 8) v.setBigUint64(ptr + i, 0n, true);
    v.setUint8(ptr + 16, type);
    v.setBigUint64(ptr + 24, 1n, true);
    v.setBigUint64(ptr + 32, BigInt(size), true);
  }

  imports() {
    const h = this;
    const strings = (list, ptrs, buf) => {
      const v = h.view, b = h.bytes, enc = new TextEncoder();
      for (const s of list) {
        v.setUint32(ptrs, buf, true); ptrs += 4;
        const e = enc.encode(s); b.set(e, buf); b[buf + e.length] = 0; buf += e.length + 1;
      }
      return E.SUCCESS;
    };
    const sizes = (list, countPtr, sizePtr) => {
      const enc = new TextEncoder();
      h.view.setUint32(countPtr, list.length, true);
      h.view.setUint32(sizePtr, list.reduce((a, s) => a + enc.encode(s).length + 1, 0), true);
      return E.SUCCESS;
    };
    const wasi = {
      args_get: (argv, buf) => strings(h.args, argv, buf),
      args_sizes_get: (c, s) => sizes(h.args, c, s),
      environ_get: (env, buf) => strings(h.env, env, buf),
      environ_sizes_get: (c, s) => sizes(h.env, c, s),
      clock_res_get: (_id, ptr) => { h.view.setBigUint64(ptr, 1000n, true); return E.SUCCESS; },
      clock_time_get: (id, _prec, ptr) => {
        const ns = id === 0
          ? BigInt(Date.now()) * 1000000n
          : BigInt(Math.round(performance.now() * 1e6));
        h.view.setBigUint64(ptr, ns, true);
        return E.SUCCESS;
      },
      random_get: (ptr, len) => {
        const b = h.bytes.subarray(ptr, ptr + len);
        for (let i = 0; i < len; i += 65536) crypto.getRandomValues(b.subarray(i, Math.min(len, i + 65536)));
        return E.SUCCESS;
      },
      sched_yield: () => E.SUCCESS,
      proc_exit: code => { throw new Exit(code); },
      fd_prestat_get: (fd, ptr) => {
        const d = h.fds.get(fd);
        if (!d || !d.preopen) return E.BADF;
        h.view.setUint8(ptr, 0);
        h.view.setUint32(ptr + 4, new TextEncoder().encode(d.preopen).length, true);
        return E.SUCCESS;
      },
      fd_prestat_dir_name: (fd, ptr, len) => {
        const d = h.fds.get(fd);
        if (!d || !d.preopen) return E.BADF;
        h.bytes.set(new TextEncoder().encode(d.preopen).subarray(0, len), ptr);
        return E.SUCCESS;
      },
      fd_fdstat_get: (fd, ptr) => {
        const d = h.fds.get(fd);
        if (!d) return E.BADF;
        const v = h.view;
        v.setUint8(ptr, d.kind === "dir" ? FT.DIR : d.kind === "file" ? FT.FILE : FT.CHAR);
        v.setUint16(ptr + 2, d.append ? FDFLAG_APPEND : 0, true);
        v.setBigUint64(ptr + 8, ALL_RIGHTS, true);
        v.setBigUint64(ptr + 16, ALL_RIGHTS, true);
        return E.SUCCESS;
      },
      fd_fdstat_set_flags: (fd, flags) => {
        const d = h.fds.get(fd);
        if (!d) return E.BADF;
        d.append = (flags & FDFLAG_APPEND) !== 0;
        return E.SUCCESS;
      },
      fd_filestat_get: (fd, ptr) => {
        const d = h.fds.get(fd);
        if (!d) return E.BADF;
        if (d.kind === "file") h.filestat(ptr, FT.FILE, d.node.size);
        else h.filestat(ptr, d.kind === "dir" ? FT.DIR : FT.CHAR, 0);
        return E.SUCCESS;
      },
      path_filestat_get: (dirfd, _flags, p, l, ptr) => {
        const [e, path] = h.resolve(dirfd, p, l);
        if (e) return e;
        const n = h.lookup(path);
        if (!n) return E.NOENT;
        h.filestat(ptr, n.type, n.type === FT.FILE ? n.size : 0);
        return E.SUCCESS;
      },
      path_open: (dirfd, _dirflags, p, l, oflags, _rb, _ri, fdflags, fdPtr) => {
        const [e, path] = h.resolve(dirfd, p, l);
        if (e) return e;
        let n = h.lookup(path);
        if (n && (oflags & OFLAG.CREAT) && (oflags & OFLAG.EXCL)) return E.EXIST;
        if (!n) {
          if (!(oflags & OFLAG.CREAT)) return E.NOENT;
          const parent = h.fs.nodes.get(h.fs.parent(path));
          if (!parent) return E.NOENT;
          if (parent.type !== FT.DIR) return E.NOTDIR;
          n = { type: FT.FILE, data: new Uint8Array(64), size: 0 };
          h.fs.nodes.set(path, n);
        }
        if ((oflags & OFLAG.DIRECTORY) && n.type !== FT.DIR) return E.NOTDIR;
        let entry;
        if (n.type === FT.DIR) entry = { kind: "dir", path };
        else {
          if (oflags & OFLAG.TRUNC) n.size = 0;
          entry = { kind: "file", node: n, pos: 0, append: (fdflags & FDFLAG_APPEND) !== 0 };
        }
        const fd = h.nextFd++;
        h.fds.set(fd, entry);
        h.view.setUint32(fdPtr, fd, true);
        return E.SUCCESS;
      },
      path_create_directory: (dirfd, p, l) => {
        const [e, path] = h.resolve(dirfd, p, l);
        if (e) return e;
        if (h.fs.nodes.has(path)) return E.EXIST;
        const parent = h.fs.nodes.get(h.fs.parent(path));
        if (!parent) return E.NOENT;
        if (parent.type !== FT.DIR) return E.NOTDIR;
        h.fs.nodes.set(path, { type: FT.DIR });
        return E.SUCCESS;
      },
      path_unlink_file: (dirfd, p, l) => {
        const [e, path] = h.resolve(dirfd, p, l);
        if (e) return e;
        const n = h.lookup(path);
        if (!n) return E.NOENT;
        if (n.type === FT.DIR) return E.ISDIR;
        h.fs.nodes.delete(path);
        return E.SUCCESS;
      },
      path_remove_directory: (dirfd, p, l) => {
        const [e, path] = h.resolve(dirfd, p, l);
        if (e) return e;
        const n = h.fs.nodes.get(path);
        if (!n) return E.NOENT;
        if (n.type !== FT.DIR || path === "") return E.NOTDIR;
        for (const k of h.fs.nodes.keys()) if (k.startsWith(path + "/")) return E.NOTEMPTY;
        h.fs.nodes.delete(path);
        return E.SUCCESS;
      },
      path_rename: (oldfd, op, ol, newfd, np, nl) => {
        const [e1, from] = h.resolve(oldfd, op, ol);
        if (e1) return e1;
        const [e2, to] = h.resolve(newfd, np, nl);
        if (e2) return e2;
        const n = h.lookup(from);
        if (!n || from === "") return E.NOENT;
        const parent = h.fs.nodes.get(h.fs.parent(to));
        if (!parent) return E.NOENT;
        if (parent.type !== FT.DIR) return E.NOTDIR;
        const there = h.fs.nodes.get(to);
        if (there && there.type === FT.DIR) {
          if (n.type !== FT.DIR) return E.ISDIR;
          for (const k of h.fs.nodes.keys()) if (k.startsWith(to + "/")) return E.NOTEMPTY;
        } else if (there && n.type === FT.DIR) return E.NOTDIR;
        if (to === from) return E.SUCCESS;
        if (to.startsWith(from + "/")) return E.INVAL;
        const moved = [...h.fs.nodes.entries()].filter(([k]) => k === from || k.startsWith(from + "/"));
        for (const [k] of moved) h.fs.nodes.delete(k);
        for (const [k, v] of moved) h.fs.nodes.set(to + k.slice(from.length), v);
        return E.SUCCESS;
      },
      fd_readdir: (fd, buf, bufLen, cookie, usedPtr) => {
        const d = h.fds.get(fd);
        if (!d) return E.BADF;
        if (d.kind !== "dir") return E.NOTDIR;
        const prefix = d.path ? d.path + "/" : "";
        const names = [[".", FT.DIR], ["..", FT.DIR]];
        for (const [k, v] of h.fs.nodes)
          if (k !== "" && k.startsWith(prefix) && !k.slice(prefix.length).includes("/"))
            names.push([k.slice(prefix.length), v.type]);
        const enc = new TextEncoder(), b = h.bytes;
        let used = 0;
        for (let i = Number(cookie); i < names.length && used < bufLen; i++) {
          const name = enc.encode(names[i][0]);
          const ent = new Uint8Array(24 + name.length);
          const v = new DataView(ent.buffer);
          v.setBigUint64(0, BigInt(i + 1), true);
          v.setBigUint64(8, BigInt(i + 1), true);
          v.setUint32(16, name.length, true);
          v.setUint8(20, names[i][1]);
          ent.set(name, 24);
          const k = Math.min(ent.length, bufLen - used);
          b.set(ent.subarray(0, k), buf + used);
          used += k;
        }
        h.view.setUint32(usedPtr, used, true);
        return E.SUCCESS;
      },
      fd_close: fd => (h.fds.delete(fd) ? E.SUCCESS : E.BADF),
      fd_read: (fd, iovs, n, nreadPtr) => {
        const d = h.fds.get(fd);
        if (!d) return E.BADF;
        if (d.kind === "dir") return E.ISDIR;
        let total = 0;
        for (const [ptr, len] of h.iovs(iovs, n)) {
          let src, pos;
          if (d.kind === "stdin") { src = h.stdin; pos = h.stdinPos; }
          else if (d.kind === "file") { src = d.node.data.subarray(0, d.node.size); pos = d.pos; }
          else return E.BADF;
          const k = Math.max(0, Math.min(len, src.length - pos));
          h.bytes.set(src.subarray(pos, pos + k), ptr);
          if (d.kind === "stdin") h.stdinPos += k; else d.pos += k;
          total += k;
          if (k < len) break;
        }
        h.view.setUint32(nreadPtr, total, true);
        return E.SUCCESS;
      },
      fd_pread: (fd, iovs, n, offset, nreadPtr) => {
        // a read at an offset, the file's position unchanged (std.bgzf)
        const d = h.fds.get(fd);
        if (!d) return E.BADF;
        if (d.kind !== "file") return E.SPIPE;
        const src = d.node.data.subarray(0, d.node.size);
        let pos = Number(offset), total = 0;
        for (const [ptr, len] of h.iovs(iovs, n)) {
          const k = Math.max(0, Math.min(len, src.length - pos));
          h.bytes.set(src.subarray(pos, pos + k), ptr);
          pos += k;
          total += k;
          if (k < len) break;
        }
        h.view.setUint32(nreadPtr, total, true);
        return E.SUCCESS;
      },
      fd_write: (fd, iovs, n, nwrittenPtr) => {
        const d = h.fds.get(fd);
        if (!d) return E.BADF;
        let total = 0;
        for (const [ptr, len] of h.iovs(iovs, n)) {
          const src = h.bytes.slice(ptr, ptr + len);
          if (d.kind === "out") {
            if (h.rawOut) h.rawOut(fd, src); else h.emit(fd, src);
          } else if (d.kind === "file") {
            const node = d.node;
            if (d.append) d.pos = node.size;
            const end = d.pos + len;
            if (end > node.data.length) {
              const grown = new Uint8Array(Math.max(end, node.data.length * 2));
              grown.set(node.data.subarray(0, node.size));
              node.data = grown;
            }
            if (d.pos > node.size) node.data.fill(0, node.size, d.pos);
            node.data.set(src, d.pos);
            d.pos = end;
            node.size = Math.max(node.size, end);
          } else return E.BADF;
          total += len;
        }
        h.view.setUint32(nwrittenPtr, total, true);
        return E.SUCCESS;
      },
      fd_seek: (fd, offset, whence, newPtr) => {
        const d = h.fds.get(fd);
        if (!d) return E.BADF;
        if (d.kind !== "file") return E.SPIPE;
        const base = whence === 0 ? 0 : whence === 1 ? d.pos : d.node.size;
        const pos = base + Number(offset);
        if (pos < 0) return E.INVAL;
        d.pos = pos;
        h.view.setBigUint64(newPtr, BigInt(pos), true);
        return E.SUCCESS;
      },
      fd_tell: (fd, ptr) => {
        const d = h.fds.get(fd);
        if (!d) return E.BADF;
        if (d.kind !== "file") return E.SPIPE;
        h.view.setBigUint64(ptr, BigInt(d.pos), true);
        return E.SUCCESS;
      },
      poll_oneoff: (inPtr, outPtr, nsubs, neventsPtr) => {
        // Clock subscriptions only: wait for the earliest, report it.
        const v = h.view;
        let best = -1, deadline = Infinity;
        for (let i = 0; i < nsubs; i++) {
          const s = inPtr + 48 * i;
          if (v.getUint8(s + 8) !== 0) return E.NOSYS;
          const timeout = Number(v.getBigUint64(s + 24, true)) / 1e6;
          const abs = (v.getUint16(s + 40, true) & 1) !== 0;
          const at = abs ? timeout - Date.now() + performance.now() : performance.now() + timeout;
          if (at < deadline) { deadline = at; best = i; }
        }
        while (performance.now() < deadline) { /* busy-wait: see the header */ }
        if (best >= 0) {
          v.setBigUint64(outPtr, v.getBigUint64(inPtr + 48 * best, true), true);
          v.setUint16(outPtr + 8, 0, true);
          v.setUint8(outPtr + 10, 0);
        }
        v.setUint32(neventsPtr, best >= 0 ? 1 : 0, true);
        return E.SUCCESS;
      },
    };
    return {
      wasi_snapshot_preview1: new Proxy(wasi, {
        get: (t, name) => t[name] ?? (() => E.NOSYS),
      }),
      // lld-19 does not synthesize __wasm_first_page_end (lld 20+ does) and
      // wasi-libc's libc.a references it, so the module imports it from env;
      // the first wasm page ends at 64 KiB.
      env: new Proxy(
        { __wasm_first_page_end: new WebAssembly.Global({ value: "i32", mutable: false }, 65536) },
        { get: (t, name) => t[name] ?? (() => { throw new Error(`wasm: no import env.${String(name)}`); }) },
      ),
    };
  }

  lookup(path) {
    let n = this.fs.nodes.get(path);
    if (!n && this.fallback) {
      const data = this.fallback(path);
      if (data) { this.fs.writeFile(path, data); n = this.fs.nodes.get(path); }
    }
    return n;
  }

  // Runs the module's _start; returns its exit status.
  start(instance) {
    this.memory = instance.exports.memory;
    try {
      instance.exports._start();
      return 0;
    } catch (e) {
      if (e instanceof Exit) return e.code;
      throw e;
    } finally {
      // flush any partial UTF-8 sequence held by the decoders
      if (!this.rawOut) { this.emit(1, new Uint8Array()); this.emit(2, new Uint8Array()); }
    }
  }
}

// Compiles and runs a module (bytes, or an already compiled
// WebAssembly.Module); resolves to { code, fs }. A trap (pat's runtime
// aborting) rejects with the WebAssembly.RuntimeError.
export async function runPat(wasm, opts = {}) {
  const host = new PatHost(opts);
  const module = wasm instanceof WebAssembly.Module ? wasm : await WebAssembly.compile(wasm);
  const instance = await WebAssembly.instantiate(module, host.imports());
  return { code: host.start(instance), fs: host.fs };
}
