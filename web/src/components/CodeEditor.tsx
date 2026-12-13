import CodeMirror from "@uiw/react-codemirror";
import { indentLess, insertTab } from "@codemirror/commands";
import { javascript } from "@codemirror/lang-javascript";
import { python } from "@codemirror/lang-python";
import { indentUnit } from "@codemirror/language";
import { lintGutter, setDiagnostics, type Diagnostic as CmDiagnostic } from "@codemirror/lint";
import { Prec, type Extension, type Text } from "@codemirror/state";
import { oneDark } from "@codemirror/theme-one-dark";
import { EditorView, keymap } from "@codemirror/view";
import { useEffect, useMemo, useState } from "react";

/** Languages the browser can run (see `runner/`). */
export type Language = "python" | "javascript" | "typescript";
/** Everything the editor can show; Rust and Go run on the server. */
export type EditorLanguage = Language | "rust" | "go";

/** A compiler finding to mark in the editor, 1-based like the compilers report. */
export interface EditorMarker {
  severity: "error" | "warning";
  line: number;
  column: number;
  end_line: number;
  end_column: number;
  message: string;
  code?: string | null;
}

interface Props {
  value: string;
  onChange?: (v: string) => void;
  language: EditorLanguage;
  height?: string;
  readOnly?: boolean;
  /** Turns on the lint gutter; the markers are replaced whenever this changes. */
  markers?: EditorMarker[];
  /** The view, once created, for callers that move the cursor. */
  onView?: (view: EditorView) => void;
  "aria-label"?: string;
}

const lightTheme = EditorView.theme({
  "&": { backgroundColor: "var(--code-bg)", color: "var(--fg)" },
  ".cm-gutters": { backgroundColor: "var(--bg-elev-2)", color: "var(--fg-muted)", border: "none" },
  ".cm-activeLine": { backgroundColor: "rgba(0,0,0,0.04)" },
  ".cm-activeLineGutter": { backgroundColor: "rgba(0,0,0,0.06)" },
});

// Go is tab-indented by convention (gofmt): Tab inserts a tab at the cursor
// and new lines indent with tabs. Everything else indents with 4 spaces (the
// basic setup's `tabSize`).
const goIndent: Extension = [
  Prec.highest(indentUnit.of("\t")),
  Prec.highest(keymap.of([{ key: "Tab", run: insertTab, shift: indentLess }])),
];

// Rust and Go grammars are loaded on first use, so lessons in Python and
// JavaScript do not download them.
const loaded: Partial<Record<"rust" | "go", Extension>> = {};
async function loadLanguage(language: "rust" | "go"): Promise<Extension> {
  if (!loaded[language]) {
    loaded[language] = language === "rust" ? (await import("@codemirror/lang-rust")).rust() : (await import("@codemirror/lang-go")).go();
  }
  return loaded[language]!;
}

function useLanguageExtension(language: EditorLanguage): Extension | null {
  const eager = useMemo<Extension | null>(() => {
    if (language === "python") return python();
    if (language === "javascript" || language === "typescript") return javascript({ typescript: language === "typescript" });
    return loaded[language] ?? null;
  }, [language]);
  const [lazy, setLazy] = useState<{ language: EditorLanguage; ext: Extension } | null>(null);
  useEffect(() => {
    if (eager || (language !== "rust" && language !== "go")) return;
    let live = true;
    void loadLanguage(language).then((ext) => live && setLazy({ language, ext }));
    return () => {
      live = false;
    };
  }, [eager, language]);
  return eager ?? (lazy?.language === language ? lazy.ext : null);
}

/** Converts 1-based line/column spans to document offsets, clamped to the
 *  document (the code may have changed since it was compiled). A span with no
 *  width covers the word at its start, so it can be underlined. */
export function markerRange(doc: Text, m: Pick<EditorMarker, "line" | "column" | "end_line" | "end_column">): { from: number; to: number } {
  const clampLine = (n: number) => Math.min(Math.max(n, 1), doc.lines);
  const start = doc.line(clampLine(m.line));
  const from = start.from + Math.min(Math.max(m.column - 1, 0), start.length);
  let to = from;
  if (m.end_line > 0) {
    const end = doc.line(clampLine(m.end_line));
    to = end.from + Math.min(Math.max(m.end_column - 1, 0), end.length);
  }
  if (to <= from) {
    to = from;
    const text = doc.sliceString(from, start.to);
    const word = /^\w+/.exec(text);
    if (word) to = from + word[0].length;
  }
  return { from, to };
}

export function CodeEditor({ value, onChange, language, height = "320px", readOnly, markers, onView, "aria-label": ariaLabel }: Props) {
  const dark = typeof document !== "undefined" && !document.documentElement.classList.contains("light");
  const lang = useLanguageExtension(language);
  const [view, setView] = useState<EditorView | null>(null);
  const linting = markers !== undefined;
  const extensions = useMemo(() => {
    const ext: Extension[] = [EditorView.lineWrapping];
    if (lang) ext.push(lang);
    if (language === "go") ext.push(goIndent);
    if (linting) ext.push(lintGutter());
    if (ariaLabel) ext.push(EditorView.contentAttributes.of({ "aria-label": ariaLabel }));
    return ext;
  }, [lang, language, linting, ariaLabel]);

  useEffect(() => {
    if (!view || !markers) return;
    const diagnostics: CmDiagnostic[] = markers
      .filter((m) => m.line > 0)
      .map((m) => ({ ...markerRange(view.state.doc, m), severity: m.severity, message: m.message, source: m.code ?? undefined }));
    view.dispatch(setDiagnostics(view.state, diagnostics));
  }, [view, markers]);

  return (
    <div className="overflow-hidden rounded-lg border border-line">
      <CodeMirror
        value={value}
        height={height}
        theme={dark ? oneDark : lightTheme}
        extensions={extensions}
        onChange={onChange}
        readOnly={readOnly}
        onCreateEditor={(v) => {
          setView(v);
          onView?.(v);
        }}
        basicSetup={{ lineNumbers: true, foldGutter: false, highlightActiveLine: true, autocompletion: false, tabSize: 4 }}
        indentWithTab
      />
    </div>
  );
}
