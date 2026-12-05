# pat for highlight.js

`pat.js` is a [highlight.js](https://highlightjs.org) language definition
for pat: keywords, the lowercase built-in types, literals (`true`,
`false`, `none`, `None`), strings and f-strings, chars, numbers
(`0xFF`, `1_000`), comments, decorators, and the names declared by
`def`, `class`, `enum`, `trait`, `operator` and an extern block's `fn`
(`fn` is an identifier outside type positions and extern blocks).

In Node (or a bundler):

```js
const hljs = require('highlight.js/lib/core');
hljs.registerLanguage('pat', require('./pat.js'));
hljs.highlight(source, { language: 'pat' }).value;
```

In a page, load it after highlight.js: it registers itself with the
global `hljs`, and ` ```pat ` blocks are colored by `hljs.highlightAll()`.

Checked against highlight.js 11.10: every example in `examples/` is
colored, and auto-detection picks pat over Python for each of them.
