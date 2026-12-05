/*
Language: pat
Description: pat — Python's readability, Rust's ownership, Go's concurrency.
Category: common
*/

/**
 * The highlight.js definition of pat. Register it with
 * `hljs.registerLanguage('pat', pat)`; it also works as a browser
 * script (it registers itself when a global `hljs` exists).
 *
 * @param {object} hljs the highlight.js instance
 * @returns {object} the language definition
 */
function pat(hljs) {
  const KEYWORDS = {
    keyword: [
      'and', 'as', 'assert', 'async', 'await', 'break', 'case', 'class',
      'continue', 'def', 'del', 'elif', 'else', 'enum', 'except', 'export',
      'extern', 'finally', 'for', 'from', 'if', 'import', 'in',
      'lambda', 'match', 'move', 'not', 'operator', 'or', 'own', 'panic',
      'pass', 'raise', 'ref', 'return', 'spawn', 'throws', 'trait', 'try',
      'unsafe', 'var', 'while', 'with', 'yield',
    ],
    literal: ['true', 'false', 'none', 'None'],
    // the built-in types are lowercase (spec/style.md, Names)
    type: [
      'int', 'float', 'bool', 'char', 'str', 'list', 'dict', 'set', 'tuple',
      'range', 'ptr', 'type', 'Option', 'Result', 'Future', 'Task',
      'Iterable', 'Arc', 'Rc', 'Mutex', 'RwLock', 'File', 'Conn', 'Listener',
    ],
    built_in: [
      'print', 'eprint', 'len', 'block_on', 'gather', 'sleep', 'spawn_blocking', 'par_map',
      'http_get', 'connect', 'listen', 'read_file', 'write_file', 'open',
      'argv', 'Some', 'Ok', 'Err', 'self',
    ],
  };

  const NUMBER = {
    className: 'number',
    relevance: 0,
    variants: [
      { begin: /\b0[xX][0-9a-fA-F_]+\b/ },
      { begin: /\b0[bB][01_]+\b/ },
      { begin: /\b0[oO][0-7_]+\b/ },
      { begin: /\b\d[\d_]*(\.[\d_]+)?([eE][+-]?\d[\d_]*)?\b/ },
    ],
  };

  const SUBST = {
    className: 'subst',
    begin: /\{/,
    end: /\}/,
    keywords: KEYWORDS,
  };

  const STRING = {
    className: 'string',
    variants: [
      { begin: /[fF]"""/, end: /"""/, contains: [hljs.BACKSLASH_ESCAPE, SUBST] },
      { begin: /"""/, end: /"""/, contains: [hljs.BACKSLASH_ESCAPE] },
      { begin: /'''/, end: /'''/, contains: [hljs.BACKSLASH_ESCAPE] },
      { begin: /[fF]"/, end: /"/, contains: [hljs.BACKSLASH_ESCAPE, SUBST] },
      { begin: /[rR]"/, end: /"/ },
      { begin: /"/, end: /"/, contains: [hljs.BACKSLASH_ESCAPE] },
      // a char: 'a', '\n'
      { begin: /'/, end: /'/, contains: [hljs.BACKSLASH_ESCAPE] },
    ],
  };
  SUBST.contains = [STRING, NUMBER];

  return {
    name: 'pat',
    aliases: ['pat'],
    keywords: KEYWORDS,
    illegal: /(<\/|\?>)/,
    contains: [
      hljs.HASH_COMMENT_MODE,
      STRING,
      NUMBER,
      { className: 'meta', begin: /^[\t ]*@\w+/, end: /$|(?=\()/ },
      {
        // def / class / enum / trait names
        match: [/\b(?:def|class|enum|trait)\s+/, /[A-Za-z_]\w*/],
        scope: { 2: 'title' },
      },
      {
        // an extern block's `fn name(...)` (`fn` is reserved only there
        // and where a type is expected: elsewhere it is an identifier)
        match: [/^[\t ]*fn\s+/, /[A-Za-z_]\w*(?=\s*\()/],
        scope: { 1: 'keyword', 2: 'title' },
      },
      // a function type: `fn(int) -> int`
      { match: /(?<![.\w]|\bdef\s)fn(?=\s*\()/, scope: 'keyword' },
      {
        // operator +(self, other: T)
        match: [/\boperator\s*/, /(\[\]|\*\*|<<|>>|<=|>=|==|!=|[-+*\/%^&|<>~])/],
        scope: { 2: 'title' },
      },
      { className: 'operator', begin: /\.\.|->|\?/, relevance: 0 },
    ],
  };
}

if (typeof module !== 'undefined' && module.exports) {
  module.exports = pat;
} else if (typeof hljs !== 'undefined') {
  hljs.registerLanguage('pat', pat);
}
