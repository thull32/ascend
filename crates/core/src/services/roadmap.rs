//! The personalised roadmap: the full curriculum ordered by phase, with the
//! learner's preferences and progress applied.
//!
//! Ordering rules (simple on purpose — learners should be able to predict it):
//! 1. Phases in order (foundations → senior skills).
//! 2. Within a phase, "priority" modules first, then curriculum order.
//! 3. "Confident" modules are listed but marked skipped; they don't count
//!    toward the remaining-hours estimate.
//! 4. A module whose prerequisites aren't complete is flagged `locked_by`,
//!    but never hidden — adults get to decide.
//! 5. Elective tracks (`elective: true`, e.g. a language track) are never in
//!    a phase. They are listed after the phases in `electives`, in curriculum
//!    order, each with its modules ordered by rules 2–4, and never count
//!    toward `remaining_hours`, `weeks_at_current_pace` or `next_lesson`.
//!    Each one carries its own next lesson once the learner has enrolled.
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use serde::Serialize;

use crate::content::{Curriculum, Track};
use crate::services::progress::{ModulePreference, ProgressSummary};

#[derive(Debug, Serialize)]
pub struct Roadmap {
    pub phases: Vec<RoadmapPhase>,
    pub remaining_hours: f32,
    pub weeks_at_current_pace: f32,
    /// The single next lesson to open.
    pub next_lesson: Option<RoadmapNext>,
    /// Every elective track, enrolled or not, so the page can offer them.
    pub electives: Vec<RoadmapElective>,
}

#[derive(Debug, Serialize)]
pub struct RoadmapNext {
    pub slug: String,
    pub title: String,
    pub module_title: String,
}

#[derive(Debug, Serialize)]
pub struct RoadmapPhase {
    pub phase: u8,
    pub title: String,
    pub modules: Vec<RoadmapModule>,
}

#[derive(Debug, Serialize)]
pub struct RoadmapElective {
    pub track_slug: String,
    pub track_title: String,
    pub description: String,
    pub icon: String,
    pub enrolled: bool,
    pub estimated_hours: f32,
    pub lesson_count: usize,
    /// Lessons of this track the learner has completed.
    pub completed: usize,
    pub modules: Vec<RoadmapModule>,
    /// The first lesson to open in this track; only once enrolled.
    pub next_lesson: Option<RoadmapNext>,
}

#[derive(Debug, Serialize)]
pub struct RoadmapModule {
    pub slug: String,
    pub title: String,
    pub track_slug: String,
    pub track_title: String,
    pub description: String,
    pub estimated_hours: f32,
    pub lesson_count: usize,
    pub completed: usize,
    pub preference: ModulePreference,
    pub locked_by: Vec<String>,
    pub first_incomplete_lesson: Option<String>,
}

pub fn phase_title(phase: u8) -> &'static str {
    match phase {
        1 => "Foundations",
        2 => "Data structures & algorithms",
        3 => "Interview patterns & practice",
        4 => "Systems, networking & databases",
        5 => "System design & big data",
        6 => "AI, modern tooling & senior craft",
        _ => "Beyond",
    }
}

pub struct RoadmapService {
    curriculum: Arc<Curriculum>,
}

impl RoadmapService {
    pub fn new(curriculum: Arc<Curriculum>) -> Self {
        Self { curriculum }
    }

    /// The roadmap with no elective enrolled (anonymous visitors, and any
    /// caller that only needs the core path).
    pub fn build(&self, progress: Option<&ProgressSummary>, weekly_hours: f32) -> Roadmap {
        self.build_for(progress, &HashSet::new(), weekly_hours)
    }

    /// The roadmap for a learner enrolled in the elective tracks `enrolled`
    /// (track slugs; see `ElectiveService::enrolled`).
    pub fn build_for(
        &self,
        progress: Option<&ProgressSummary>,
        enrolled: &HashSet<String>,
        weekly_hours: f32,
    ) -> Roadmap {
        let completed: HashSet<&str> =
            progress.map(|p| p.completed_slugs.iter().map(String::as_str).collect()).unwrap_or_default();
        let prefs: HashMap<&str, ModulePreference> =
            progress.map(|p| p.module_preferences.iter().map(|(k, v)| (k.as_str(), *v)).collect()).unwrap_or_default();
        self.assemble(&completed, &prefs, enrolled, weekly_hours)
    }

    fn assemble(
        &self,
        completed: &HashSet<&str>,
        prefs: &HashMap<&str, ModulePreference>,
        enrolled: &HashSet<String>,
        weekly_hours: f32,
    ) -> Roadmap {
        let mut modules: Vec<RoadmapModule> = Vec::new();
        for t in &self.curriculum.tracks {
            for m in &t.modules {
                let done = m.lessons.iter().filter(|l| completed.contains(l.slug.as_str())).count();
                modules.push(RoadmapModule {
                    slug: m.slug.clone(),
                    title: m.title.clone(),
                    track_slug: t.slug.clone(),
                    track_title: t.title.clone(),
                    description: m.description.clone(),
                    estimated_hours: m.estimated_hours,
                    lesson_count: m.lessons.len(),
                    completed: done,
                    preference: prefs.get(m.slug.as_str()).copied().unwrap_or(ModulePreference::Normal),
                    locked_by: Vec::new(),
                    first_incomplete_lesson: m
                        .lessons
                        .iter()
                        .find(|l| !completed.contains(l.slug.as_str()))
                        .map(|l| l.slug.clone()),
                });
            }
        }
        // Prerequisite locks: a prerequisite counts as satisfied if completed
        // or marked confident.
        let satisfied: HashSet<String> = modules
            .iter()
            .filter(|m| m.completed == m.lesson_count || m.preference == ModulePreference::Confident)
            .map(|m| m.slug.clone())
            .collect();
        let prereqs: HashMap<String, Vec<String>> = self
            .curriculum
            .tracks
            .iter()
            .flat_map(|t| t.modules.iter().map(|m| (m.slug.clone(), m.prerequisites.clone())))
            .collect();
        for m in &mut modules {
            if let Some(p) = prereqs.get(&m.slug) {
                m.locked_by = p.iter().filter(|s| !satisfied.contains(*s)).cloned().collect();
            }
        }

        // Group core modules by phase and elective ones by track.
        let tracks: HashMap<&str, &Track> = self.curriculum.tracks.iter().map(|t| (t.slug.as_str(), t)).collect();
        let mut by_phase: BTreeMap<u8, Vec<RoadmapModule>> = Default::default();
        let mut by_elective: HashMap<String, Vec<RoadmapModule>> = Default::default();
        for m in modules {
            match tracks.get(m.track_slug.as_str()).and_then(|t| t.phase) {
                Some(phase) => by_phase.entry(phase).or_default().push(m),
                None => by_elective.entry(m.track_slug.clone()).or_default().push(m),
            }
        }
        let mut phases = Vec::new();
        let mut remaining_hours = 0.0;
        let mut next: Option<RoadmapNext> = None;
        for (phase, mut mods) in by_phase {
            order(&mut mods);
            for m in mods.iter().filter(|m| m.is_ahead()) {
                remaining_hours += m.remaining_hours();
                if next.is_none() {
                    next = self.next_in(m);
                }
            }
            phases.push(RoadmapPhase { phase, title: phase_title(phase).to_string(), modules: mods });
        }

        let electives = self
            .curriculum
            .tracks
            .iter()
            .filter(|t| t.elective)
            .map(|t| {
                let mut mods = by_elective.remove(&t.slug).unwrap_or_default();
                order(&mut mods);
                let is_enrolled = enrolled.contains(&t.slug);
                RoadmapElective {
                    track_slug: t.slug.clone(),
                    track_title: t.title.clone(),
                    description: t.description.clone(),
                    icon: t.icon.clone(),
                    enrolled: is_enrolled,
                    estimated_hours: t.estimated_hours,
                    lesson_count: t.lesson_count,
                    completed: mods.iter().map(|m| m.completed).sum(),
                    next_lesson: if is_enrolled {
                        mods.iter().filter(|m| m.is_ahead()).find_map(|m| self.next_in(m))
                    } else {
                        None
                    },
                    modules: mods,
                }
            })
            .collect();

        let weeks = if weekly_hours > 0.0 { remaining_hours / weekly_hours } else { 0.0 };
        Roadmap {
            phases,
            remaining_hours: (remaining_hours * 10.0).round() / 10.0,
            weeks_at_current_pace: (weeks * 10.0).round() / 10.0,
            next_lesson: next,
            electives,
        }
    }

    fn next_in(&self, m: &RoadmapModule) -> Option<RoadmapNext> {
        let slug = m.first_incomplete_lesson.as_ref()?;
        let title = self.curriculum.lesson(slug).map(|l| l.summary.title.clone()).unwrap_or_default();
        Some(RoadmapNext { slug: slug.clone(), title, module_title: m.title.clone() })
    }
}

/// Rule 2: priority modules first, otherwise curriculum order (stable sort).
fn order(mods: &mut [RoadmapModule]) {
    mods.sort_by_key(|m| (m.preference != ModulePreference::Priority) as u8);
}

impl RoadmapModule {
    /// Still to do: not marked confident, and not finished.
    fn is_ahead(&self) -> bool {
        self.preference != ModulePreference::Confident && self.completed < self.lesson_count
    }

    fn remaining_hours(&self) -> f32 {
        self.estimated_hours * (1.0 - (self.completed as f32 / self.lesson_count.max(1) as f32))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::content::loader::curriculum_from_files;

    fn track(slug: &str, extra: &str) -> String {
        format!("---\nslug: {slug}\ntitle: Track {slug}\ndescription: About {slug}.\n{extra}---\nIntro.\n")
    }
    fn module(slug: &str) -> String {
        format!("---\nslug: {slug}\ntitle: Module {slug}\ndescription: A module.\n---\n")
    }
    fn lesson(slug: &str) -> String {
        format!("---\nslug: {slug}\ntitle: Lesson {slug}\ndescription: A lesson.\nminutes: 60\n---\nBody.\n")
    }

    /// Core track `core` (phase 1: modules a, b), elective `rust` (modules
    /// x, y) between it and core track `late` (phase 2: module c), and an
    /// elective `go` (module z). Every lesson is an hour.
    fn service() -> RoadmapService {
        let files = [
            ("tracks/01-core/track.md", track("core", "phase: 1\n")),
            ("tracks/01-core/01-a/module.md", module("a")),
            ("tracks/01-core/01-a/01-one.md", lesson("one")),
            ("tracks/01-core/01-a/02-two.md", lesson("two")),
            ("tracks/01-core/02-b/module.md", module("b")),
            ("tracks/01-core/02-b/01-one.md", lesson("one")),
            ("tracks/02-rust/track.md", track("rust", "elective: true\nicon: code\n")),
            ("tracks/02-rust/01-x/module.md", module("x")),
            ("tracks/02-rust/01-x/01-one.md", lesson("one")),
            ("tracks/02-rust/01-x/02-two.md", lesson("two")),
            ("tracks/02-rust/02-y/module.md", module("y")),
            ("tracks/02-rust/02-y/01-one.md", lesson("one")),
            ("tracks/03-late/track.md", track("late", "phase: 2\n")),
            ("tracks/03-late/01-c/module.md", module("c")),
            ("tracks/03-late/01-c/01-one.md", lesson("one")),
            ("tracks/04-go/track.md", track("go", "elective: true\n")),
            ("tracks/04-go/01-z/module.md", module("z")),
            ("tracks/04-go/01-z/01-one.md", lesson("one")),
        ];
        let c = curriculum_from_files(files.iter().map(|(p, t)| (*p, t.as_str()))).expect("loads");
        RoadmapService::new(c)
    }

    fn build(s: &RoadmapService, completed: &[&str], prefs: &[(&str, ModulePreference)], enrolled: &[&str]) -> Roadmap {
        let completed: HashSet<&str> = completed.iter().copied().collect();
        let prefs: HashMap<&str, ModulePreference> = prefs.iter().copied().collect();
        let enrolled: HashSet<String> = enrolled.iter().map(|s| s.to_string()).collect();
        s.assemble(&completed, &prefs, &enrolled, 2.0)
    }

    #[test]
    fn electives_stay_out_of_the_phases_and_the_estimate() {
        let s = service();
        for r in [s.build(None, 2.0), build(&s, &[], &[], &["rust", "go"])] {
            let phase_modules: Vec<Vec<&str>> =
                r.phases.iter().map(|p| p.modules.iter().map(|m| m.slug.as_str()).collect()).collect();
            assert_eq!(phase_modules, [vec!["core/a", "core/b"], vec!["late/c"]]);
            assert_eq!(r.phases.iter().map(|p| p.phase).collect::<Vec<_>>(), [1, 2]);
            // Four core hours, at two a week.
            assert_eq!((r.remaining_hours, r.weeks_at_current_pace), (4.0, 2.0));
            assert_eq!(r.next_lesson.as_ref().map(|n| n.slug.as_str()), Some("core/a/one"));
        }
        // With the core path done, nothing is next: an elective is never the
        // roadmap's next lesson, enrolled or not.
        let all_core = ["core/a/one", "core/a/two", "core/b/one", "late/c/one"];
        let r = build(&s, &all_core, &[], &["rust"]);
        assert!(r.next_lesson.is_none());
        assert_eq!(r.remaining_hours, 0.0);
        assert_eq!(r.electives[0].next_lesson.as_ref().map(|n| n.slug.as_str()), Some("rust/x/one"));
    }

    #[test]
    fn every_elective_is_listed_and_only_an_enrolled_one_has_a_next_lesson() {
        let s = service();
        let r = s.build(None, 8.0);
        let listed: Vec<(&str, bool)> = r.electives.iter().map(|e| (e.track_slug.as_str(), e.enrolled)).collect();
        assert_eq!(listed, [("rust", false), ("go", false)]);
        let rust = &r.electives[0];
        assert_eq!(
            (rust.track_title.as_str(), rust.description.as_str(), rust.icon.as_str()),
            ("Track rust", "About rust.", "code")
        );
        assert_eq!((rust.lesson_count, rust.estimated_hours, rust.completed), (3, 3.0, 0));
        assert_eq!(rust.modules.iter().map(|m| m.slug.as_str()).collect::<Vec<_>>(), ["rust/x", "rust/y"]);
        assert!(r.electives.iter().all(|e| e.next_lesson.is_none()));

        let r = build(&s, &["rust/x/one"], &[], &["rust"]);
        let (rust, go) = (&r.electives[0], &r.electives[1]);
        assert!(rust.enrolled && !go.enrolled);
        assert_eq!(rust.completed, 1);
        assert_eq!(rust.modules[0].completed, 1);
        let next = rust.next_lesson.as_ref().unwrap();
        assert_eq!(
            (next.slug.as_str(), next.title.as_str(), next.module_title.as_str()),
            ("rust/x/two", "Lesson two", "Module x")
        );
        assert!(go.next_lesson.is_none(), "not enrolled");
        // Progress shows on an elective the learner has not enrolled in.
        let r = build(&s, &["go/z/one"], &[], &[]);
        assert_eq!((r.electives[1].completed, r.electives[1].modules[0].completed), (1, 1));
    }

    #[test]
    fn an_electives_next_lesson_follows_the_module_preferences() {
        let s = service();
        // Priority pulls module y first.
        let r = build(&s, &[], &[("rust/y", ModulePreference::Priority)], &["rust"]);
        assert_eq!(r.electives[0].modules.iter().map(|m| m.slug.as_str()).collect::<Vec<_>>(), ["rust/y", "rust/x"]);
        assert_eq!(r.electives[0].next_lesson.as_ref().map(|n| n.slug.as_str()), Some("rust/y/one"));
        // Confident skips module x.
        let r = build(&s, &[], &[("rust/x", ModulePreference::Confident)], &["rust"]);
        assert_eq!(r.electives[0].next_lesson.as_ref().map(|n| n.slug.as_str()), Some("rust/y/one"));
        // Everything done or skipped: nothing next.
        let r = build(&s, &["rust/y/one"], &[("rust/x", ModulePreference::Confident)], &["rust"]);
        assert!(r.electives[0].next_lesson.is_none());
        // Elective preferences never touch the core estimate.
        assert_eq!(r.remaining_hours, 4.0);
    }

    #[test]
    fn serialises_electives_alongside_the_phases() {
        let r = service().build(None, 8.0);
        let json = serde_json::to_value(&r).unwrap();
        let e = &json["electives"][0];
        for key in [
            "track_slug",
            "track_title",
            "description",
            "icon",
            "enrolled",
            "estimated_hours",
            "lesson_count",
            "completed",
            "modules",
            "next_lesson",
        ] {
            assert!(e.get(key).is_some(), "missing {key}: {e}");
        }
        assert_eq!(e["modules"][0]["first_incomplete_lesson"], "rust/x/one");
    }
}
