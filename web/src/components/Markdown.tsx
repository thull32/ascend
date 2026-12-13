// Renders lesson/problem Markdown. Special fenced blocks (viz/exercise/quiz/
// mermaid) are dispatched to interactive components; everything else goes
// through remark/rehype. Heavy children are lazy so a plain-text lesson never
// pays for the editor or Mermaid.
import { lazy, Suspense, useMemo, type ComponentProps } from "react";
import ReactMarkdown from "react-markdown";
import rehypeHighlight from "rehype-highlight";
import rehypeKatex from "rehype-katex";
import rehypeSlug from "rehype-slug";
import remarkGfm from "remark-gfm";
import remarkMath from "remark-math";
import { Link } from "react-router";
import { Spinner } from "./ui";
import { escapeCurrency } from "../lib/markdown";
import { cn } from "../lib/utils";

/** Quiz text as lesson prose has it (`.prose-ascend`): inline code spans styled alike, and a token longer than the line wraps. */
const TEXT_CODE = "break-words [&_code]:font-mono [&_:not(pre)>code]:rounded [&_:not(pre)>code]:bg-elev-2 [&_:not(pre)>code]:px-[0.3em] [&_:not(pre)>code]:py-[0.05em] [&_:not(pre)>code]:text-[0.9em]";

const Mermaid = lazy(() => import("./Mermaid"));
const VizBlock = lazy(() => import("../viz/VizBlock"));
const ExerciseBlock = lazy(() => import("./Exercise"));
const QuizBlock = lazy(() => import("./Quiz"));

interface Props {
  source: string;
  /** Lesson slug, needed by exercise/quiz blocks to persist results. */
  lessonSlug?: string;
  className?: string;
}

type CodeProps = ComponentProps<"code"> & { node?: unknown };

export function Markdown({ source, lessonSlug, className }: Props) {
  const components = useMemo(
    () => ({
      a({ href, children, ...rest }: ComponentProps<"a">) {
        if (href && href.startsWith("/")) {
          return (
            <Link to={href} {...(rest as object)}>
              {children}
            </Link>
          );
        }
        return (
          <a href={href} target={href?.startsWith("http") ? "_blank" : undefined} rel="noreferrer" {...rest}>
            {children}
          </a>
        );
      },
      pre({ children, ...rest }: ComponentProps<"pre">) {
        // Intercept special fences: react-markdown gives <pre><code class="language-x">.
        const child = Array.isArray(children) ? children[0] : children;
        if (child && typeof child === "object" && "props" in child) {
          const props = (child as { props: CodeProps }).props;
          const lang = /language-([\w-]+)/.exec(String(props.className ?? ""))?.[1];
          const raw = String(props.children ?? "").replace(/\n$/, "");
          if (lang === "mermaid") return <Suspense fallback={<Spinner />}><Mermaid source={raw} /></Suspense>;
          if (lang === "viz") return <Suspense fallback={<Spinner />}><VizBlock source={raw} lessonSlug={lessonSlug} /></Suspense>;
          if (lang === "exercise") return <Suspense fallback={<Spinner />}><ExerciseBlock source={raw} lessonSlug={lessonSlug} /></Suspense>;
          if (lang === "quiz") return <Suspense fallback={<Spinner />}><QuizBlock source={raw} lessonSlug={lessonSlug} /></Suspense>;
        }
        return <pre {...rest}>{children}</pre>;
      },
    }),
    [lessonSlug],
  );

  const prepared = useMemo(() => escapeCurrency(source), [source]);
  return (
    <div className={className}>
      <ReactMarkdown
        remarkPlugins={[remarkGfm, remarkMath]}
        rehypePlugins={[rehypeSlug, rehypeKatex, [rehypeHighlight, { detect: false, ignoreMissing: true }]]}
        components={components}
      >
        {prepared}
      </ReactMarkdown>
    </div>
  );
}

// Short Markdown for quiz questions, options and explanations. These strings
// were plain text until language lessons needed code in them, so only the
// constructs that help there are parsed: inline code, fenced code (highlighted
// like lessons) and links. Everything else stays literal text: no emphasis
// (`__lt__`, `10**6` and `h*t, *ot` are all in existing quizzes), no maths
// (`$1`), no GFM (`~5 ms`, `|`), no HTML (`Vec<T>`), no backslash escapes
// (regexes), no entities, and no line-start syntax (`> 5`, `- 1`, `#`,
// indented code). Inline mode, for options, also keeps fences out, so the
// result is never more than one paragraph's inline content.
const TEXT_DISABLED = [
  "attention",
  "autolink",
  "blockQuote",
  "characterEscape",
  "characterReference",
  "codeIndented",
  "definition",
  "headingAtx",
  "htmlFlow",
  "htmlText",
  "labelStartImage",
  "list",
  "setextUnderline",
  "thematicBreak",
];

function textOnly(this: { data: (key?: string) => unknown }, options?: { inline?: boolean }) {
  const data = this.data() as { micromarkExtensions?: unknown[] };
  const disabled = options?.inline ? [...TEXT_DISABLED, "codeFenced"] : TEXT_DISABLED;
  (data.micromarkExtensions ??= []).push({ disable: { null: disabled } });
}

const textComponents = {
  a({ href, children }: ComponentProps<"a">) {
    if (href && href.startsWith("/")) return <Link to={href} className="text-accent underline">{children}</Link>;
    return (
      <a href={href} target="_blank" rel="noreferrer" className="text-accent underline">
        {children}
      </a>
    );
  },
  pre({ children }: ComponentProps<"pre">) {
    return <pre className="my-2 overflow-x-auto rounded-lg border border-line bg-code p-3 font-mono text-xs font-normal leading-relaxed">{children}</pre>;
  },
  p({ children }: ComponentProps<"p">) {
    return <p className="[&:not(:first-child)]:mt-2">{children}</p>;
  },
};

const inlineComponents = {
  ...textComponents,
  // Options sit inside a label next to a radio button: inline content only.
  p({ children }: ComponentProps<"p">) {
    return <>{children}</>;
  },
  a({ children }: ComponentProps<"a">) {
    return <>{children}</>;
  },
};

// Inline content whose links stay links: exercise hints, which no label wraps.
const inlineLinkComponents = { ...inlineComponents, a: textComponents.a };

/**
 * Renders a quiz question, option or explanation, or an exercise's hint, title or rule. See
 * `TEXT_DISABLED`. `inline` renders inline content only and drops links, because a quiz option sits
 * inside a label; `links` keeps them where nothing wraps the text.
 */
export function MarkdownText({ source, inline, links, className }: { source: string; inline?: boolean; links?: boolean; className?: string }) {
  const Tag = inline ? "span" : "div";
  return (
    <Tag className={cn(TEXT_CODE, className)}>
      <ReactMarkdown
        remarkPlugins={[[textOnly, { inline }]]}
        rehypePlugins={inline ? [] : [[rehypeHighlight, { detect: false, ignoreMissing: true }]]}
        components={inline ? (links ? inlineLinkComponents : inlineComponents) : textComponents}
      >
        {source}
      </ReactMarkdown>
    </Tag>
  );
}
