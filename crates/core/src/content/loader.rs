//! Builds the [`Curriculum`] graph from Markdown files.
//!
//! Two sources are supported through one code path: the directory embedded in
//! the binary at compile time (production), or a directory on disk (local
//! authoring, where `CONTENT_DIR=./content` lets you edit lessons and restart
//! without recompiling). Both are flattened to `(relative path, text)` pairs
//! first, so the parser never touches the filesystem.
use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::sync::Arc;

use gray_matter::{Matter, engine::YAML};
use include_dir::{Dir, include_dir};
use serde::Deserialize;
use sha2::{Digest, Sha256};

use super::blocks;
use super::model::*;
use super::search::SearchIndex;

static EMBEDDED: Dir<'static> = include_dir!("$CARGO_MANIFEST_DIR/../../content");

#[derive(Debug, Clone)]
pub enum ContentSource {
    Embedded,
    Disk(std::path::PathBuf),
}

#[derive(Debug, thiserror::Error)]
pub enum ContentError {
    #[error("io error reading content: {0}")]
    Io(#[from] std::io::Error),
    #[error("{file}: missing or invalid front matter: {reason}")]
    FrontMatter { file: String, reason: String },
    #[error(transparent)]
    Block(#[from] blocks::BlockError),
    #[error("{file}: {reason}")]
    Invalid { file: String, reason: String },
    #[error("duplicate slug {slug} ({a} and {b})")]
    DuplicateSlug { slug: String, a: String, b: String },
    #[error("{file}: unknown reference to {kind} '{slug}'")]
    DanglingRef { file: String, kind: &'static str, slug: String },
}

// ---------- front matter shapes ----------

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct TrackFm {
    slug: String,
    title: String,
    description: String,
    #[serde(default = "default_icon")]
    icon: String,
    /// Required for a core track; must be absent on an elective.
    #[serde(default)]
    phase: Option<u8>,
    #[serde(default)]
    elective: bool,
}

impl TrackFm {
    /// A core track sits in a phase (1 or later); an elective sits outside
    /// the phases, so a phase on one would be silently ignored: refuse it.
    fn checked_phase(&self, file: &str) -> Result<Option<u8>, ContentError> {
        let reason = match (self.elective, self.phase) {
            (false, Some(p)) if p >= 1 => return Ok(Some(p)),
            (true, None) => return Ok(None),
            (false, Some(_)) => "phase must be 1 or later",
            (false, None) => "missing `phase` (or mark the track `elective: true`)",
            (true, Some(_)) => "an elective track is not part of a phase: remove `phase`",
        };
        Err(ContentError::FrontMatter { file: file.into(), reason: reason.into() })
    }
}
fn default_icon() -> String {
    "book".into()
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ModuleFm {
    slug: String,
    title: String,
    description: String,
    #[serde(default)]
    prerequisites: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct LessonFm {
    slug: String,
    title: String,
    description: String,
    #[serde(default = "default_minutes")]
    minutes: u32,
    #[serde(default)]
    difficulty: Difficulty,
    #[serde(default)]
    tags: Vec<String>,
    #[serde(default)]
    problems: Vec<String>,
}
fn default_minutes() -> u32 {
    25
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ProblemFm {
    slug: String,
    title: String,
    difficulty: Difficulty,
    #[serde(default)]
    patterns: Vec<String>,
    #[serde(default)]
    lists: Vec<String>,
    #[serde(default)]
    companies: Vec<String>,
    #[serde(default)]
    order: u32,
    #[serde(default)]
    lesson: Option<String>,
    #[serde(default)]
    hints: Vec<String>,
    signatures: HashMap<String, Signature>,
    tests: Vec<TestCase>,
    #[serde(default = "default_problem_time_limit")]
    time_limit_ms: u32,
}
fn default_problem_time_limit() -> u32 {
    4000
}

// ---------- file collection ----------

/// Markdown, and the recorded solution traces of problem walkthroughs.
fn wanted(path: &Path) -> bool {
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
    name.ends_with(".md") || name.ends_with(".trace.json")
}

fn collect_embedded(dir: &Dir<'static>, out: &mut BTreeMap<String, String>) {
    for f in dir.files() {
        if wanted(f.path())
            && let Some(text) = f.contents_utf8()
        {
            out.insert(f.path().to_string_lossy().replace('\\', "/"), text.to_string());
        }
    }
    for d in dir.dirs() {
        collect_embedded(d, out);
    }
}

fn collect_disk(root: &Path, dir: &Path, out: &mut BTreeMap<String, String>) -> std::io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if path.is_dir() {
            collect_disk(root, &path, out)?;
        } else if wanted(&path) {
            let rel = path.strip_prefix(root).unwrap_or(&path).to_string_lossy().replace('\\', "/");
            out.insert(rel, std::fs::read_to_string(&path)?);
        }
    }
    Ok(())
}

fn parse<T: for<'de> Deserialize<'de>>(file: &str, text: &str) -> Result<(T, String), ContentError> {
    let matter = Matter::<YAML>::new();
    let parsed =
        matter.parse::<T>(text).map_err(|e| ContentError::FrontMatter { file: file.into(), reason: e.to_string() })?;
    let data =
        parsed.data.ok_or_else(|| ContentError::FrontMatter { file: file.into(), reason: "no front matter".into() })?;
    Ok((data, parsed.content))
}

/// Ordering prefix "03-foo" -> 3. Files without a prefix sort last.
fn order_of(segment: &str) -> u32 {
    segment.split('-').next().and_then(|n| n.parse().ok()).unwrap_or(u32::MAX)
}

// ---------- build ----------

pub fn load_curriculum(source: &ContentSource) -> Result<Arc<Curriculum>, ContentError> {
    let mut files = BTreeMap::new();
    match source {
        ContentSource::Embedded => collect_embedded(&EMBEDDED, &mut files),
        ContentSource::Disk(root) => collect_disk(root, root, &mut files)?,
    }
    build(files)
}

/// Builds a curriculum from `(path relative to content/, text)` pairs; how
/// unit tests make a small curriculum without touching the filesystem.
#[cfg(test)]
pub(crate) fn curriculum_from_files<'a>(
    files: impl IntoIterator<Item = (&'a str, &'a str)>,
) -> Result<Arc<Curriculum>, ContentError> {
    build(files.into_iter().map(|(p, t)| (p.to_string(), t.to_string())).collect())
}

fn build(files: BTreeMap<String, String>) -> Result<Arc<Curriculum>, ContentError> {
    let mut hasher = Sha256::new();
    for (path, text) in &files {
        hasher.update(path.as_bytes());
        hasher.update(text.as_bytes());
    }
    let version: String = hasher.finalize().iter().take(8).map(|b| format!("{b:02x}")).collect();

    let mut search = SearchIndex::default();

    // --- problems first so lessons can validate references ---
    let mut problems: Vec<Arc<Problem>> = Vec::new();
    let mut problems_by_slug: HashMap<String, Arc<Problem>> = HashMap::new();
    for (path, text) in files.iter().filter(|(p, _)| p.starts_with("problems/")) {
        let (fm, body): (ProblemFm, String) = match parse(path, text) {
            Ok(v) => v,
            Err(e) if lenient() => {
                eprintln!("warning: skipping {path}: {e} (lenient mode)");
                continue;
            }
            Err(e) => return Err(e),
        };
        let (statement, solution) = split_solution(&body);
        if fm.signatures.is_empty() {
            return Err(ContentError::Invalid { file: path.clone(), reason: "needs at least one signature".into() });
        }
        if fm.tests.is_empty() {
            return Err(ContentError::Invalid { file: path.clone(), reason: "needs at least one test".into() });
        }
        let p = Arc::new(Problem {
            slug: fm.slug.clone(),
            title: fm.title,
            difficulty: fm.difficulty,
            patterns: fm.patterns,
            lists: fm.lists,
            companies: fm.companies,
            order: fm.order,
            lesson: fm.lesson,
            statement,
            hints: fm.hints,
            solution,
            signatures: fm.signatures,
            tests: fm.tests,
            time_limit_ms: fm.time_limit_ms,
        });
        if let Some(prev) = problems_by_slug.insert(fm.slug.clone(), p.clone()) {
            return Err(ContentError::DuplicateSlug {
                slug: prev.slug.clone(),
                a: path.clone(),
                b: "another problem".into(),
            });
        }
        search.add("problem", &p.slug, &p.title, &p.patterns.join(", "), &p.patterns, &p.statement);
        problems.push(p);
    }
    problems.sort_by(|a, b| a.order.cmp(&b.order).then_with(|| a.title.cmp(&b.title)));

    // --- tracks / modules / lessons ---
    // Group by directory: tracks/<t>/track.md, tracks/<t>/<m>/module.md, tracks/<t>/<m>/<l>.md
    let mut track_dirs: BTreeMap<String, ()> = BTreeMap::new();
    for path in files.keys().filter(|p| p.starts_with("tracks/")) {
        let parts: Vec<&str> = path.split('/').collect();
        if parts.len() >= 3 {
            track_dirs.insert(parts[1].to_string(), ());
        }
    }

    let mut tracks: Vec<Track> = Vec::new();
    let mut lessons: HashMap<String, Arc<Lesson>> = HashMap::new();
    let mut lesson_slug_to_file: HashMap<String, String> = HashMap::new();
    // Every lesson in order, with the reading path it belongs to (None: the
    // core curriculum; Some(track): that elective on its own), for prev/next.
    let mut ordered: Vec<(Arc<Lesson>, Option<String>)> = Vec::new();

    for track_dir in track_dirs.keys() {
        let track_file = format!("tracks/{track_dir}/track.md");
        let Some(track_text) = files.get(&track_file) else {
            if lenient() {
                eprintln!("warning: skipping track dir {track_dir}: missing track.md (lenient mode)");
                continue;
            }
            return Err(ContentError::Invalid { file: track_file.clone(), reason: "missing track.md".into() });
        };
        let (tfm, tintro): (TrackFm, String) = match parse(&track_file, track_text) {
            Ok(v) => v,
            Err(e) if lenient() => {
                eprintln!("warning: skipping track {track_file}: {e} (lenient mode)");
                continue;
            }
            Err(e) => return Err(e),
        };
        let phase = match tfm.checked_phase(&track_file) {
            Ok(p) => p,
            Err(e) if lenient() => {
                eprintln!("warning: skipping track {track_file}: {e} (lenient mode)");
                continue;
            }
            Err(e) => return Err(e),
        };

        let mut module_dirs: BTreeMap<String, ()> = BTreeMap::new();
        for path in files.keys().filter(|p| p.starts_with(&format!("tracks/{track_dir}/"))) {
            let parts: Vec<&str> = path.split('/').collect();
            if parts.len() == 4 {
                module_dirs.insert(parts[2].to_string(), ());
            }
        }

        let mut modules: Vec<Module> = Vec::new();
        for module_dir in module_dirs.keys() {
            let module_file = format!("tracks/{track_dir}/{module_dir}/module.md");
            let Some(module_text) = files.get(&module_file) else {
                if lenient() {
                    eprintln!("warning: skipping module dir {module_dir}: missing module.md (lenient mode)");
                    continue;
                }
                return Err(ContentError::Invalid { file: module_file.clone(), reason: "missing module.md".into() });
            };
            let (mfm, mintro): (ModuleFm, String) = match parse(&module_file, module_text) {
                Ok(v) => v,
                Err(e) if lenient() => {
                    eprintln!("warning: skipping module {module_file}: {e} (lenient mode)");
                    continue;
                }
                Err(e) => return Err(e),
            };
            let module_slug = format!("{}/{}", tfm.slug, mfm.slug);

            let mut lesson_files: Vec<&String> = files
                .keys()
                .filter(|p| p.starts_with(&format!("tracks/{track_dir}/{module_dir}/")) && !p.ends_with("/module.md"))
                .collect();
            lesson_files.sort_by_key(|p| order_of(p.rsplit('/').next().unwrap_or("")));

            let mut summaries = Vec::new();
            for (li, lfile) in lesson_files.iter().enumerate() {
                let (lfm, lbody): (LessonFm, String) = match parse(lfile, &files[*lfile]) {
                    Ok(v) => v,
                    Err(e) if lenient() => {
                        eprintln!("warning: skipping lesson {lfile}: {e} (lenient mode)");
                        continue;
                    }
                    Err(e) => return Err(e),
                };
                let slug = format!("{module_slug}/{}", lfm.slug);
                if let Some(prev) = lesson_slug_to_file.insert(slug.clone(), (*lfile).clone()) {
                    return Err(ContentError::DuplicateSlug { slug, a: prev, b: (*lfile).clone() });
                }
                for p in &lfm.problems {
                    if !problems_by_slug.contains_key(p) {
                        if lenient() {
                            eprintln!("warning: {lfile}: unknown problem '{p}' (lenient mode)");
                            continue;
                        }
                        return Err(ContentError::DanglingRef {
                            file: (*lfile).clone(),
                            kind: "problem",
                            slug: p.clone(),
                        });
                    }
                }
                let extracted = match blocks::extract(lfile, &lbody) {
                    Ok(v) => v,
                    Err(e) if lenient() => {
                        eprintln!("warning: skipping lesson {lfile}: {e} (lenient mode)");
                        lesson_slug_to_file.remove(&slug);
                        continue;
                    }
                    Err(e) => return Err(ContentError::Block(e)),
                };
                let toc = blocks::headings(&extracted.public_body);
                let summary = LessonSummary {
                    slug: slug.clone(),
                    title: lfm.title.clone(),
                    description: lfm.description.clone(),
                    minutes: lfm.minutes,
                    difficulty: lfm.difficulty.clone(),
                    tags: lfm.tags.clone(),
                    has_exercise: !extracted.exercises.is_empty(),
                    has_quiz: extracted.quiz.is_some(),
                    has_viz: extracted.has_viz,
                    order: li as u32,
                };
                search.add("lesson", &slug, &lfm.title, &lfm.description, &lfm.tags, &extracted.public_body);
                let lesson = Arc::new(Lesson {
                    summary: summary.clone(),
                    track_slug: tfm.slug.clone(),
                    track_title: tfm.title.clone(),
                    module_slug: module_slug.clone(),
                    module_title: mfm.title.clone(),
                    body: extracted.public_body,
                    toc,
                    quiz_question_count: extracted.quiz.as_ref().map(|q| q.questions.len()).unwrap_or(0),
                    exercises: extracted.exercises,
                    quiz: extracted.quiz,
                    problems: lfm.problems,
                    prev: None,
                    next: None,
                });
                ordered.push((lesson, tfm.elective.then(|| tfm.slug.clone())));
                summaries.push(summary);
            }
            // A fold from 0.0: a float `sum` of nothing is -0.0.
            let hours = summaries.iter().fold(0.0, |h, l| h + l.minutes as f32) / 60.0;
            modules.push(Module {
                slug: module_slug,
                track_slug: tfm.slug.clone(),
                title: mfm.title,
                description: mfm.description,
                order: order_of(module_dir),
                prerequisites: mfm.prerequisites,
                intro: mintro.trim().to_string(),
                lessons: summaries,
                estimated_hours: (hours * 10.0).round() / 10.0,
            });
        }
        if modules.is_empty() && lenient() {
            eprintln!("warning: track {} has no modules yet (lenient mode)", tfm.slug);
            continue;
        }
        let lesson_count = modules.iter().map(|m| m.lessons.len()).sum();
        let hours: f32 = modules.iter().fold(0.0, |h, m| h + m.estimated_hours);
        tracks.push(Track {
            slug: tfm.slug,
            title: tfm.title,
            description: tfm.description,
            icon: tfm.icon,
            phase,
            elective: tfm.elective,
            order: order_of(track_dir),
            intro: tintro.trim().to_string(),
            modules,
            lesson_count,
            estimated_hours: (hours * 10.0).round() / 10.0,
        });
    }

    // Validate module prerequisites reference real modules.
    let module_slugs: std::collections::HashSet<String> =
        tracks.iter().flat_map(|t| t.modules.iter().map(|m| m.slug.clone())).collect();
    for t in &tracks {
        for m in &t.modules {
            for p in &m.prerequisites {
                if !module_slugs.contains(p) {
                    if lenient() {
                        eprintln!("warning: {}: unknown prerequisite module '{p}' (lenient mode)", m.slug);
                        continue;
                    }
                    return Err(ContentError::DanglingRef { file: m.slug.clone(), kind: "module", slug: p.clone() });
                }
            }
        }
    }

    // Link prev/next along each reading path (tracks are already sorted by
    // dir): the core curriculum is one path, and each elective is its own, so
    // finishing a core track never leads into an elective nor out of one.
    let mut paths: BTreeMap<Option<String>, Vec<Arc<Lesson>>> = BTreeMap::new();
    for (lesson, path) in ordered {
        paths.entry(path).or_default().push(lesson);
    }
    let lesson_ref = |l: &Lesson| LessonRef { slug: l.summary.slug.clone(), title: l.summary.title.clone() };
    for path in paths.values() {
        for (i, lesson) in path.iter().enumerate() {
            let mut l = (**lesson).clone();
            l.prev = i.checked_sub(1).map(|j| lesson_ref(&path[j]));
            l.next = path.get(i + 1).map(|n| lesson_ref(n));
            lessons.insert(l.summary.slug.clone(), Arc::new(l));
        }
    }

    // Validate problem -> lesson references now that lessons exist.
    for p in &problems {
        if let Some(ls) = &p.lesson
            && !lessons.contains_key(ls)
        {
            if lenient() {
                eprintln!("warning: problems/{}.md: unknown lesson '{ls}' (lenient mode)", p.slug);
                continue;
            }
            return Err(ContentError::DanglingRef {
                file: format!("problems/{}.md", p.slug),
                kind: "lesson",
                slug: ls.clone(),
            });
        }
    }

    // Links in prose: every `/learn/...` and `/practice/...` target must be a
    // page that exists. A renamed slug otherwise leaves a 404 that neither the
    // front-matter checks nor the render crawl can see.
    check_links(&tracks, &lessons, &problems)?;

    // Patterns: derived from problems, titled from the pattern lesson if any.
    let mut pattern_map: BTreeMap<String, (Option<String>, usize)> = BTreeMap::new();
    for p in &problems {
        for pat in &p.patterns {
            let e = pattern_map.entry(pat.clone()).or_insert((None, 0));
            e.1 += 1;
        }
    }
    for l in lessons.values() {
        for tag in &l.summary.tags {
            if let Some(t) = tag.strip_prefix("pattern:")
                && let Some(e) = pattern_map.get_mut(t)
            {
                e.0 = Some(l.summary.slug.clone());
            }
        }
    }
    let patterns = pattern_map
        .into_iter()
        .map(|(slug, (lesson, count))| Pattern { title: title_case(&slug), slug, lesson, problem_count: count })
        .collect();

    // --- narrated problem walkthroughs: the solution traces they step through ---
    let mut solution_traces = HashMap::new();
    for (path, text) in
        files.iter().filter(|(p, _)| p.starts_with("problem-walkthroughs/") && p.ends_with(".trace.json"))
    {
        let trace: SolutionTrace = match serde_json::from_str(text) {
            Ok(t) => t,
            Err(e) if lenient() => {
                eprintln!("warning: skipping {path}: {e} (lenient mode)");
                continue;
            }
            Err(e) => return Err(ContentError::FrontMatter { file: path.clone(), reason: e.to_string() }),
        };
        if !problems_by_slug.contains_key(&trace.problem) {
            if lenient() {
                eprintln!("warning: {path}: unknown problem '{}' (lenient mode)", trace.problem);
                continue;
            }
            return Err(ContentError::DanglingRef { file: path.clone(), kind: "problem", slug: trace.problem });
        }
        solution_traces.insert(trace.problem.clone(), Arc::new(trace));
    }

    Ok(Arc::new(Curriculum { tracks, lessons, problems, problems_by_slug, solution_traces, patterns, version, search }))
}

fn check_links(
    tracks: &[Track],
    lessons: &HashMap<String, Arc<Lesson>>,
    problems: &[Arc<Problem>],
) -> Result<(), ContentError> {
    static LINK: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"\]\((/(?:learn|practice)[^)\s#?]*)").expect("valid regex"));
    let mut pages: std::collections::HashSet<String> = ["/learn".to_string(), "/practice".to_string()].into();
    for t in tracks {
        pages.insert(format!("/learn/{}", t.slug));
        pages.extend(t.modules.iter().map(|m| format!("/learn/{}", m.slug)));
    }
    pages.extend(lessons.keys().map(|slug| format!("/learn/{slug}")));
    pages.extend(problems.iter().map(|p| format!("/practice/{}", p.slug)));

    let mut sources: Vec<(String, &str)> = Vec::new();
    for t in tracks {
        sources.push((format!("track {}", t.slug), t.intro.as_str()));
        sources.extend(t.modules.iter().map(|m| (format!("module {}", m.slug), m.intro.as_str())));
    }
    sources.extend(lessons.values().map(|l| (format!("lesson {}", l.summary.slug), l.body.as_str())));
    for p in problems {
        sources.push((format!("problems/{}.md", p.slug), p.statement.as_str()));
        sources.push((format!("problems/{}.md", p.slug), p.solution.as_str()));
    }
    for (file, text) in sources {
        for cap in LINK.captures_iter(text) {
            let target = cap[1].trim_end_matches('/');
            if pages.contains(target) {
                continue;
            }
            if lenient() {
                eprintln!("warning: {file}: link to unknown page '{target}' (lenient mode)");
                continue;
            }
            return Err(ContentError::DanglingRef { file, kind: "page", slug: target.to_string() });
        }
    }
    Ok(())
}

/// `CONTENT_LENIENT=1` downgrades cross-reference errors to warnings so
/// authors can work on lessons and problems concurrently. Never set in CI.
fn lenient() -> bool {
    std::env::var("CONTENT_LENIENT").is_ok_and(|v| v == "1")
}

/// Problem bodies are `statement ... \n## Solution\n ... editorial`.
fn split_solution(body: &str) -> (String, String) {
    match body.find("\n## Solution") {
        Some(i) => (body[..i].trim().to_string(), body[i..].trim().to_string()),
        None => (body.trim().to_string(), String::new()),
    }
}

fn title_case(slug: &str) -> String {
    slug.split('-')
        .map(|w| {
            let mut c = w.chars();
            match c.next() {
                Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The embedded curriculum must always load. This test is the content CI:
    /// a broken front matter or dangling reference fails the build.
    #[test]
    fn embedded_curriculum_loads() {
        let c = load_curriculum(&ContentSource::Embedded).expect("curriculum loads");
        assert!(!c.tracks.is_empty(), "no tracks");
        assert!(c.lesson_count() > 0, "no lessons");
        for t in &c.tracks {
            assert!(!t.modules.is_empty(), "track {} has no modules", t.slug);
            // An elective's modules may be outlined before their lessons
            // are written (it stays off the roadmap until a learner enrols).
            for m in t.modules.iter().filter(|_| !t.elective) {
                assert!(!m.lessons.is_empty(), "module {} has no lessons", m.slug);
            }
        }
    }

    fn track_md(slug: &str, extra: &str) -> String {
        format!("---\nslug: {slug}\ntitle: {slug}\ndescription: A track.\n{extra}---\nIntro.\n")
    }
    const MODULE: &str = "---\nslug: one\ntitle: One\ndescription: A module.\n---\n";
    const LESSON: &str = "---\nslug: first\ntitle: First\ndescription: A lesson.\nminutes: 30\n---\nBody.\n";

    /// Two core tracks around an elective one, each with one lesson.
    fn with_tracks(core_a: &str, elective: &str, core_b: &str) -> Result<Arc<Curriculum>, ContentError> {
        curriculum_from_files([
            ("tracks/01-a/track.md", core_a),
            ("tracks/01-a/01-one/module.md", MODULE),
            ("tracks/01-a/01-one/01-first.md", LESSON),
            ("tracks/02-lang/track.md", elective),
            ("tracks/02-lang/01-one/module.md", MODULE),
            ("tracks/02-lang/01-one/01-first.md", LESSON),
            ("tracks/03-b/track.md", core_b),
            ("tracks/03-b/01-one/module.md", MODULE),
            ("tracks/03-b/01-one/01-first.md", LESSON),
        ])
    }

    #[test]
    fn elective_tracks_load_outside_the_phases() {
        let (a, lang, b) = (
            track_md("a", "phase: 1\n"),
            track_md("lang", "elective: true\nicon: code\n"),
            track_md("b", "phase: 2\n"),
        );
        let c = with_tracks(&a, &lang, &b).expect("loads");
        let t = c.track("lang").unwrap();
        assert!(t.elective);
        assert_eq!(t.phase, None);
        assert_eq!((t.lesson_count, t.estimated_hours), (1, 0.5));
        assert!(c.elective("lang").is_some() && c.elective("a").is_none());
        let a = c.track("a").unwrap();
        assert_eq!((a.elective, a.phase), (false, Some(1)));
        let json = serde_json::to_value(t).unwrap();
        assert_eq!((json["elective"].as_bool(), json["phase"].is_null()), (Some(true), true));

        // The core path skips the elective, which is a path of its own.
        let first_a = c.lesson("a/one/first").unwrap();
        assert_eq!(first_a.next.as_ref().map(|n| n.slug.as_str()), Some("b/one/first"));
        let first_b = c.lesson("b/one/first").unwrap();
        assert_eq!(first_b.prev.as_ref().map(|n| n.slug.as_str()), Some("a/one/first"));
        let lang = c.lesson("lang/one/first").unwrap();
        assert!(lang.prev.is_none() && lang.next.is_none());
    }

    #[test]
    fn phase_is_required_for_core_tracks_and_refused_for_electives() {
        let ok = track_md("a", "phase: 1\n");
        let lang = track_md("lang", "elective: true\n");
        for (bad, why) in [
            (track_md("b", ""), "missing `phase`"),
            (track_md("b", "phase: 0\n"), "phase must be 1 or later"),
            (track_md("b", "elective: true\nphase: 3\n"), "remove `phase`"),
        ] {
            let err = with_tracks(&ok, &lang, &bad).expect_err(why).to_string();
            assert!(err.contains(why) && err.contains("tracks/03-b/track.md"), "{err}");
        }
        let b = track_md("b", "phase: 2\n");
        let err = with_tracks(&ok, &track_md("lang", "elective: yes please\n"), &b).expect_err("not a bool");
        assert!(err.to_string().contains("02-lang"), "{err}");
    }
}
