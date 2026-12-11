# names: yaml_loads yaml_loads_all yaml_dumps
# calls: json crypto
"""std.yaml: YAML text read into a `Json` value, as configuration files are read.

`yaml_loads(text)` reads a stream of one document, `yaml_loads_all(text)`
every document of a stream, `yaml_dumps(v)` writes a value as block YAML
that both read back. The value is std.json's `Json`, so YAML and JSON
share their accessors.

The syntax is YAML 1.2's: block mappings and sequences, flow collections,
plain, quoted and block scalars, comments, documents and directives,
anchors, aliases and tags; and PyYAML's merge key `<<`. Plain scalars
are typed by YAML 1.2's core schema (`null`, `true`, `12`, `0x1f`,
`0o17`, `1e3`, `.inf`); `pyyaml = true` types them as PyYAML's
`safe_load` does (YAML 1.1: `yes`, `on`, `1_000`, `017`, `1:30`, a float
needing its dot). A mapping's key is held as text: a key that reads as
another scalar is written as `json.dumps` writes a key (`1`, `true`,
`null`, `1.5`); a sequence or a mapping as a key is refused. Errors are
`ValueError`s naming what was found, with the line and column (from 1).
Pure pat: the same results in the interpreter and every compiled mode.
"""

YAML_STREAM_START = 1
YAML_STREAM_END = 2
YAML_DIRECTIVE = 3
YAML_DOC_START = 4
YAML_DOC_END = 5
YAML_BLOCK_SEQ_START = 6
YAML_BLOCK_MAP_START = 7
YAML_BLOCK_END = 8
YAML_FLOW_SEQ_START = 9
YAML_FLOW_SEQ_END = 10
YAML_FLOW_MAP_START = 11
YAML_FLOW_MAP_END = 12
YAML_BLOCK_ENTRY = 13
YAML_FLOW_ENTRY = 14
YAML_KEY = 15
YAML_VALUE = 16
YAML_ALIAS = 17
YAML_ANCHOR = 18
YAML_TAG = 19
YAML_SCALAR = 20

YAML_PLAIN = 0
YAML_SINGLE = 1
YAML_DOUBLE = 2
YAML_LITERAL = 3
YAML_FOLDED = 4

YAML_MAX_DEPTH = 512
# the nodes aliases may copy in a document: 10,000 plus 100 a node of
# its own (a "billion laughs" text fails at once)
YAML_ALIAS_BASE = 10000
YAML_ALIAS_PER_NODE = 100
YAML_CORE = "tag:yaml.org,2002:"

def yaml_token_name(kind: int) -> str:
    """A token's name in an error, as PyYAML names it.

    kind: the token's kind.
    returns: the name.
    """
    if kind == YAML_STREAM_START:
        return "<stream start>"
    if kind == YAML_STREAM_END:
        return "<stream end>"
    if kind == YAML_DIRECTIVE:
        return "<directive>"
    if kind == YAML_DOC_START:
        return "<document start>"
    if kind == YAML_DOC_END:
        return "<document end>"
    if kind == YAML_BLOCK_SEQ_START:
        return "<block sequence start>"
    if kind == YAML_BLOCK_MAP_START:
        return "<block mapping start>"
    if kind == YAML_BLOCK_END:
        return "<block end>"
    if kind == YAML_FLOW_SEQ_START:
        return "'['"
    if kind == YAML_FLOW_SEQ_END:
        return "']'"
    if kind == YAML_FLOW_MAP_START:
        return "'{'"
    if kind == YAML_FLOW_MAP_END:
        return "'}'"
    if kind == YAML_BLOCK_ENTRY:
        return "'-'"
    if kind == YAML_FLOW_ENTRY:
        return "','"
    if kind == YAML_KEY:
        return "'?'"
    if kind == YAML_VALUE:
        return "':'"
    if kind == YAML_ALIAS:
        return "<alias>"
    if kind == YAML_ANCHOR:
        return "<anchor>"
    if kind == YAML_TAG:
        return "<tag>"
    return "<scalar>"

def yaml_blank(c: int) -> bool:
    """Whether a byte ends a token: a space, a tab, a line break or the end (-1).

    c: the byte, -1 past the end.
    returns: it.
    """
    return c == 32 or c == 9 or c == 10 or c == 13 or c == -1

def yaml_flow_indicator(c: int) -> bool:
    """Whether a byte is one of `,[]{}`.

    c: the byte.
    returns: it.
    """
    return c == 44 or c == 91 or c == 93 or c == 123 or c == 125

def yaml_hex(c: int) -> int:
    """A hex digit's value.

    c: the byte.
    returns: it, -1 when it is not a hex digit.
    """
    if c >= 48 and c <= 57:
        return c - 48
    if c >= 97 and c <= 102:
        return c - 87
    if c >= 65 and c <= 70:
        return c - 55
    return -1

class YamlScanner:
    """The tokens of a YAML text, made as the parser asks for them
    (PyYAML's scanner, on YAML 1.2's rules).

    A token waiting in the queue has its kind, line, column, style and
    two texts in the lists of the same index; `head` is the next one to
    give. A simple key (a key without `?`) is noted where it may start,
    per flow level, and its KEY token inserted when its `:` comes.

    text: the text.
    n: its length in bytes.
    pos: the byte offset of the cursor.
    line: the cursor's line, from 0.
    col: the cursor's column in characters, from 0.
    kinds: the queued tokens' kinds.
    lines: their lines.
    cols: their columns.
    styles: a scalar's style, a directive's kind.
    vals: a scalar's text, an anchor's or alias' name, a tag's handle, a directive's name or handle.
    vals2: a tag's suffix, a directive's version or prefix.
    head: the next token of the queue.
    taken: the tokens given so far.
    done: the stream's end is queued.
    flow_level: the flow collections open.
    indent: the current block indentation (-1 at the top).
    indents: the enclosing ones.
    allow_simple_key: whether a simple key may start here.
    json_like: the last token was a quoted scalar or a flow collection's end (a `:` right after it is a value).
    lead_spaces: the spaces starting the line a plain scalar continued to.
    tab_before: a tab separates the next token from what precedes it on its line.
    sk_possible: per flow level, whether a simple key may be pending.
    sk_token: its token's number.
    sk_required: whether a `:` must come (a key at the block indentation).
    sk_pos: its byte offset.
    sk_line: its line.
    sk_col: its column.
    sk_tab: a tab precedes it on its line.
    """
    text: str
    n: int
    pos: int
    line: int
    col: int
    kinds: list[int]
    lines: list[int]
    cols: list[int]
    styles: list[int]
    vals: list[str]
    vals2: list[str]
    head: int
    taken: int
    done: bool
    flow_level: int
    indent: int
    indents: list[int]
    allow_simple_key: bool
    json_like: bool
    lead_spaces: int
    tab_before: bool
    sk_possible: list[bool]
    sk_token: list[int]
    sk_required: list[bool]
    sk_pos: list[int]
    sk_line: list[int]
    sk_col: list[int]
    sk_tab: list[bool]

    def at(self, k: int) -> int:
        """The byte k after the cursor.

        k: the distance.
        returns: it, -1 past the end.
        """
        var i = self.pos + k
        if i >= self.n:
            return -1
        return int(self.text.byte(i))

    def fail(self, msg: str, line: int, col: int) throws ValueError:
        """Raise the error at a place.

        msg: what was found.
        line: the line, from 0.
        col: the column, from 0.
        throws ValueError: always.
        """
        raise ValueError(f"{msg}: line {line + 1} column {col + 1}")

    def forward(var self, k: int):
        """Move the cursor over k bytes of one line.

        k: the bytes.
        """
        for i in range(k):
            if int(self.text.byte(self.pos)) & 192 != 128:
                self.col += 1
            self.pos += 1

    def line_break(var self) -> bool:
        """Move over a line break (`\\n`, `\\r\\n` or `\\r`) at the cursor.

        returns: whether there was one.
        """
        var c = self.at(0)
        if c == 13:
            if self.at(1) == 10:
                self.pos += 2
            else:
                self.pos += 1
        elif c == 10:
            self.pos += 1
        else:
            return false
        self.line += 1
        self.col = 0
        return true

    def doc_marker(self, c: int) -> bool:
        """Whether `---` or `...` starts the line at the cursor.

        c: `-` or `.`.
        returns: it.
        """
        return (
            self.col == 0
            and self.at(0) == c
            and self.at(1) == c
            and self.at(2) == c
            and yaml_blank(self.at(3))
        )

    def add(var self, kind: int, line: int, col: int, style: int, val: str, val2: str):
        """Queue a token.

        kind: its kind.
        line: its line.
        col: its column.
        style: its style.
        val: its first text.
        val2: its second text.
        """
        self.kinds.append(kind)
        self.lines.append(line)
        self.cols.append(col)
        self.styles.append(style)
        self.vals.append(val)
        self.vals2.append(val2)

    def insert(var self, at: int, kind: int, line: int, col: int):
        """Insert a token without texts into the queue.

        at: its place in the queue's lists.
        kind: its kind.
        line: its line.
        col: its column.
        """
        self.kinds.insert(at, kind)
        self.lines.insert(at, line)
        self.cols.insert(at, col)
        self.styles.insert(at, 0)
        self.vals.insert(at, "")
        self.vals2.insert(at, "")

    def peek_kind(var self) -> int throws ValueError:
        """The next token's kind, scanning as far as it is known.

        returns: it.
        throws ValueError: the text is not YAML.
        """
        while self.need_more():
            self.fetch_more()
        return self.kinds[self.head]

    def advance(var self):
        """Give the next token (its fields are read before)."""
        self.head += 1
        self.taken += 1
        if self.head == len(self.kinds):
            self.kinds.clear()
            self.lines.clear()
            self.cols.clear()
            self.styles.clear()
            self.vals.clear()
            self.vals2.clear()
            self.head = 0

    def need_more(var self) -> bool throws ValueError:
        """Whether the next token is not settled yet (a simple key may still be inserted before it).

        returns: it.
        throws ValueError: a required key without its `:`.
        """
        if self.done:
            return false
        if self.head >= len(self.kinds):
            return true
        self.stale_keys()
        return self.next_key_number() == self.taken

    def next_key_number(self) -> int:
        """The number of the first token a pending simple key would come before.

        returns: it, -1 when no key is pending.
        """
        var best = -1
        for i in range(len(self.sk_possible)):
            if self.sk_possible[i] and (best < 0 or self.sk_token[i] < best):
                best = self.sk_token[i]
        return best

    def stale_keys(var self) throws ValueError:
        """Drop the pending simple keys the cursor has left behind (another line, 1024 bytes).

        throws ValueError: a required one.
        """
        for i in range(len(self.sk_possible)):
            if (
                self.sk_possible[i]
                and (self.sk_line[i] != self.line or self.pos - self.sk_pos[i] > 1024)
            ):
                if self.sk_required[i]:
                    self.fail(
                        "while scanning a simple key, could not find expected ':'",
                        self.sk_line[i],
                        self.sk_col[i],
                    )
                self.sk_possible[i] = false

    def save_key(var self) throws ValueError:
        """Note that a simple key may start at the cursor.

        throws ValueError: a required key pending at this level.
        """
        if self.allow_simple_key:
            self.remove_key()
            var f = self.flow_level
            self.sk_possible[f] = true
            self.sk_token[f] = self.taken + len(self.kinds) - self.head
            self.sk_required[f] = self.flow_level == 0 and self.indent == self.col
            self.sk_pos[f] = self.pos
            self.sk_line[f] = self.line
            self.sk_col[f] = self.col
            self.sk_tab[f] = self.tab_before

    def remove_key(var self) throws ValueError:
        """Forget the pending simple key of the current level.

        throws ValueError: it was required.
        """
        var f = self.flow_level
        if self.sk_possible[f] and self.sk_required[f]:
            self.fail(
                "while scanning a simple key, could not find expected ':'",
                self.sk_line[f],
                self.sk_col[f],
            )
        self.sk_possible[f] = false

    def unwind(var self, column: int):
        """Close the block collections indented deeper than a column.

        column: the column.
        """
        if self.flow_level > 0:
            return
        while self.indent > column:
            self.indent = self.indents.pop().unwrap()
            self.add(YAML_BLOCK_END, self.line, self.col, 0, "", "")

    def tab_check(self, tab: bool) throws ValueError:
        """Refuse a block collection opened after a tab on its line (a tab used as indentation).

        tab: a tab precedes the collection's first token on its line.
        throws ValueError: when it does.
        """
        if tab:
            self.fail(
                "found a tab character where an indentation space is expected",
                self.line,
                self.col,
            )

    def add_indent(var self, column: int) -> bool:
        """Open a block collection at a column deeper than the current one.

        column: the column.
        returns: whether it opened.
        """
        if self.indent < column:
            self.indents.append(self.indent)
            self.indent = column
            return true
        return false

    def skip_to_token(var self) throws ValueError:
        """Move over blanks, comments and line breaks to the next token.

        throws ValueError: a tab in a block line's indentation.
        """
        if self.pos == 0 and self.at(0) == 239 and self.at(1) == 187 and self.at(2) == 191:
            self.pos = 3
        self.tab_before = false
        while true:
            var lead = -1
            if self.col == 0:
                lead = 0
            while true:
                var c = self.at(0)
                if c == 32:
                    if lead >= 0 and not self.tab_before:
                        lead += 1
                    self.pos += 1
                    self.col += 1
                elif c == 9:
                    self.tab_before = true
                    self.pos += 1
                    self.col += 1
                else:
                    break
            if (
                self.at(0) == 35
                and (self.pos == 0 or yaml_blank(int(self.text.byte(self.pos - 1))))
            ):
                while not yaml_blank(self.at(0)) or self.at(0) == 32 or self.at(0) == 9:
                    self.forward(1)
            if self.line_break():
                if self.flow_level == 0:
                    self.allow_simple_key = true
                self.tab_before = false
                continue
            if lead >= 0 and self.at(0) != -1 and lead <= self.indent:
                var c2 = self.at(0)
                if self.flow_level > 0 and c2 != 93 and c2 != 125:
                    self.fail(
                        "found a flow collection's line indented less than the block it is in",
                        self.line,
                        self.col,
                    )
                if self.tab_before and self.flow_level == 0:
                    self.fail(
                        "found a tab character where an indentation space is expected",
                        self.line,
                        lead,
                    )
            return

    def fetch_more(var self) throws ValueError:
        """Scan the next token into the queue.

        throws ValueError: the text is not YAML.
        """
        self.skip_to_token()
        self.stale_keys()
        self.unwind(self.col)
        var jl = self.json_like
        self.json_like = false
        var c = self.at(0)
        var flow = self.flow_level > 0
        if c == -1:
            self.unwind(-1)
            self.remove_key()
            self.allow_simple_key = false
            self.add(YAML_STREAM_END, self.line, self.col, 0, "", "")
            self.done = true
            return
        if self.col == 0:
            if c == 37:
                self.fetch_directive()
                return
            if c == 45 and self.doc_marker(45):
                self.fetch_doc_marker(YAML_DOC_START)
                return
            if c == 46 and self.doc_marker(46):
                self.fetch_doc_marker(YAML_DOC_END)
                return
        if c == 91 or c == 123:
            self.save_key()
            self.flow_level += 1
            if len(self.sk_possible) <= self.flow_level:
                self.sk_possible.append(false)
                self.sk_token.append(0)
                self.sk_required.append(false)
                self.sk_pos.append(0)
                self.sk_line.append(0)
                self.sk_col.append(0)
                self.sk_tab.append(false)
            self.sk_possible[self.flow_level] = false
            self.allow_simple_key = true
            if c == 91:
                self.add(YAML_FLOW_SEQ_START, self.line, self.col, 0, "", "")
            else:
                self.add(YAML_FLOW_MAP_START, self.line, self.col, 0, "", "")
            self.forward(1)
            return
        if c == 93 or c == 125:
            self.remove_key()
            if self.flow_level > 0:
                self.flow_level -= 1
            self.allow_simple_key = false
            if c == 93:
                self.add(YAML_FLOW_SEQ_END, self.line, self.col, 0, "", "")
            else:
                self.add(YAML_FLOW_MAP_END, self.line, self.col, 0, "", "")
            self.forward(1)
            self.json_like = true
            return
        if c == 44:
            self.allow_simple_key = true
            self.remove_key()
            self.add(YAML_FLOW_ENTRY, self.line, self.col, 0, "", "")
            self.forward(1)
            return
        var d = self.at(1)
        if c == 45 and yaml_blank(d):
            if not flow:
                if not self.allow_simple_key:
                    self.fail("sequence entries are not allowed here", self.line, self.col)
                if self.add_indent(self.col):
                    self.tab_check(self.tab_before)
                    self.add(YAML_BLOCK_SEQ_START, self.line, self.col, 0, "", "")
            self.allow_simple_key = true
            self.remove_key()
            self.add(YAML_BLOCK_ENTRY, self.line, self.col, 0, "", "")
            self.forward(1)
            return
        if c == 63 and (yaml_blank(d) or (flow and yaml_flow_indicator(d))):
            if not flow:
                if not self.allow_simple_key:
                    self.fail("mapping keys are not allowed here", self.line, self.col)
                if self.add_indent(self.col):
                    self.tab_check(self.tab_before)
                    self.add(YAML_BLOCK_MAP_START, self.line, self.col, 0, "", "")
            self.allow_simple_key = not flow
            self.remove_key()
            self.add(YAML_KEY, self.line, self.col, 0, "", "")
            self.forward(1)
            return
        if c == 58 and (yaml_blank(d) or (flow and (yaml_flow_indicator(d) or jl))):
            self.fetch_value()
            return
        if c == 42 or c == 38:
            self.save_key()
            self.allow_simple_key = false
            var line = self.line
            var col = self.col
            self.forward(1)
            var start = self.pos
            while not yaml_blank(self.at(0)) and not yaml_flow_indicator(self.at(0)):
                self.forward(1)
            if self.pos == start:
                if c == 42:
                    self.fail(
                        "while scanning an alias, expected an alias name",
                        self.line,
                        self.col,
                    )
                self.fail("while scanning an anchor, expected an anchor name", self.line, self.col)
            var kind = YAML_ANCHOR
            if c == 42:
                kind = YAML_ALIAS
            self.add(kind, line, col, 0, self.text.byte_slice(start, self.pos), "")
            return
        if c == 33:
            self.save_key()
            self.allow_simple_key = false
            self.fetch_tag()
            return
        if (c == 124 or c == 62) and not flow:
            self.allow_simple_key = true
            self.remove_key()
            var line = self.line
            var col = self.col
            var style = YAML_LITERAL
            if c == 62:
                style = YAML_FOLDED
            var v = self.scan_block_scalar(c == 62)
            self.add(YAML_SCALAR, line, col, style, v, "")
            return
        if c == 39 or c == 34:
            self.save_key()
            self.allow_simple_key = false
            var line = self.line
            var col = self.col
            var v = self.scan_quoted(c == 34)
            var style = YAML_SINGLE
            if c == 34:
                style = YAML_DOUBLE
            self.add(YAML_SCALAR, line, col, style, v, "")
            self.json_like = true
            return
        if self.plain_start(c, d):
            self.save_key()
            self.allow_simple_key = false
            var line = self.line
            var col = self.col
            var v = self.scan_plain()
            self.add(YAML_SCALAR, line, col, YAML_PLAIN, v, "")
            return
        var shown = "'\\t'"
        if c != 9:
            shown = "'" + self.text.byte_slice(self.pos, self.pos + 1) + "'"
            if c >= 128:
                var w = 2
                if c >= 240:
                    w = 4
                elif c >= 224:
                    w = 3
                shown = "'" + self.text.byte_slice(self.pos, self.pos + w) + "'"
        self.fail(f"found character {shown} that cannot start any token", self.line, self.col)

    def plain_start(self, c: int, d: int) -> bool:
        """Whether a plain scalar starts at the cursor.

        c: the byte there.
        d: the byte after it.
        returns: it.
        """
        if yaml_blank(c):
            return false
        if c == 45 or c == 63 or c == 58:
            return not yaml_blank(d) and not (self.flow_level > 0 and yaml_flow_indicator(d))
        if yaml_flow_indicator(c):
            return false
        return not (c == 35 or c == 38 or c == 42 or c == 33 or c == 124 or c == 62 or c == 39 or c == 34 or c == 37 or c == 64 or c == 96)

    def fetch_value(var self) throws ValueError:
        """A `:`: the KEY of the pending simple key inserted before it.

        throws ValueError: a value where no key can be.
        """
        var f = self.flow_level
        if self.sk_possible[f]:
            var at = self.sk_token[f] - self.taken + self.head
            self.insert(at, YAML_KEY, self.sk_line[f], self.sk_col[f])
            if f == 0 and self.add_indent(self.sk_col[f]):
                self.tab_check(self.sk_tab[f])
                self.insert(at, YAML_BLOCK_MAP_START, self.sk_line[f], self.sk_col[f])
            self.sk_possible[f] = false
            self.allow_simple_key = false
        else:
            if f == 0:
                if not self.allow_simple_key:
                    self.fail("mapping values are not allowed here", self.line, self.col)
                if self.add_indent(self.col):
                    self.tab_check(self.tab_before)
                    self.add(YAML_BLOCK_MAP_START, self.line, self.col, 0, "", "")
            self.allow_simple_key = f == 0
            self.remove_key()
        self.add(YAML_VALUE, self.line, self.col, 0, "", "")
        self.forward(1)

    def fetch_doc_marker(var self, kind: int) throws ValueError:
        """A `---` or a `...`.

        kind: YAML_DOC_START or YAML_DOC_END.
        throws ValueError: a required key pending.
        """
        self.unwind(-1)
        self.remove_key()
        self.allow_simple_key = false
        self.add(kind, self.line, self.col, 0, "", "")
        self.forward(3)
        if kind == YAML_DOC_END:
            var k = 0
            while self.at(k) == 32 or self.at(k) == 9:
                k += 1
            var c = self.at(k)
            if not (c == -1 or c == 10 or c == 13 or (c == 35 and k > 0)):
                self.fail(
                    "expected a comment or a line break after a document end marker",
                    self.line,
                    self.col + k,
                )

    def skip_line_end(var self) throws ValueError:
        """Blanks and a comment up to the end of the line (after a directive or a block scalar's header).

        throws ValueError: anything else there.
        """
        while self.at(0) == 32 or self.at(0) == 9:
            self.forward(1)
        if self.at(0) == 35:
            while not yaml_blank(self.at(0)) or self.at(0) == 32 or self.at(0) == 9:
                self.forward(1)
        if self.at(0) != -1 and not self.line_break():
            self.fail("expected a comment or a line break", self.line, self.col)

    def word(var self) -> str:
        """The text up to the next blank.

        returns: it.
        """
        var start = self.pos
        while not yaml_blank(self.at(0)):
            self.forward(1)
        return self.text.byte_slice(start, self.pos)

    def fetch_directive(var self) throws ValueError:
        """A `%` directive: `%YAML`, `%TAG`, or a reserved one (skipped).

        throws ValueError: a malformed one.
        """
        self.unwind(-1)
        self.remove_key()
        self.allow_simple_key = false
        var line = self.line
        var col = self.col
        self.forward(1)
        var name = self.word()
        if name == "":
            self.fail("while scanning a directive, expected a directive name", self.line, self.col)
        while self.at(0) == 32 or self.at(0) == 9:
            self.forward(1)
        if name == "YAML":
            var v = self.word()
            var dot = v.find(".")
            if (
                dot <= 0
                or dot == v.byte_len() - 1
                or v.byte_slice(0, dot).parse_int().is_none()
                or v.byte_slice(dot + 1, v.byte_len()).parse_int().is_none()
            ):
                self.fail(
                    "while scanning a directive, expected a version number such as 1.2",
                    line,
                    col,
                )
            self.add(YAML_DIRECTIVE, line, col, 0, name, v)
        elif name == "TAG":
            var handle = self.word()
            while self.at(0) == 32 or self.at(0) == 9:
                self.forward(1)
            var prefix = self.word()
            if (
                handle == ""
                or handle.byte(0) != uint8(33)
                or handle.byte(-1) != uint8(33)
                or prefix == ""
            ):
                self.fail(
                    "while scanning a directive, expected a tag handle and a prefix",
                    line,
                    col,
                )
            self.add(YAML_DIRECTIVE, line, col, 1, handle, prefix)
        else:
            while not yaml_blank(self.at(0)) or self.at(0) == 32 or self.at(0) == 9:
                self.forward(1)
        self.skip_line_end()

    def tag_text(self, s: str, line: int, col: int) -> str throws ValueError:
        """A tag's suffix with its `%XX` escapes decoded.

        s: the suffix as written.
        line: the tag's line, from 0.
        col: its column, from 0.
        returns: the text.
        throws ValueError: escaped bytes that are not UTF-8.
        """
        match yaml_uri_decode(s):
            case Some(t):
                return t
            case None:
                self.fail(
                    "while scanning a tag, expected %-escapes of UTF-8 bytes (write `%C3%A9` for `é`)",
                    line,
                    col,
                )
        return ""

    def fetch_tag(var self) throws ValueError:
        """A tag: `!<verbatim>`, `!` alone, `!suffix`, `!!suffix` or `!handle!suffix`.

        throws ValueError: a malformed one.
        """
        var line = self.line
        var col = self.col
        self.forward(1)
        var handle = ""
        var suffix = ""
        if self.at(0) == 60:
            self.forward(1)
            var start = self.pos
            while self.at(0) != 62:
                if yaml_blank(self.at(0)):
                    self.fail("while scanning a tag, expected '>'", self.line, self.col)
                self.forward(1)
            suffix = self.tag_text(self.text.byte_slice(start, self.pos), line, col)
            self.forward(1)
        elif yaml_blank(self.at(0)) or yaml_flow_indicator(self.at(0)):
            handle = "!"
        else:
            var start = self.pos
            var second = -1
            while not yaml_blank(self.at(0)) and not yaml_flow_indicator(self.at(0)):
                if self.at(0) == 33 and second < 0:
                    second = self.pos
                self.forward(1)
            if second >= 0:
                handle = "!" + self.text.byte_slice(start, second + 1)
                suffix = self.tag_text(self.text.byte_slice(second + 1, self.pos), line, col)
            else:
                handle = "!"
                suffix = self.tag_text(self.text.byte_slice(start, self.pos), line, col)
            if suffix == "":
                self.fail("while scanning a tag, expected a tag suffix", line, col)
        if (
            not yaml_blank(self.at(0))
            and not (self.flow_level > 0 and yaml_flow_indicator(self.at(0)))
        ):
            self.fail("while scanning a tag, expected ' '", self.line, self.col)
        self.add(YAML_TAG, line, col, 0, handle, suffix)

    def scan_block_scalar(var self, folded: bool) -> str throws ValueError:
        """A literal (`|`) or folded (`>`) scalar at its indicator.

        folded: `>`.
        returns: its text.
        throws ValueError: a malformed header, or a leading empty line more indented than the text.
        """
        self.forward(1)
        # the header: a chomping indicator and an indentation indicator, in either order
        var chomp = 0
        var increment = 0
        var c = self.at(0)
        if c == 43 or c == 45:
            chomp = 1
            if c == 45:
                chomp = -1
            self.forward(1)
            c = self.at(0)
            if c >= 48 and c <= 57:
                if c == 48:
                    self.fail(
                        "expected indentation indicator in the range 1-9, but found 0",
                        self.line,
                        self.col,
                    )
                increment = c - 48
                self.forward(1)
        elif c >= 48 and c <= 57:
            if c == 48:
                self.fail(
                    "expected indentation indicator in the range 1-9, but found 0",
                    self.line,
                    self.col,
                )
            increment = c - 48
            self.forward(1)
            c = self.at(0)
            if c == 43 or c == 45:
                chomp = 1
                if c == 45:
                    chomp = -1
                self.forward(1)
        if not yaml_blank(self.at(0)) and self.at(0) != 35:
            self.fail(
                "while scanning a block scalar, expected chomping or indentation indicators",
                self.line,
                self.col,
            )
        if self.at(0) == 35 and self.pos > 0 and not yaml_blank(self.at(-1)):
            self.fail(
                "while scanning a block scalar, expected a comment or a line break",
                self.line,
                self.col,
            )
        self.skip_line_end()
        var min_indent = self.indent + 1
        var indent = 0
        var breaks = 0
        if increment == 0:
            # the first text line's indentation; no empty line before it may hold more spaces
            var blank_max = 0
            while true:
                while self.at(0) == 32:
                    self.pos += 1
                    self.col += 1
                if self.at(0) == 10 or self.at(0) == 13 or (self.at(0) == -1 and self.col > 0):
                    if self.col > blank_max:
                        blank_max = self.col
                    if self.at(0) == -1:
                        breaks += 1
                        break
                    self.line_break()
                    breaks += 1
                    continue
                break
            if self.at(0) == 9 and self.col < min_indent:
                self.fail(
                    "found a tab character where an indentation space is expected",
                    self.line,
                    self.col,
                )
            indent = self.col
            if self.at(0) == -1:
                if blank_max > indent:
                    indent = blank_max
            elif blank_max > indent and indent >= min_indent:
                self.fail(
                    "while scanning a block scalar, found a leading empty line with more spaces than the first text line",
                    self.line,
                    self.col,
                )
            if indent < min_indent:
                indent = min_indent
        else:
            if self.indent >= 0:
                indent = self.indent + increment
            else:
                indent = increment
            breaks = self.block_breaks(indent)
        var parts: list[str] = []
        var line_break = false
        while (
            self.col == indent
            and self.at(0) != -1
            and not (indent == 0 and (self.doc_marker(45) or self.doc_marker(46)))
        ):
            if breaks > 0:
                parts.append("\n" * breaks)
            var leading_text = self.at(0) != 32 and self.at(0) != 9
            var start = self.pos
            while true:
                var b = self.at(0)
                if b == 10 or b == 13 or b == -1:
                    break
                if b & 192 != 128:
                    self.col += 1
                self.pos += 1
            parts.append(self.text.byte_slice(start, self.pos))
            # the end of the text ends the last line as a line break would (YAML 1.2)
            line_break = true
            if not self.line_break():
                breaks = 0
                break
            breaks = self.block_breaks(indent)
            if (
                self.col == indent
                and self.at(0) != -1
                and not (indent == 0 and (self.doc_marker(45) or self.doc_marker(46)))
            ):
                if folded and leading_text and self.at(0) != 32 and self.at(0) != 9:
                    if breaks == 0:
                        parts.append(" ")
                else:
                    parts.append("\n")
            else:
                break
        if chomp != -1 and line_break:
            parts.append("\n")
        if chomp == 1 and breaks > 0:
            parts.append("\n" * breaks)
        return "".join(parts)

    def block_breaks(var self, indent: int) -> int:
        """The empty lines inside a block scalar: spaces up to its indentation, then line breaks.

        indent: the content's indentation.
        returns: the line breaks read.
        """
        var breaks = 0
        while true:
            var fresh = self.col == 0
            while self.col < indent and self.at(0) == 32:
                self.pos += 1
                self.col += 1
            if self.at(0) == 10 or self.at(0) == 13:
                self.line_break()
                breaks += 1
                continue
            if self.at(0) == -1 and fresh and self.col > 0:
                breaks += 1
            return breaks

    def scan_quoted(var self, double: bool) -> str throws ValueError:
        """A single- or double-quoted scalar at its opening quote.

        double: double-quoted.
        returns: its text.
        throws ValueError: an unterminated one, a bad escape, a document marker or too little indentation inside.
        """
        var line = self.line
        var col = self.col
        var q = 39
        if double:
            q = 34
        self.forward(1)
        var parts: list[str] = []
        while true:
            var run = self.pos
            while true:
                var c = self.at(0)
                if c == -1:
                    self.fail(
                        "while scanning a quoted scalar, found unexpected end of stream",
                        line,
                        col,
                    )
                if c == q:
                    if not double and self.at(1) == 39:
                        parts.append(self.text.byte_slice(run, self.pos))
                        parts.append("'")
                        self.pos += 2
                        self.col += 2
                        run = self.pos
                        continue
                    break
                if double and c == 92:
                    parts.append(self.text.byte_slice(run, self.pos))
                    var e = self.at(1)
                    if e == 10 or e == 13:
                        self.forward(1)
                        self.line_break()
                        self.quoted_breaks(parts, line, col)
                    else:
                        self.escape(parts)
                    run = self.pos
                    continue
                if c == 32 or c == 9 or c == 10 or c == 13:
                    break
                if c & 192 != 128:
                    self.col += 1
                self.pos += 1
            parts.append(self.text.byte_slice(run, self.pos))
            if self.at(0) == q:
                self.forward(1)
                return "".join(parts)
            var ws = self.pos
            while self.at(0) == 32 or self.at(0) == 9:
                self.forward(1)
            if self.at(0) == 10 or self.at(0) == 13:
                self.line_break()
                var n = self.quoted_breaks(parts, line, col)
                if n == 0:
                    parts.append(" ")
            elif self.at(0) != -1:
                parts.append(self.text.byte_slice(ws, self.pos))

    def quoted_breaks(var self, parts: var list[str], line: int, col: int) -> int throws ValueError:
        """After a line break in a quoted scalar: the empty lines (a `\\n` each) and the next line's indentation.

        parts: the scalar's pieces.
        line: the scalar's line, for errors.
        col: its column.
        returns: the empty lines.
        throws ValueError: a document marker, the end, or a line less indented than the scalar's node.
        """
        var n = 0
        while true:
            if self.doc_marker(45) or self.doc_marker(46):
                self.fail(
                    "while scanning a quoted scalar, found unexpected document separator",
                    self.line,
                    self.col,
                )
            var lead = 0
            while self.at(0) == 32:
                self.forward(1)
                lead += 1
            while self.at(0) == 32 or self.at(0) == 9:
                self.forward(1)
            if self.at(0) == 10 or self.at(0) == 13:
                self.line_break()
                parts.append("\n")
                n += 1
                continue
            if self.at(0) == -1:
                self.fail(
                    "while scanning a quoted scalar, found unexpected end of stream",
                    line,
                    col,
                )
            if lead <= self.indent:
                self.fail(
                    "while scanning a quoted scalar, found a line less indented than the scalar",
                    self.line,
                    self.col,
                )
            return n

    def escape(var self, parts: var list[str]) throws ValueError:
        """A double-quoted scalar's escape at its backslash.

        parts: the scalar's pieces.
        throws ValueError: an unknown escape or bad hex digits.
        """
        var e = self.at(1)
        var digits = 0
        var out = ""
        if e == 48:
            out = str(char(0))
        elif e == 97:
            out = str(char(7))
        elif e == 98:
            out = str(char(8))
        elif e == 116 or e == 9:
            out = "\t"
        elif e == 110:
            out = "\n"
        elif e == 118:
            out = str(char(11))
        elif e == 102:
            out = str(char(12))
        elif e == 114:
            out = "\r"
        elif e == 101:
            out = str(char(27))
        elif e == 32:
            out = " "
        elif e == 34:
            out = "\""
        elif e == 47:
            out = "/"
        elif e == 92:
            out = "\\"
        elif e == 78:
            out = str(char(133))
        elif e == 95:
            out = str(char(160))
        elif e == 76:
            out = str(char(8232))
        elif e == 80:
            out = str(char(8233))
        elif e == 120:
            digits = 2
        elif e == 117:
            digits = 4
        elif e == 85:
            digits = 8
        else:
            self.fail(
                "while parsing a quoted scalar, found unknown escape character",
                self.line,
                self.col + 1,
            )
        if digits == 0:
            parts.append(out)
            self.forward(2)
            return
        var cp = self.hex_digits(2, digits)
        self.forward(2 + digits)
        if cp >= 55296 and cp <= 56319 and digits == 4 and self.at(0) == 92 and self.at(1) == 117:
            var lo = self.hex_digits(2, 4)
            if lo >= 56320 and lo <= 57343:
                cp = 65536 + (cp - 55296) * 1024 + (lo - 56320)
                self.forward(6)
        if cp >= 55296 and cp <= 57343:
            cp = 65533
        if cp > 1114111:
            self.fail(
                "while parsing a quoted scalar, found an escape beyond U+10FFFF",
                self.line,
                self.col,
            )
        parts.append(str(char(cp)))

    def hex_digits(self, k: int, count: int) -> int throws ValueError:
        """Hex digits after the cursor.

        k: where they start, from the cursor.
        count: how many.
        returns: their value.
        throws ValueError: fewer.
        """
        var v = 0
        for i in range(count):
            var h = yaml_hex(self.at(k + i))
            if h < 0:
                self.fail(
                    f"while parsing a quoted scalar, expected escape sequence of {count} hexadecimal numbers",
                    self.line,
                    self.col + k + i,
                )
            v = v * 16 + h
        return v

    def scan_plain(var self) -> str throws ValueError:
        """A plain scalar: its lines up to `: `, ` #`, a flow indicator in a flow, or a less indented line.

        returns: its text, folded.
        throws ValueError: never (the next token decides).
        """
        var parts: list[str] = []
        var spaces = ""
        var indent = self.indent + 1
        var flow = self.flow_level > 0
        while true:
            if self.at(0) == 35:
                break
            var start = self.pos
            while true:
                var c = self.at(0)
                if c == 32 or c == 9 or c == 10 or c == 13 or c == -1:
                    break
                if c == 58:
                    var d = self.at(1)
                    if yaml_blank(d) or (flow and yaml_flow_indicator(d)):
                        break
                elif flow and yaml_flow_indicator(c):
                    break
                if c & 192 != 128:
                    self.col += 1
                self.pos += 1
            if self.pos == start:
                break
            self.allow_simple_key = false
            if spaces != "":
                parts.append(spaces)
            parts.append(self.text.byte_slice(start, self.pos))
            # the blanks after: in the line, or line breaks to a continuation line
            var ws = self.pos
            while self.at(0) == 32 or self.at(0) == 9:
                self.forward(1)
            var c = self.at(0)
            if c != 10 and c != 13:
                spaces = self.text.byte_slice(ws, self.pos)
                continue
            self.line_break()
            self.allow_simple_key = true
            var breaks = 0
            var stop = false
            while true:
                if self.doc_marker(45) or self.doc_marker(46):
                    stop = true
                    break
                self.lead_spaces = 0
                while self.at(0) == 32:
                    self.pos += 1
                    self.col += 1
                    self.lead_spaces += 1
                while self.at(0) == 32 or self.at(0) == 9:
                    self.forward(1)
                if self.at(0) == 10 or self.at(0) == 13:
                    self.line_break()
                    breaks += 1
                    continue
                break
            if stop or self.at(0) == 35 or self.at(0) == -1:
                break
            if not flow and self.lead_spaces < indent:
                break
            if flow and self.lead_spaces <= self.indent and self.at(0) != 93 and self.at(0) != 125:
                self.fail(
                    "found a flow collection's line indented less than the block it is in",
                    self.line,
                    self.col,
                )
            if breaks == 0:
                spaces = " "
            else:
                spaces = "\n" * breaks
        if len(parts) == 1:
            return parts[0]
        return "".join(parts)

def yaml_uri_decode(s: str) -> Option[str]:
    """A tag's text with its `%XX` escapes decoded, as UTF-8 bytes
    (`%C3%A9` is `é`).

    s: the text.
    returns: it, None when the escaped bytes are not UTF-8.
    """
    if s.find("%") < 0:
        return Some(s)
    var out: list[uint8] = []
    var i = 0
    var n = s.byte_len()
    while i < n:
        var b = s.byte(i)
        if b == uint8(37) and i + 2 < n:
            var h = yaml_hex(int(s.byte(i + 1)))
            var l = yaml_hex(int(s.byte(i + 2)))
            if h >= 0 and l >= 0:
                out.append(uint8(h * 16 + l))
                i += 3
                continue
        out.append(b)
        i += 1
    try:
        return Some(decode_utf8(out))
    except ValueError:
        return None

def yaml_scanner(text: str) -> YamlScanner:
    """A scanner at a text's start, its STREAM-START queued.

    text: the text.
    returns: it.
    """
    var s = YamlScanner(
        text,
        text.byte_len(),
        0,
        0,
        0,
        [],
        [],
        [],
        [],
        [],
        [],
        0,
        0,
        false,
        0,
        -1,
        [],
        true,
        false,
        0,
        false,
        [false],
        [0],
        [false],
        [0],
        [0],
        [0],
        [false],
    )
    s.add(YAML_STREAM_START, 0, 0, 0, "", "")
    return s

def yaml_digits(s: str, i: int, j: int, base: int) -> bool:
    """Whether the bytes from i to j are all digits of a base (and there is one).

    s: the text.
    i: the first byte.
    j: past the last.
    base: 8, 10 or 16.
    returns: it.
    """
    if i >= j:
        return false
    for k in range(i, j):
        var h = yaml_hex(int(s.byte(k)))
        if h < 0 or h >= base:
            return false
    return true

def yaml_int_text(s: str, i: int, j: int, base: int, neg: bool) -> Json:
    """An integer of a base from digits (validated), beyond int's range the nearest float.

    s: the text.
    i: the first digit.
    j: past the last.
    base: 2, 8, 10 or 16.
    neg: negative.
    returns: a JsonInt, or a JsonFloat beyond the range.
    """
    var v: uint64 = 0
    var f = 0.0
    var big = false
    var b = uint64(base)
    for k in range(i, j):
        var c = int(s.byte(k))
        if c == 95:
            continue
        var h = uint64(yaml_hex(c))
        if not big and v > (18446744073709551615 - h) // b:
            big = true
            f = float(v)
        if big:
            f = f * float(base) + float(h)
        else:
            v = v * b + h
    if not big:
        if not neg and v <= 9223372036854775807:
            return JsonInt(int(v))
        if neg and v == 0:
            return JsonInt(0)
        if neg and v <= 9223372036854775808:
            return JsonInt(-int(v - 1) - 1)
        f = float(v)
    if base == 10:
        f = s.byte_slice(i, j).replace("_", "").parse_float().unwrap_or(f)
    if neg:
        return JsonFloat(-f)
    return JsonFloat(f)

def yaml_inf_nan(s: str, i: int) -> int:
    """Whether the text from i is `.inf` or `.nan` in one of its three spellings.

    s: the text.
    i: where the dot is.
    returns: 1 for an infinity, 2 for a NaN, 0 otherwise.
    """
    var t = s.byte_slice(i, s.byte_len())
    if t == ".inf" or t == ".Inf" or t == ".INF":
        return 1
    if t == ".nan" or t == ".NaN" or t == ".NAN":
        return 2
    return 0

def yaml_core_number(s: str) -> Option[Json]:
    """A plain scalar's number by YAML 1.2's core schema: `[-+]?[0-9]+`,
    `0o[0-7]+`, `0x[0-9a-fA-F]+`, `[-+]?(\\.[0-9]+|[0-9]+(\\.[0-9]*)?)([eE][-+]?[0-9]+)?`,
    `[-+]?.inf`, `.nan`.

    s: the text.
    returns: the number, None when the text is not one.
    """
    var n = s.byte_len()
    var i = 0
    var neg = false
    var c = int(s.byte(0))
    if c == 43 or c == 45:
        neg = c == 45
        i = 1
    if i >= n:
        return None
    if i == 0 and n > 2 and s.byte(0) == uint8(48):
        var x = int(s.byte(1))
        if x == 111 and yaml_digits(s, 2, n, 8):
            return Some(yaml_int_text(s, 2, n, 8, false))
        if x == 120 and yaml_digits(s, 2, n, 16):
            return Some(yaml_int_text(s, 2, n, 16, false))
    var j = i
    while j < n and s.byte(j) >= uint8(48) and s.byte(j) <= uint8(57):
        j += 1
    if j == n:
        return Some(yaml_int_text(s, i, n, 10, neg))
    if j == i and s.byte(i) == uint8(46):
        var k = yaml_inf_nan(s, i)
        if k == 1:
            if neg:
                return Some(JsonFloat(float("-inf")))
            return Some(JsonFloat(float("inf")))
        if k == 2 and i == 0:
            return Some(JsonFloat(float("nan")))
    var intdigits = j - i
    var fracdigits = 0
    if j < n and s.byte(j) == uint8(46):
        j += 1
        var f0 = j
        while j < n and s.byte(j) >= uint8(48) and s.byte(j) <= uint8(57):
            j += 1
        fracdigits = j - f0
    if intdigits == 0 and fracdigits == 0:
        return None
    if j < n and (s.byte(j) == uint8(101) or s.byte(j) == uint8(69)):
        j += 1
        if j < n and (s.byte(j) == uint8(43) or s.byte(j) == uint8(45)):
            j += 1
        var e0 = j
        while j < n and s.byte(j) >= uint8(48) and s.byte(j) <= uint8(57):
            j += 1
        if j == e0:
            return None
    if j != n:
        return None
    return Some(JsonFloat(s.parse_float().unwrap_or(0.0)))

def yaml_core_resolve(s: str) -> Json:
    """A plain scalar typed by YAML 1.2's core schema.

    s: the text.
    returns: null, a bool, an int, a float, or the string.
    """
    var n = s.byte_len()
    if n == 0:
        return JsonNull
    var c = int(s.byte(0))
    if c == 126 or c == 110 or c == 78:
        if s == "~" or s == "null" or s == "Null" or s == "NULL":
            return JsonNull
    elif c == 116 or c == 84:
        if s == "true" or s == "True" or s == "TRUE":
            return JsonBool(true)
    elif c == 102 or c == 70:
        if s == "false" or s == "False" or s == "FALSE":
            return JsonBool(false)
    elif c == 43 or c == 45 or c == 46 or (c >= 48 and c <= 57):
        match yaml_core_number(s):
            case Some(v):
                return v
            case None:
                pass
    return JsonStr(s)

def yaml_underscored(s: str, i: int, j: int, base: int) -> bool:
    """Whether the bytes from i to j are digits of a base or `_` (and there is one).

    s: the text.
    i: the first byte.
    j: past the last.
    base: 2, 8, 10 or 16.
    returns: it.
    """
    if i >= j:
        return false
    for k in range(i, j):
        var c = int(s.byte(k))
        if c != 95:
            var h = yaml_hex(c)
            if h < 0 or h >= base:
                return false
    return true

def yaml_sexagesimal(s: str, i: int, j: int) -> bool:
    """Whether the bytes from i to j are `(:[0-5]?[0-9])+`.

    s: the text.
    i: the first byte (a `:`).
    j: past the last.
    returns: it.
    """
    if i >= j:
        return false
    var k = i
    while k < j:
        if s.byte(k) != uint8(58):
            return false
        var d = k + 1
        while d < j and s.byte(d) != uint8(58):
            d += 1
        var w = d - k - 1
        if w < 1 or w > 2 or not yaml_digits(s, k + 1, d, 10):
            return false
        if w == 2 and s.byte(k + 1) > uint8(53):
            return false
        k = d
    return true

def yaml_base60(s: str, neg: bool) -> Json:
    """A sexagesimal number (`1:30` is 90, `1:30.5` is 90.5), as PyYAML computes it.

    s: the digits, `_` removed, without the sign.
    neg: negative.
    returns: an int, or a float when the last part has a dot.
    """
    var parts = s.split(":")
    var is_float = parts[len(parts) - 1].contains(".")
    var base = 1
    var vi = 0
    var vf = 0.0
    var k = len(parts) - 1
    while k >= 0:
        if is_float:
            vf += parts[k].parse_float().unwrap_or(0.0) * float(base)
        else:
            vi += parts[k].parse_int().unwrap_or(0) * base
        base *= 60
        k -= 1
    if is_float:
        if neg:
            return JsonFloat(-vf)
        return JsonFloat(vf)
    if neg:
        return JsonInt(-vi)
    return JsonInt(vi)

def yaml_pyyaml_number(s: str) -> Option[Json]:
    """A plain scalar's number as PyYAML's resolver (YAML 1.1) reads it.

    Ints: `[-+]?0b[01_]+`, `[-+]?0[0-7_]+`, `[-+]?(0|[1-9][0-9_]*)`,
    `[-+]?0x[0-9a-fA-F_]+`, `[-+]?[1-9][0-9_]*(:[0-5]?[0-9])+`; floats:
    `[-+]?[0-9][0-9_]*\\.[0-9_]*([eE][-+][0-9]+)?`,
    `\\.[0-9][0-9_]*([eE][-+][0-9]+)?`, `[-+]?[0-9][0-9_]*(:[0-5]?[0-9])+\\.[0-9_]*`,
    `[-+]?\\.inf`, `\\.nan` (each in three spellings); a float is tried
    first, as PyYAML does.

    s: the text.
    returns: the number, None when the text is not one.
    """
    var n = s.byte_len()
    var i = 0
    var neg = false
    var c = int(s.byte(0))
    if c == 43 or c == 45:
        neg = c == 45
        i = 1
    if i >= n:
        return None
    var dot = s.find(".")
    var colon = s.find(":")
    # floats
    if dot >= 0:
        if dot == i:
            var k = yaml_inf_nan(s, i)
            if k == 1:
                if neg:
                    return Some(JsonFloat(float("-inf")))
                return Some(JsonFloat(float("inf")))
            if k == 2 and i == 0:
                return Some(JsonFloat(float("nan")))
        var ok = false
        var e = n
        var j = dot + 1
        while (
            j < n
            and ((s.byte(j) >= uint8(48) and s.byte(j) <= uint8(57)) or s.byte(j) == uint8(95))
        ):
            j += 1
        if j < n and (s.byte(j) == uint8(101) or s.byte(j) == uint8(69)):
            e = j
            if (
                j + 1 < n
                and (s.byte(j + 1) == uint8(43) or s.byte(j + 1) == uint8(45))
                and yaml_digits(s, j + 2, n, 10)
            ):
                j = n
        var head0 = int(s.byte(i))
        if j == n:
            if colon < 0:
                if dot > i and head0 >= 48 and head0 <= 57 and yaml_underscored(s, i, dot, 10):
                    ok = true
                elif dot == 0 and dot + 1 < e and s.byte(1) >= uint8(48) and s.byte(1) <= uint8(57):
                    ok = true
            elif e == n and colon > i and head0 >= 48 and head0 <= 57:
                if yaml_underscored(s, i, colon, 10) and yaml_sexagesimal(s, colon, dot):
                    var digits = s.byte_slice(i, n).replace("_", "")
                    return Some(yaml_base60(digits, neg))
        if ok:
            var t = s.replace("_", "")
            return Some(JsonFloat(t.parse_float().unwrap_or(0.0)))
        return None
    # ints
    if n - i >= 2 and s.byte(i) == uint8(48):
        var x = int(s.byte(i + 1))
        if x == 98 and yaml_underscored(s, i + 2, n, 2):
            return Some(yaml_int_text(s, i + 2, n, 2, neg))
        if x == 120 and yaml_underscored(s, i + 2, n, 16):
            return Some(yaml_int_text(s, i + 2, n, 16, neg))
        if yaml_underscored(s, i + 1, n, 8):
            return Some(yaml_int_text(s, i + 1, n, 8, neg))
        return None
    if n - i == 1 and s.byte(i) == uint8(48):
        return Some(JsonInt(0))
    var h = int(s.byte(i))
    if h < 49 or h > 57:
        return None
    if colon < 0:
        if yaml_underscored(s, i, n, 10):
            return Some(yaml_int_text(s, i, n, 10, neg))
        return None
    if yaml_underscored(s, i, colon, 10) and yaml_sexagesimal(s, colon, n):
        return Some(yaml_base60(s.byte_slice(i, n).replace("_", ""), neg))
    return None

def yaml_pyyaml_resolve(s: str) -> Json throws ValueError:
    """A plain scalar typed as PyYAML's safe_load types it (YAML 1.1): a
    timestamp stays a string.

    s: the text.
    returns: null, a bool, an int, a float, or the string.
    throws ValueError: `=`, which PyYAML's safe loader cannot construct.
    """
    var n = s.byte_len()
    if n == 0:
        return JsonNull
    var c = int(s.byte(0))
    if (
        c == 121
        or c == 89
        or c == 110
        or c == 78
        or c == 116
        or c == 84
        or c == 102
        or c == 70
        or c == 111
        or c == 79
    ):
        var l = s.lower()
        if (
            (l == "yes" or l == "true" or l == "on")
            and (s == l or s == s.upper() or s == s.byte_slice(0, 1).upper() + l.byte_slice(1, n))
        ):
            return JsonBool(true)
        if (
            (l == "no" or l == "false" or l == "off")
            and (s == l or s == s.upper() or s == s.byte_slice(0, 1).upper() + l.byte_slice(1, n))
        ):
            return JsonBool(false)
    if s == "~" or s == "null" or s == "Null" or s == "NULL":
        return JsonNull
    if s == "=":
        raise ValueError("could not determine a constructor for the tag 'tag:yaml.org,2002:value'")
    if c == 43 or c == 45 or c == 46 or (c >= 48 and c <= 57):
        match yaml_pyyaml_number(s):
            case Some(v):
                return v
            case None:
                pass
    return JsonStr(s)

def yaml_key_text(k: Json) -> Option[str]:
    """A mapping key as text, as `json.dumps` writes a key.

    k: the key's value.
    returns: its text (`null`, `true`, `1`, `1.5`, `Infinity`), None for a sequence or a mapping.
    """
    match k:
        case JsonStr(s):
            return Some(s)
        case JsonNull:
            return Some("null")
        case JsonBool(b):
            if b:
                return Some("true")
            return Some("false")
        case JsonInt(i):
            return Some(str(i))
        case JsonFloat(f):
            return Some(json_float(f))
        case _:
            return None

class YamlParser:
    """A recursive reader of the scanner's tokens into `Json` values.

    sc: the scanner.
    pyyaml: type plain scalars as PyYAML does.
    anchors: the current document's anchored values.
    open: the anchors whose nodes are being read.
    handles: the current document's tag handles.
    depth: the collections open.
    merge: the node just read was a merge key `<<`.
    sizes: the nodes of each anchored value (copies included).
    nodes: the current document's nodes read from its text.
    copied: the nodes its aliases copied.
    """
    sc: YamlScanner
    pyyaml: bool
    anchors: dict[str, Json]
    open: list[str]
    handles: dict[str, str]
    depth: int
    merge: bool
    sizes: dict[str, int]
    nodes: int
    copied: int

    def fail(var self, msg: str) throws ValueError:
        """Raise an error at the next token.

        msg: what was expected.
        throws ValueError: always.
        """
        var k = self.sc.peek_kind()
        self.sc.fail(
            f"{msg}, but found {yaml_token_name(k)}",
            self.sc.lines[self.sc.head],
            self.sc.cols[self.sc.head],
        )

    def documents(var self, all: bool) -> list[Json] throws ValueError:
        """The stream's documents.

        all: read every one; otherwise a second one is an error.
        returns: their values.
        throws ValueError: the text is not YAML, or holds what a Json value cannot.
        """
        var out: list[Json] = []
        self.sc.peek_kind()
        self.sc.advance()
        while true:
            var k = self.sc.peek_kind()
            while k == YAML_DOC_END:
                self.sc.advance()
                k = self.sc.peek_kind()
            if k == YAML_STREAM_END:
                break
            if not all and len(out) == 1:
                self.sc.fail(
                    "expected a single document in the stream, but found another document",
                    self.sc.lines[self.sc.head],
                    self.sc.cols[self.sc.head],
                )
            self.handles = {"!": "!", "!!": YAML_CORE}
            self.anchors = {}
            self.sizes = {}
            self.nodes = 0
            self.copied = 0
            var directives = false
            var version = false
            while k == YAML_DIRECTIVE:
                directives = true
                var line = self.sc.lines[self.sc.head]
                var col = self.sc.cols[self.sc.head]
                var a = self.sc.vals[self.sc.head]
                var b = self.sc.vals2[self.sc.head]
                var style = self.sc.styles[self.sc.head]
                if style == 0:
                    if version:
                        self.sc.fail("found duplicate YAML directive", line, col)
                    version = true
                    if not b.starts_with("1."):
                        self.sc.fail(
                            "found incompatible YAML document (version 1.* is required)",
                            line,
                            col,
                        )
                elif style == 1:
                    if self.handles.contains(a) and a != "!" and a != "!!":
                        self.sc.fail(f"found duplicate tag handle {a}", line, col)
                    self.handles[a] = b
                self.sc.advance()
                k = self.sc.peek_kind()
            var explicit = false
            if k == YAML_DOC_START:
                explicit = true
                self.sc.advance()
                k = self.sc.peek_kind()
            elif directives:
                self.fail("expected '<document start>'")
            if (
                explicit
                and (k == YAML_DIRECTIVE or k == YAML_DOC_START or k == YAML_DOC_END or k == YAML_STREAM_END)
            ):
                out.append(JsonNull)
            else:
                out.append(self.node(true, false))
            k = self.sc.peek_kind()
            if k != YAML_DOC_END and k != YAML_DOC_START and k != YAML_STREAM_END:
                self.fail("expected '<document start>'")
            if k == YAML_DOC_END:
                # a bare document may follow `...` (YAML 1.2)
                self.sc.advance()
        return out

    def tag_of(var self, handle: str, suffix: str, line: int, col: int) -> str throws ValueError:
        """A tag's full name from its handle and suffix.

        handle: `!`, `!!`, `!name!`, or empty for a verbatim tag.
        suffix: the rest.
        line: the tag's line, for errors.
        col: its column.
        returns: the name (`!` alone for the non-specific tag).
        throws ValueError: an undefined handle.
        """
        if handle == "":
            return suffix
        if handle == "!" and suffix == "":
            return "!"
        match self.handles.get(handle):
            case Some(prefix):
                return prefix + suffix
            case None:
                self.sc.fail(
                    f"while parsing a node, found undefined tag handle {handle}",
                    line,
                    col,
                )
                return ""

    def node(var self, block: bool, indentless: bool) -> Json throws ValueError:
        """The node at the next token, with its anchor and tag.

        block: a block collection may start here.
        indentless: a sequence at its parent's indentation may start here.
        returns: its value.
        throws ValueError: no node there, or one a Json value cannot hold.
        """
        var k = self.sc.peek_kind()
        var h = self.sc.head
        if k == YAML_ALIAS:
            var name = self.sc.vals[h]
            var line = self.sc.lines[h]
            var col = self.sc.cols[h]
            self.sc.advance()
            if self.open.contains(name):
                self.sc.fail(
                    f"found an alias to the node that holds it, '{name}' (a recursive structure)",
                    line,
                    col,
                )
            match self.sizes.get(name):
                case Some(n):
                    self.copied += n
                    var limit = YAML_ALIAS_BASE + YAML_ALIAS_PER_NODE * self.nodes
                    if self.copied > limit:
                        self.sc.fail(
                            f"found aliases that copy more than {limit} nodes (10,000 plus 100 per node of the document): a document of nested aliases",
                            line,
                            col,
                        )
                case None:
                    pass
            match self.anchors.get(name):
                case Some(v):
                    self.merge = false
                    return v
                case None:
                    self.sc.fail(f"found undefined alias '{name}'", line, col)
        var anchor = ""
        var tag = ""
        var has_tag = false
        var line = self.sc.lines[h]
        var col = self.sc.cols[h]
        var props = 0
        while (k == YAML_ANCHOR and anchor == "") or (k == YAML_TAG and not has_tag):
            h = self.sc.head
            if k == YAML_ANCHOR:
                anchor = self.sc.vals[h]
            else:
                has_tag = true
                var th = self.sc.vals[h].clone()
                var ts = self.sc.vals2[h].clone()
                tag = self.tag_of(th, ts, self.sc.lines[h], self.sc.cols[h])
            props += 1
            self.sc.advance()
            k = self.sc.peek_kind()
        if anchor != "":
            self.open.append(anchor)
        # this node counted as read, then what it holds
        self.nodes += 1
        var before = self.nodes + self.copied - 1
        h = self.sc.head
        var v = JsonNull
        var merge = false
        if k == YAML_SCALAR:
            var text = self.sc.vals[h]
            var style = self.sc.styles[h]
            self.sc.advance()
            if not has_tag:
                if style == YAML_PLAIN:
                    if self.pyyaml:
                        v = yaml_pyyaml_resolve(text)
                    else:
                        v = yaml_core_resolve(text)
                    merge = text == "<<"
                else:
                    v = JsonStr(text)
            else:
                merge = tag == YAML_CORE + "merge"
                v = self.tagged_scalar(tag, text, line, col)
        elif indentless and k == YAML_BLOCK_ENTRY:
            v = self.indentless_sequence()
        elif k == YAML_FLOW_SEQ_START or (block and k == YAML_BLOCK_SEQ_START):
            if self.depth >= YAML_MAX_DEPTH:
                self.sc.fail("collections nest deeper than 512", self.sc.lines[h], self.sc.cols[h])
            self.depth += 1
            if k == YAML_FLOW_SEQ_START:
                v = self.flow_sequence()
            else:
                v = self.block_sequence()
            self.depth -= 1
        elif k == YAML_FLOW_MAP_START or (block and k == YAML_BLOCK_MAP_START):
            if self.depth >= YAML_MAX_DEPTH:
                self.sc.fail("collections nest deeper than 512", self.sc.lines[h], self.sc.cols[h])
            self.depth += 1
            if k == YAML_FLOW_MAP_START:
                v = self.flow_mapping()
            else:
                v = self.block_mapping()
            self.depth -= 1
        elif props > 0:
            if has_tag:
                v = self.tagged_scalar(tag, "", line, col)
        else:
            if block:
                self.fail("while parsing a block node, expected the node content")
            self.fail("while parsing a flow node, expected the node content")
        if has_tag and k != YAML_SCALAR and props > 0 and tag != "!" and tag.starts_with(YAML_CORE):
            var name = tag.byte_slice(YAML_CORE.byte_len(), tag.byte_len())
            match v:
                case JsonArray(xs):
                    if name != "seq" and name != "omap" and name != "pairs":
                        self.sc.fail(
                            f"expected a node of tag {tag}, but found a sequence",
                            line,
                            col,
                        )
                case JsonObject(d):
                    if name != "map" and name != "set":
                        self.sc.fail(
                            f"expected a node of tag {tag}, but found a mapping",
                            line,
                            col,
                        )
                case _:
                    pass
        if anchor != "":
            self.open.pop()
            self.anchors[anchor] = v.clone()
            self.sizes[anchor] = self.nodes + self.copied - before
        self.merge = merge
        return v

    def tagged_scalar(var self, tag: str, text: str, line: int, col: int) -> Json throws ValueError:
        """A scalar given a tag: the core schema's tags construct their type, any other keeps the text.

        tag: the full tag.
        text: the scalar's text.
        line: its line, for errors.
        col: its column.
        returns: the value.
        throws ValueError: a text its tag does not read, or a collection's tag.
        """
        if tag == "!" or not tag.starts_with(YAML_CORE):
            return JsonStr(text)
        var name = tag.byte_slice(YAML_CORE.byte_len(), tag.byte_len())
        if name == "str":
            return JsonStr(text)
        var v = JsonStr(text)
        if self.pyyaml:
            v = yaml_pyyaml_resolve(text)
        else:
            v = yaml_core_resolve(text)
        if name == "null":
            match v:
                case JsonNull:
                    return v
                case _:
                    self.sc.fail(f"could not read '{text}' as a !!null", line, col)
        if name == "bool":
            match v:
                case JsonBool(b):
                    return v
                case _:
                    self.sc.fail(f"could not read '{text}' as a !!bool", line, col)
        if name == "int":
            match v:
                case JsonInt(i):
                    return v
                case _:
                    self.sc.fail(f"could not read '{text}' as a !!int", line, col)
        if name == "float":
            match v:
                case JsonInt(i):
                    return JsonFloat(float(i))
                case JsonFloat(f):
                    return v
                case _:
                    self.sc.fail(f"could not read '{text}' as a !!float", line, col)
        if name == "map" or name == "seq" or name == "set" or name == "omap" or name == "pairs":
            self.sc.fail(f"expected a node of tag {tag}, but found a scalar", line, col)
        return JsonStr(text)

    def block_sequence(var self) -> Json throws ValueError:
        """A block sequence at its BLOCK-SEQUENCE-START.

        returns: it.
        throws ValueError: bad syntax.
        """
        self.sc.advance()
        var out: list[Json] = []
        while self.sc.peek_kind() == YAML_BLOCK_ENTRY:
            self.sc.advance()
            var k = self.sc.peek_kind()
            if k != YAML_BLOCK_ENTRY and k != YAML_BLOCK_END:
                out.append(self.node(true, false))
            else:
                out.append(JsonNull)
        if self.sc.peek_kind() != YAML_BLOCK_END:
            self.fail("while parsing a block collection, expected <block end>")
        self.sc.advance()
        return JsonArray(out)

    def indentless_sequence(var self) -> Json throws ValueError:
        """A block sequence at its parent mapping's indentation (`key:` then `- item` at the key's column).

        returns: it.
        throws ValueError: bad syntax.
        """
        var out: list[Json] = []
        while self.sc.peek_kind() == YAML_BLOCK_ENTRY:
            self.sc.advance()
            var k = self.sc.peek_kind()
            if k != YAML_BLOCK_ENTRY and k != YAML_KEY and k != YAML_VALUE and k != YAML_BLOCK_END:
                out.append(self.node(true, false))
            else:
                out.append(JsonNull)
        return JsonArray(out)

    def key(var self, block: bool, ends: int) -> str throws ValueError:
        """A mapping's key, as text.

        block: in a block mapping.
        ends: the token that ends a flow collection (unused in a block).
        returns: its text.
        throws ValueError: a sequence or a mapping as a key.
        """
        var k = self.sc.peek_kind()
        var h = self.sc.head
        var line = self.sc.lines[h]
        var col = self.sc.cols[h]
        if (
            k == YAML_KEY
            or k == YAML_VALUE
            or k == YAML_BLOCK_END
            or k == YAML_FLOW_ENTRY
            or k == ends
        ):
            self.merge = false
            return "null"
        var v = self.node(block, block)
        match yaml_key_text(v):
            case Some(t):
                return t
            case None:
                self.sc.fail(
                    "a mapping's key is a sequence or a mapping, which a Json object cannot hold",
                    line,
                    col,
                )
                return ""

    def block_mapping(var self) -> Json throws ValueError:
        """A block mapping at its BLOCK-MAPPING-START.

        returns: it.
        throws ValueError: bad syntax.
        """
        self.sc.advance()
        var members: dict[str, Json] = {}
        var merges: list[Json] = []
        var mlines: list[int] = []
        var mcols: list[int] = []
        while true:
            var k = self.sc.peek_kind()
            if k != YAML_KEY and k != YAML_VALUE:
                break
            var line = self.sc.lines[self.sc.head]
            var col = self.sc.cols[self.sc.head]
            var name = "null"
            var merge = false
            if k == YAML_KEY:
                self.sc.advance()
                name = self.key(true, YAML_BLOCK_END)
                merge = self.merge
            var v = JsonNull
            if self.sc.peek_kind() == YAML_VALUE:
                self.sc.advance()
                k = self.sc.peek_kind()
                if k != YAML_KEY and k != YAML_VALUE and k != YAML_BLOCK_END:
                    v = self.node(true, true)
            if merge:
                merges.append(v)
                mlines.append(line)
                mcols.append(col)
            else:
                members[name] = v
        if self.sc.peek_kind() != YAML_BLOCK_END:
            self.fail("while parsing a block mapping, expected <block end>")
        self.sc.advance()
        return self.mapping(members, merges, mlines, mcols)

    def mapping(
        var self,
        members: own dict[str, Json],
        merges: list[Json],
        mlines: list[int],
        mcols: list[int],
    ) -> Json throws ValueError:
        """A mapping's value: its merged mappings' members first (PyYAML's
        order: a later merge key over an earlier one, in a list of
        mappings the first over the rest), then its own members.

        members: its own members (of a repeated key, the last value).
        merges: the values of its `<<` keys.
        mlines: their lines, for errors.
        mcols: their columns.
        returns: the JsonObject.
        throws ValueError: a merge value that is not a mapping or a list of mappings.
        """
        if len(merges) == 0:
            return JsonObject(members)
        var out: dict[str, Json] = {}
        for m in range(len(merges)):
            match merges[m]:
                case JsonObject(d):
                    for kv in d.items():
                        out[kv[0].clone()] = kv[1].clone()
                case JsonArray(xs):
                    var i = len(xs) - 1
                    while i >= 0:
                        match xs[i]:
                            case JsonObject(d2):
                                for kv2 in d2.items():
                                    out[kv2[0].clone()] = kv2[1].clone()
                            case _:
                                self.sc.fail(
                                    "while constructing a mapping, expected a mapping for merging",
                                    mlines[m],
                                    mcols[m],
                                )
                        i -= 1
                case _:
                    self.sc.fail(
                        "while constructing a mapping, expected a mapping or list of mappings for merging",
                        mlines[m],
                        mcols[m],
                    )
        for kv3 in members.items():
            out[kv3[0].clone()] = kv3[1].clone()
        return JsonObject(out)

    def flow_sequence(var self) -> Json throws ValueError:
        """A flow sequence at its `[` (a `key: value` entry is a one-pair mapping).

        returns: it.
        throws ValueError: bad syntax.
        """
        self.sc.advance()
        var out: list[Json] = []
        var first = true
        while true:
            var k = self.sc.peek_kind()
            if k == YAML_FLOW_SEQ_END:
                break
            if not first:
                if k != YAML_FLOW_ENTRY:
                    self.fail("while parsing a flow sequence, expected ',' or ']'")
                self.sc.advance()
                k = self.sc.peek_kind()
                if k == YAML_FLOW_SEQ_END:
                    break
            first = false
            if k == YAML_FLOW_ENTRY:
                self.fail("while parsing a flow sequence, expected a node")
            if k == YAML_KEY or k == YAML_VALUE:
                var line = self.sc.lines[self.sc.head]
                var col = self.sc.cols[self.sc.head]
                var name = "null"
                var merge = false
                if k == YAML_KEY:
                    self.sc.advance()
                    name = self.key(false, YAML_FLOW_SEQ_END)
                    merge = self.merge
                var v = JsonNull
                if self.sc.peek_kind() == YAML_VALUE:
                    self.sc.advance()
                    k = self.sc.peek_kind()
                    if k != YAML_FLOW_ENTRY and k != YAML_FLOW_SEQ_END:
                        v = self.node(false, false)
                var members: dict[str, Json] = {}
                var merges: list[Json] = []
                var mlines: list[int] = []
                var mcols: list[int] = []
                if merge:
                    merges.append(v)
                    mlines.append(line)
                    mcols.append(col)
                else:
                    members[name] = v
                out.append(self.mapping(members, merges, mlines, mcols))
            else:
                out.append(self.node(false, false))
        self.sc.advance()
        return JsonArray(out)

    def flow_mapping(var self) -> Json throws ValueError:
        """A flow mapping at its `{` (an entry without `:` has a null value).

        returns: it.
        throws ValueError: bad syntax.
        """
        self.sc.advance()
        var members: dict[str, Json] = {}
        var merges: list[Json] = []
        var mlines: list[int] = []
        var mcols: list[int] = []
        var first = true
        while true:
            var k = self.sc.peek_kind()
            if k == YAML_FLOW_MAP_END:
                break
            if not first:
                if k != YAML_FLOW_ENTRY:
                    self.fail("while parsing a flow mapping, expected ',' or '}'")
                self.sc.advance()
                k = self.sc.peek_kind()
                if k == YAML_FLOW_MAP_END:
                    break
            first = false
            if k == YAML_FLOW_ENTRY:
                self.fail("while parsing a flow mapping, expected a node")
            var line = self.sc.lines[self.sc.head]
            var col = self.sc.cols[self.sc.head]
            var name = "null"
            var merge = false
            if k == YAML_KEY:
                self.sc.advance()
                name = self.key(false, YAML_FLOW_MAP_END)
                merge = self.merge
            elif k != YAML_VALUE:
                name = self.key(false, YAML_FLOW_MAP_END)
                merge = self.merge
            var v = JsonNull
            if self.sc.peek_kind() == YAML_VALUE:
                self.sc.advance()
                k = self.sc.peek_kind()
                if k != YAML_FLOW_ENTRY and k != YAML_FLOW_MAP_END:
                    v = self.node(false, false)
            if merge:
                merges.append(v)
                mlines.append(line)
                mcols.append(col)
            else:
                members[name] = v
        self.sc.advance()
        return self.mapping(members, merges, mlines, mcols)

def yaml_parse(text: str, all: bool, pyyaml: bool) -> list[Json] throws ValueError:
    """The documents of a stream.

    text: the text.
    all: read every document (otherwise a second is an error).
    pyyaml: type plain scalars as PyYAML does.
    returns: their values.
    throws ValueError: the text is not YAML, or holds what a Json value cannot.
    """
    var p = YamlParser(yaml_scanner(text), pyyaml, {}, [], {}, 0, false, {}, 0, 0)
    return p.documents(all)

def yaml_loads(text: str, pyyaml: bool = false) -> Json throws ValueError:
    """Read a YAML stream of one document (or none).

    text: the text.
    pyyaml: type plain scalars as PyYAML's safe_load does (YAML 1.1:
        `yes`, `on`, `1_000`, `017`, `1:30`, a float needs its dot);
        by default YAML 1.2's core schema.
    returns: the document's value (JsonNull for a stream without one).
    throws ValueError: the text is not YAML, holds more than one
        document, a recursive alias, aliases that copy more nodes than
        the document's budget, or a sequence or a mapping as a key (the
        message gives the line and the column).
    """
    var docs = yaml_parse(text, false, pyyaml)
    if len(docs) == 0:
        return JsonNull
    return docs.pop().unwrap()

def yaml_loads_all(text: str, pyyaml: bool = false) -> list[Json] throws ValueError:
    """Read every document of a YAML stream (PyYAML's load_all).

    text: the text.
    pyyaml: as `yaml_loads`.
    returns: the documents' values in order (empty for a stream without one).
    throws ValueError: as `yaml_loads`.
    """
    return yaml_parse(text, true, pyyaml)

def yaml_dumps(v: Json) -> str:
    """Write a value as block YAML: a mapping's members as `key: value`
    lines, a sequence's elements as `- value` lines (at their mapping
    key's column, as PyYAML writes them), two spaces a level; empty
    collections as `{}` and `[]`. A string is plain when both schemas
    read it back as that string, otherwise double-quoted with escapes; a
    float keeps a dot (`1.0e+20`) and is `.inf`, `-.inf` or `.nan` when
    not finite. `yaml_loads` (either schema) reads the text back as the
    value.

    v: the value.
    returns: the text, ending with a line break.
    """
    var out: list[str] = []
    match v:
        case JsonObject(d):
            if len(d) > 0:
                yaml_dump_block(out, v, 0, false)
                return "".join(out)
        case JsonArray(xs):
            if len(xs) > 0:
                yaml_dump_block(out, v, 0, false)
                return "".join(out)
        case _:
            pass
    return yaml_scalar_text(v) + "\n"

def yaml_is_block(v: Json) -> bool:
    """Whether a value is written on lines of its own: a mapping or a sequence that is not empty.

    v: the value.
    returns: it.
    """
    match v:
        case JsonObject(d):
            return len(d) > 0
        case JsonArray(xs):
            return len(xs) > 0
        case _:
            return false

def yaml_dump_block(out: var list[str], v: Json, indent: int, inline: bool):
    """Append a mapping's or a sequence's lines.

    out: the pieces.
    v: the value (not empty).
    indent: the column of its keys or dashes.
    inline: its first line continues a `- ` already written.
    """
    var pad = " " * indent
    var first = true
    match v:
        case JsonObject(d):
            for kv in d.items():
                if not (first and inline):
                    out.append(pad)
                first = false
                out.append(yaml_string_text(kv[0]))
                out.append(":")
                match kv[1]:
                    case JsonObject(c):
                        if len(c) > 0:
                            out.append("\n")
                            yaml_dump_block(out, kv[1], indent + 2, false)
                            continue
                    case JsonArray(c):
                        if len(c) > 0:
                            out.append("\n")
                            yaml_dump_block(out, kv[1], indent, false)
                            continue
                    case _:
                        pass
                out.append(" ")
                out.append(yaml_scalar_text(kv[1]))
                out.append("\n")
        case JsonArray(xs):
            for x in xs:
                if not (first and inline):
                    out.append(pad)
                first = false
                out.append("- ")
                if yaml_is_block(x):
                    yaml_dump_block(out, x, indent + 2, true)
                else:
                    out.append(yaml_scalar_text(x))
                    out.append("\n")
        case _:
            pass

def yaml_scalar_text(v: Json) -> str:
    """A scalar's text, or an empty collection's (`{}`, `[]`).

    v: the value.
    returns: it.
    """
    match v:
        case JsonNull:
            return "null"
        case JsonBool(b):
            if b:
                return "true"
            return "false"
        case JsonInt(i):
            return str(i)
        case JsonFloat(f):
            if f != f:
                return ".nan"
            if f == float("inf"):
                return ".inf"
            if f == float("-inf"):
                return "-.inf"
            var t = str(f)
            if t.find(".") < 0:
                var e = t.find("e")
                if e >= 0:
                    return t.byte_slice(0, e) + ".0" + t.byte_slice(e, t.byte_len())
                return t + ".0"
            return t
        case JsonStr(s):
            return yaml_string_text(s)
        case JsonObject(d):
            return "{}"
        case JsonArray(xs):
            return "[]"

def yaml_plain_ok(s: str) -> bool:
    """Whether a string can be written plain: both schemas read it back as itself, in a block and as a key.

    s: the string.
    returns: it.
    """
    var n = s.byte_len()
    if n == 0:
        return false
    var c = int(s.byte(0))
    if (
        c == 32
        or c == 45
        or c == 63
        or c == 58
        or c == 44
        or c == 91
        or c == 93
        or c == 123
        or c == 125
        or c == 35
        or c == 38
        or c == 42
        or c == 33
        or c == 124
        or c == 62
        or c == 39
        or c == 34
        or c == 37
        or c == 64
        or c == 96
    ):
        return false
    var last = int(s.byte(n - 1))
    if last == 32 or last == 58 or s.starts_with("..."):
        return false
    for i in range(n):
        var b = int(s.byte(i))
        if b < 32 or b == 127:
            return false
        if b == 58 and i + 1 < n and s.byte(i + 1) == uint8(32):
            return false
        if b == 35 and i > 0 and s.byte(i - 1) == uint8(32):
            return false
        if b == 194 and i + 1 < n and (s.byte(i + 1) == uint8(133) or s.byte(i + 1) == uint8(160)):
            return false
        if (
            b == 226
            and i + 2 < n
            and s.byte(i + 1) == uint8(128)
            and (s.byte(i + 2) == uint8(168) or s.byte(i + 2) == uint8(169))
        ):
            return false
        if b == 239 and i + 2 < n and s.byte(i + 1) == uint8(187) and s.byte(i + 2) == uint8(191):
            return false
    match yaml_core_resolve(s):
        case JsonStr(t):
            pass
        case _:
            return false
    if s == "=" or s == "<<":
        return false
    try:
        match yaml_pyyaml_resolve(s):
            case JsonStr(t):
                return true
            case _:
                return false
    except ValueError:
        return false

def yaml_string_text(s: str) -> str:
    """A string's text: plain when it can be, otherwise double-quoted with YAML's escapes.

    s: the string.
    returns: it.
    """
    if yaml_plain_ok(s):
        return s
    var out: list[str] = ["\""]
    var n = s.byte_len()
    var run = 0
    var i = 0
    while i < n:
        var b = int(s.byte(i))
        var esc = ""
        var width = 1
        if b == 34:
            esc = "\\\""
        elif b == 92:
            esc = "\\\\"
        elif b == 10:
            esc = "\\n"
        elif b == 9:
            esc = "\\t"
        elif b == 13:
            esc = "\\r"
        elif b < 32 or b == 127:
            esc = "\\x" + "0123456789abcdef"[b >> 4] + "0123456789abcdef"[b & 15]
        elif b == 194 and i + 1 < n and s.byte(i + 1) == uint8(133):
            esc = "\\N"
            width = 2
        elif b == 226 and i + 2 < n and s.byte(i + 1) == uint8(128) and s.byte(i + 2) == uint8(168):
            esc = "\\L"
            width = 3
        elif b == 226 and i + 2 < n and s.byte(i + 1) == uint8(128) and s.byte(i + 2) == uint8(169):
            esc = "\\P"
            width = 3
        elif b == 239 and i + 2 < n and s.byte(i + 1) == uint8(187) and s.byte(i + 2) == uint8(191):
            esc = "\\ufeff"
            width = 3
        if esc != "":
            if run < i:
                out.append(s.byte_slice(run, i))
            out.append(esc)
            run = i + width
        i += width
    if run < n:
        out.append(s.byte_slice(run, n))
    out.append("\"")
    return "".join(out)
