// 刀 3：agentd 内置编辑器（朴捷「文件」tab）用的 CodeMirror 打包入口。
// esbuild 把这个打成单个 IIFE → agentd/src/ui/vendor/codemirror.js，
// 全部导出挂到 `window.CM`（页面 `<script src="/vendor/codemirror.js">` 引入）。
//
// ⚠️ 只打刀 3 要的东西，控制体积：
//   - basicSetup：行号 / 撤销重做（⌘Z/⌘⇧Z）/ 行高亮 / 括号匹配 / 缩进单位
//   - search keymap：多光标（⌘D 选下一个相同词、⌘⇧L 全选相同词）
//   - commands：行操作（⌘⇧K 删行、Alt-↑↓ 移行、⌘/ 注释、⌘[⌘] 缩进）
//   - 语言包：按朴捷项目常见语言（js/ts/py/rs/go/c/css/html/json/yaml/md/xml/sql/java/php/sh/toml）
//   - theme-one-dark：暗色主题（页面 prefers-color-scheme: dark 时用）
import { EditorView, keymap, lineNumbers, highlightActiveLine, highlightActiveLineGutter,
         drawSelection, rectangularSelection, crosshairCursor } from "@codemirror/view";
import { EditorState, EditorSelection } from "@codemirror/state";
import { basicSetup } from "codemirror";
import { defaultKeymap, history, historyKeymap, indentWithTab,
         deleteLine, moveLineUp, moveLineDown, toggleComment,
         indentMore, indentLess, undo, redo,
         copyLineDown, copyLineUp, deleteToLineEnd, deleteToLineStart,
         insertBlankLine, selectLine, transposeChars } from "@codemirror/commands";
import { searchKeymap, selectNextOccurrence, selectSelectionMatches } from "@codemirror/search";
import { syntaxHighlighting, defaultHighlightStyle, HighlightStyle } from "@codemirror/language";
import { tags } from "@lezer/highlight";
import { javascript } from "@codemirror/lang-javascript";
import { python } from "@codemirror/lang-python";
import { rust } from "@codemirror/lang-rust";
import { go } from "@codemirror/lang-go";
import { cpp } from "@codemirror/lang-cpp";
import { css } from "@codemirror/lang-css";
import { html } from "@codemirror/lang-html";
import { json } from "@codemirror/lang-json";
import { yaml } from "@codemirror/lang-yaml";
import { markdown } from "@codemirror/lang-markdown";
import { xml } from "@codemirror/lang-xml";
import { sql } from "@codemirror/lang-sql";
import { java } from "@codemirror/lang-java";
import { php } from "@codemirror/lang-php";
import { StreamLanguage } from "@codemirror/language";
import { shell } from "@codemirror/legacy-modes/mode/shell";
import { toml } from "@codemirror/legacy-modes/mode/toml";
import { properties } from "@codemirror/legacy-modes/mode/properties";
import { dockerFile } from "@codemirror/legacy-modes/mode/dockerfile";
import { oneDark } from "@codemirror/theme-one-dark";

/* ── legacy-modes 里**没有**的两个：`.gitignore` 和 `Makefile`（VS Code 有专门语法，CM6 没现成包）
   ⇒ 各写一个十几行的小 tokenizer。token 名只许用 `@codemirror/language` 的 defaultTable 那套
   （comment / operator / punctuation / variable / variable-2 / def / string-2 / keyword），
   写别的名字不会报错，但会**静默不着色**。 */

/** `.gitignore` / `.dockerignore` / `.gitattributes`：注释、`!` 取反、glob、目录尾斜杠。 */
const gitignoreMode = {
  name: "gitignore",
  startState: () => ({ lineStart: true }),
  token(stream, state) {
    if (stream.sol()) state.lineStart = true;
    if (stream.eatSpace()) return null;
    if (state.lineStart && stream.peek() === "#") { stream.skipToEnd(); return "comment"; }
    state.lineStart = false;
    if (stream.eat("!")) return "operator";                       // 反向规则：!keep-this
    if (stream.eat("\\")) { if (!stream.eol()) stream.next(); return "string-2"; }
    if (stream.eat("[")) {                                        // 字符组：[abc]
      while (!stream.eol() && stream.peek() !== "]") {
        if (stream.peek() === "\\") stream.next();
        stream.next();
      }
      if (stream.peek() === "]") stream.next();
      return "string-2";
    }
    if (stream.eat("*") || stream.eat("?")) return "string-2";    // glob 通配
    if (stream.eat("/")) return "punctuation";                    // 目录分隔 / 尾斜杠
    stream.eatWhile(/[^\s!#\\[\]*?\/]/);
    return "variable-2";                                          // 路径片段（variable 默认无配色，看不见）
  }
};

/** `Makefile`：注释、`$(VAR)`、`target:`、`:= / ?= / += / =`、tab 起的 recipe 行。 */
const makefileMode = {
  name: "makefile",
  startState: () => ({ recipe: false, first: true }),
  token(stream, state) {
    if (stream.sol()) { state.recipe = stream.peek() === "\t"; state.first = true; }
    if (stream.eatSpace()) return null;
    if (stream.peek() === "#") { stream.skipToEnd(); return "comment"; }
    if (stream.eat("$")) {                                        // $(VAR) / ${VAR} / $X
      if (stream.eat("(") || stream.eat("{")) {
        stream.eatWhile(/[^\s)}]+/);
        stream.eat(/[)}]/);
      } else {
        stream.eatWhile(/\w/);
      }
      return "variable-2";
    }
    if (state.first) {
      state.first = false;
      if (stream.match(/^[^\s:=#$]+(?=\s*(?:::|:))/, false)) { stream.eatWhile(/[^\s:]/); return "def"; }
      if (stream.match(/^[A-Za-z_][\w.]*(?=\s*[:+?]?=)/, false)) { stream.eatWhile(/[\w.]/); return "variable-2"; }
    }
    if (state.recipe && stream.match(/^[^\s#$\-@+]+/, false)) {  // recipe 行的命令名
      stream.eatWhile(/[^\s#$\-@+]+/);
      return "keyword";
    }
    if (stream.match(/^[:+?]?=/)) return "operator";              // := / ?= / += / =
    if (stream.eat(":")) return "operator";                       // target: deps
    stream.next();
    return null;
  }
};

/** 名字（去前导点的整名，或首段）→ 语言标签。跟后端 `files.rs` 的 `text_lang_by_name` 同口径。 */
const TAG_BY_NAME = {
  env: "env",
  gitignore: "gitignore", dockerignore: "gitignore", npmignore: "gitignore", gitattributes: "gitignore",
  editorconfig: "properties", properties: "properties", ini: "properties",
  makefile: "makefile", mk: "makefile",
  dockerfile: "dockerfile"
};

/** 按扩展名选语言扩展。识别不了 ⇒ 返回空数组（纯文本，没高亮）。 */
function langForExt(ext) {
  switch (ext) {
    case "js": case "mjs": case "cjs": case "jsx":
      return javascript({ jsx: true });
    case "ts": case "mts": case "cts": case "tsx":
      return javascript({ typescript: true, jsx: ext === "tsx" });
    case "py": case "pyw":
      return python();
    case "rs":
      return rust();
    case "go":
      return go();
    case "c": case "h": case "cc": case "cpp": case "cxx": case "hpp": case "hh":
      return cpp();
    case "css":
      return css();
    case "html": case "htm": case "svelte": case "vue":
      return html();
    case "json": case "jsonc": case "json5":
      return json();
    case "yaml": case "yml":
      return yaml();
    case "md": case "markdown":
      return markdown();
    case "xml": case "svg": case "xsl": case "rss":
      return xml();
    case "sql":
      return sql();
    case "java":
      return java();
    case "php":
      return php();
    case "sh": case "bash": case "zsh": case "ksh":
      return StreamLanguage.define(shell);
    case "toml":
      return StreamLanguage.define(toml);
    default:
      return [];
  }
}

/** 语言标签 → 语言扩展。名字类的标签走专用 mode，其余标签（后端对普通文件给的就是扩展名）当扩展名。 */
function langForTag(tag) {
  switch (String(tag || "").toLowerCase()) {
    case "env": case "dotenv": case "properties": case "editorconfig": case "ini": case "conf":
      return StreamLanguage.define(properties);
    case "gitignore": case "dockerignore": case "npmignore": case "gitattributes":
      return StreamLanguage.define(gitignoreMode);
    case "makefile": case "mk":
      return StreamLanguage.define(makefileMode);
    case "dockerfile":
      return StreamLanguage.define(dockerFile);
    default:
      return langForExt(String(tag || "").toLowerCase());
  }
}

/** 按文件名（+ 可选的后端 `lang` 标签）选语言扩展。识别不了 ⇒ 空数组（纯文本，没高亮）。
 *  `.env` / `.gitignore` / `Makefile` 这类**给不出扩展名**的，靠名字表认（跟 agentd `files.rs` 同一套名字）。 */
function langFor(filename, tag) {
  const raw = String(filename || "").toLowerCase();
  const name = raw.slice(raw.lastIndexOf("/") + 1);
  const stem = name.replace(/^\.+/, "");                     // .env.local → env.local
  const nameTag = TAG_BY_NAME[name.replace(/\./, "")] || TAG_BY_NAME[stem] ||
                  TAG_BY_NAME[stem.split(".")[0]] || "";
  // 后端标签优先（它认得内容），其次是文件名，最后才是扩展名。
  const tagLang = String(tag || "").toLowerCase();
  if (nameTag) return langForTag(nameTag);
  if (tagLang && tagLang !== "text") return langForTag(tagLang);
  const m = /\.([A-Za-z0-9]+)$/.exec(name);
  return langForExt(m ? m[1].toLowerCase() : "");
}

/** 页面当前是不是暗色（跟随 `prefers-color-scheme`）。 */
function isDark() {
  return !!(window.matchMedia && window.matchMedia("(prefers-color-scheme: dark)").matches);
}

/* ── 缺行时的整行剪切 / 复制 / 合并行（CodeMirror 没内置，对齐 VS Code 习惯）──
   这些只在「光标没选中任何字符」时接管；有选区就返回 false，让原生 ⌘X/⌘C 和默认行为走。 */

/** ⌘X（无选区）⇒ 剪切整行进剪贴板（VS Code 习惯）。 */
function cutLine(view) {
  const sel = view.state.selection;
  if (sel.ranges.some(r => !r.empty)) return false;   // 有选区 ⇒ 让原生剪切走
  const doc = view.state.doc;
  const texts = [], changes = [], newRanges = [];
  let pos = 0;
  sel.ranges.forEach((r, i) => {
    const line = doc.lineAt(r.head);
    // 删整行 + 它后面的换行；是最后一行就连前面的换行一起删（不留空行）。
    let from = line.from, to = line.to;
    if (to < doc.length) to += 1;
    else if (from > 0) from -= 1;
    texts.push(line.text);
    changes.push({ from, to });
    newRanges.push(EditorSelection.cursor(Math.max(0, from - (i ? changes.slice(0, i).reduce((n, c) => n + (c.to - c.from), 0) : 0))));
  });
  const text = texts.join("\n");
  try { navigator.clipboard && navigator.clipboard.writeText(text); } catch (e) {}
  view.dispatch({ changes, selection: EditorSelection.create(newRanges), scrollIntoView: true, userEvent: "delete.cut" });
  return true;
}

/** ⌘C（无选区）⇒ 复制整行进剪贴板（不动文档）。 */
function copyLine(view) {
  const sel = view.state.selection;
  if (sel.ranges.some(r => !r.empty)) return false;   // 有选区 ⇒ 让原生复制走
  const doc = view.state.doc;
  const texts = sel.ranges.map(r => doc.lineAt(r.head).text);
  try { navigator.clipboard && navigator.clipboard.writeText(texts.join("\n")); } catch (e) {}
  return true;
}

/** ⌘J ⇒ 把下一行并到本行（中间留一个空格；VS Code 的 join lines）。 */
function joinLines(view) {
  const sel = view.state.selection;
  const doc = view.state.doc, changes = [];
  const seen = new Set();
  sel.ranges.forEach(r => {
    const line = doc.lineAt(r.head);
    if (line.number >= doc.lines) return;
    if (seen.has(line.number)) return;
    seen.add(line.number);
    const next = doc.line(line.number + 1);
    changes.push({ from: line.to, to: next.from, insert: " " });
  });
  if (!changes.length) return false;
  view.dispatch({ changes, scrollIntoView: true, userEvent: "delete.join" });
  return true;
}

export {
  EditorView, EditorState, EditorSelection, keymap, basicSetup,
  lineNumbers, highlightActiveLine, highlightActiveLineGutter,
  drawSelection, rectangularSelection, crosshairCursor,
  defaultKeymap, history, historyKeymap, indentWithTab,
  deleteLine, moveLineUp, moveLineDown, toggleComment,
  indentMore, indentLess, undo, redo,
  copyLineDown, copyLineUp, deleteToLineEnd, deleteToLineStart,
  insertBlankLine, selectLine, transposeChars,
  searchKeymap, selectNextOccurrence, selectSelectionMatches,
  syntaxHighlighting, defaultHighlightStyle, HighlightStyle, tags,
  javascript, python, rust, go, cpp, css, html, json, yaml, markdown, xml, sql, java, php,
  StreamLanguage, shell, toml,
  oneDark, langFor, langForTag, isDark, cutLine, copyLine, joinLines,
};

/* ── 重新打包（改了上面的导出 / 要加语言包时跑这条）──
   cd frontend && ./node_modules/.bin/esbuild \
     codemirror-entry.js --bundle --minify --format=iife \
     --global-name=CM --target=es2020 \
     --outfile=../agentd/src/ui/vendor/codemirror.js
   （⚠️ 入口只能是这一份 `frontend/codemirror-entry.js`：esbuild 按**入口文件所在目录**
     往上找 node_modules，指到 `agentd/src/ui/vendor/` 下会报一堆 Could not resolve。
     2026-11-14 清工程债时删掉了 vendor 下那份逐字节相同的副本 —— **源只有这里一份**，
     别再往 `agentd/src/ui/vendor/` 拷第二份：两份靠人同步，改一处忘一处。
     产物 1.0MB，挂 window.CM。）
*/
