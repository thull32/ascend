use std::path::Path;
use std::{fs, io};

/// A lesson file: front matter between `---` lines, then Markdown.
pub struct Lesson<'a> {
    pub slug: &'a str,
    pub body: &'a str,
    pub headings: Vec<&'a str>,
}

impl<'a> Lesson<'a> {
    pub fn parse(source: &'a str) -> Option<Lesson<'a>> {
        let (front, body) = source.strip_prefix("---\n")?.split_once("\n---\n")?;
        let slug = front.lines().find_map(|l| l.strip_prefix("slug: "))?;
        let headings = body.lines().filter_map(|l| l.strip_prefix("## ")).collect();
        Some(Lesson { slug, body, headings })
    }
}

pub struct Curriculum<'a> {
    pub lessons: Vec<Lesson<'a>>,
}

pub fn load(dir: &Path) -> io::Result<Curriculum<'_>> {
    let mut lessons = Vec::new();
    for entry in fs::read_dir(dir)? {
        let source = fs::read_to_string(entry?.path())?;
        if let Some(lesson) = Lesson::parse(&source) {
            lessons.push(lesson);
        }
    }
    Ok(Curriculum { lessons })
}
