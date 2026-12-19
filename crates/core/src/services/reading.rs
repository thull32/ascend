//! Reading position: how far into a lesson the learner has read.
//!
//! A lesson's sections are its level-2 headings (the `level == 2` entries
//! of `lesson.toc`, whose ids the lesson page puts on the rendered
//! headings). The furthest heading a learner has scrolled past is stored in
//! `lesson_progress.read_position` (m0022) and only moves forward
//! ([`super::progress::ProgressService::advance_position`]). An advance
//! counts as a section read, for the day's count and the streak, only when
//! it comes at least [`READ_GAP_SECONDS`] after the one before it.
//!
//! Minutes are estimated from the lesson's own length: the share of the
//! body that lies after a heading, times the lesson's stated minutes.
use serde::Serialize;

use crate::content::model::Lesson;

/// An advance sooner than this after the previous one (or after the lesson
/// was first opened) moves the position but is not counted as reading.
pub const READ_GAP_SECONDS: i32 = 20;

/// One section of a lesson: a level-2 heading and where it starts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Section<'a> {
    pub id: &'a str,
    pub title: &'a str,
    /// Byte offset of the heading line in `lesson.body`.
    pub start: usize,
}

/// The lesson's sections in order. The toc is built from the same body by
/// the same rules (fenced code is skipped), so the n-th level-2 heading
/// line is the n-th level-2 toc entry.
pub fn sections(lesson: &Lesson) -> Vec<Section<'_>> {
    let mut starts = Vec::new();
    let mut in_fence = false;
    let mut offset = 0;
    for line in lesson.body.split_inclusive('\n') {
        let text = line.trim_end_matches(['\n', '\r']);
        if text.trim_start().starts_with("```") {
            in_fence = !in_fence;
        } else if !in_fence && is_level_two(text) {
            starts.push(offset);
        }
        offset += line.len();
    }
    lesson
        .toc
        .iter()
        .filter(|h| h.level == 2)
        .zip(starts)
        .map(|(h, start)| Section { id: &h.id, title: &h.text, start })
        .collect()
}

/// `## Title`, not `###`: two hashes, whitespace, then text.
fn is_level_two(line: &str) -> bool {
    line.strip_prefix("##")
        .is_some_and(|rest| rest.starts_with([' ', '\t']) && !rest.trim().trim_end_matches('#').trim().is_empty())
}

/// Where `id` falls among the lesson's sections; `None` if it is not one
/// of them (unknown, a level-3 heading, or gone since the content changed).
pub fn section_index(lesson: &Lesson, id: &str) -> Option<usize> {
    lesson.toc.iter().filter(|h| h.level == 2).position(|h| h.id == id)
}

/// A section heading to continue at.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct ContinueAt {
    pub id: String,
    pub title: String,
}

/// How far into a lesson a learner is, and how long the rest should take.
#[derive(Debug, Clone, Default, Serialize, PartialEq, Eq)]
pub struct Estimate {
    /// The furthest section reached, where reading picks up again; `None`
    /// before the first one (start at the top).
    pub continue_at: Option<ContinueAt>,
    /// Sections reached so far, counting the one to continue at.
    pub sections_reached: usize,
    pub sections_total: usize,
    /// The rest of the lesson from where to continue, at least 1.
    pub minutes_left: u32,
    /// The section to read next (from the top, the part before the first
    /// heading that has any text), at least 1.
    pub next_section_minutes: u32,
}

/// The estimate for `lesson` with the stored position `position`. A
/// position the lesson no longer has is treated as none.
pub fn estimate(lesson: &Lesson, position: Option<&str>) -> Estimate {
    let sections = sections(lesson);
    let total = lesson.body.len().max(1);
    let minutes = lesson.summary.minutes;
    let share = |from: usize, to: usize| -> u32 {
        let part = to.saturating_sub(from) as f64 / total as f64;
        ((part * f64::from(minutes)).round() as u32).max(1)
    };
    let index = position.and_then(|id| sections.iter().position(|s| s.id == id));
    match index {
        Some(i) => {
            let here = &sections[i];
            let next = sections.get(i + 1).map_or(lesson.body.len(), |s| s.start);
            Estimate {
                continue_at: Some(ContinueAt { id: here.id.to_string(), title: here.title.to_string() }),
                sections_reached: i + 1,
                sections_total: sections.len(),
                minutes_left: share(here.start, lesson.body.len()),
                next_section_minutes: share(here.start, next),
            }
        }
        None => {
            // From the top: the opening text, or the first section when
            // the lesson starts with a heading.
            let first_end = sections
                .iter()
                .map(|s| s.start)
                .find(|&start| !lesson.body[..start].trim().is_empty())
                .unwrap_or(lesson.body.len());
            Estimate {
                continue_at: None,
                sections_reached: 0,
                sections_total: sections.len(),
                minutes_left: minutes.max(1),
                next_section_minutes: share(0, first_end),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::content::blocks;
    use crate::content::model::{Difficulty, LessonSummary};

    fn lesson(body: &str, minutes: u32) -> Lesson {
        Lesson {
            summary: LessonSummary {
                slug: "t/m/l".into(),
                title: "L".into(),
                description: String::new(),
                minutes,
                difficulty: Difficulty::Easy,
                tags: Vec::new(),
                has_exercise: false,
                has_quiz: false,
                has_viz: false,
                order: 0,
            },
            track_slug: "t".into(),
            track_title: "T".into(),
            module_slug: "t/m".into(),
            module_title: "M".into(),
            body: body.to_string(),
            toc: blocks::headings(body),
            exercises: Vec::new(),
            quiz: None,
            quiz_question_count: 0,
            problems: Vec::new(),
            prev: None,
            next: None,
        }
    }

    #[test]
    fn sections_are_the_level_two_headings_outside_code() {
        let body = "Intro.\n\n## First: one\n\ntext\n\n### Detail\n\n```\n## not a heading\n```\n\n## Second\n\nmore\n## First: one\n";
        let l = lesson(body, 10);
        let s = sections(&l);
        let ids: Vec<&str> = s.iter().map(|s| s.id).collect();
        assert_eq!(ids, ["first-one", "second", "first-one-1"]);
        for section in &s {
            assert!(body[section.start..].starts_with("## "), "{section:?}");
        }
        assert_eq!(section_index(&l, "second"), Some(1));
        assert_eq!(section_index(&l, "detail"), None, "a level-3 heading is not a section");
        assert_eq!(section_index(&l, "nope"), None);
    }

    #[test]
    fn minutes_follow_the_share_of_the_body() {
        // 100 bytes of intro, then two sections of 200 and 700 bytes.
        let intro = format!("{}\n", "a".repeat(99));
        let one = format!("## One\n{}\n", "b".repeat(192));
        let two = format!("## Two\n{}\n", "c".repeat(692));
        let body = format!("{intro}{one}{two}");
        assert_eq!(body.len(), 1000);
        let l = lesson(&body, 40);

        let start = estimate(&l, None);
        assert_eq!((&start.continue_at, start.sections_reached, start.sections_total), (&None, 0, 2));
        assert_eq!((start.minutes_left, start.next_section_minutes), (40, 4));

        let at_one = estimate(&l, Some("one"));
        assert_eq!(at_one.continue_at, Some(ContinueAt { id: "one".into(), title: "One".into() }));
        assert_eq!(at_one.sections_reached, 1);
        assert_eq!((at_one.minutes_left, at_one.next_section_minutes), (36, 8));

        let at_two = estimate(&l, Some("two"));
        assert_eq!((at_two.minutes_left, at_two.next_section_minutes, at_two.sections_reached), (28, 28, 2));

        assert_eq!(estimate(&l, Some("gone")), start, "a heading that is gone reads as no position");
    }

    /// Every lesson of the real curriculum: each level-2 toc entry is found
    /// in the body, in order, at a line that is that very heading. A
    /// mismatch would make `estimate` lose positions `section_index` accepts.
    #[test]
    fn every_lesson_s_sections_line_up_with_its_toc() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../content");
        let curriculum =
            crate::content::load_curriculum(&crate::content::ContentSource::Disk(dir)).expect("content loads");
        assert!(curriculum.lessons.len() > 100, "the real curriculum, not a fixture");
        for (slug, lesson) in &curriculum.lessons {
            let toc: Vec<_> = lesson.toc.iter().filter(|h| h.level == 2).collect();
            let found = sections(lesson);
            assert_eq!(found.len(), toc.len(), "{slug}: sections {found:?}, toc {toc:?}");
            for (section, heading) in found.iter().zip(&toc) {
                let line = lesson.body[section.start..].lines().next().unwrap_or_default();
                let raw = line.strip_prefix("##").unwrap_or(line).trim().trim_end_matches('#').trim();
                assert_eq!(blocks::plain_heading_text(raw), heading.text, "{slug}: line {line:?}");
                assert_eq!(section.id, heading.id, "{slug}");
            }
        }
    }

    #[test]
    fn a_tiny_share_is_still_a_minute() {
        let body = format!("## One\nx\n## Two\n{}", "y".repeat(5000));
        let l = lesson(&body, 10);
        let e = estimate(&l, None);
        assert_eq!(e.next_section_minutes, 1, "the lesson starts with a heading: the first section is next");
        let e = estimate(&l, Some("one"));
        assert_eq!((e.next_section_minutes, e.minutes_left), (1, 10));
        let empty = lesson("No headings at all.", 0);
        assert_eq!((estimate(&empty, None).minutes_left, estimate(&empty, None).sections_total), (1, 0));
    }
}
