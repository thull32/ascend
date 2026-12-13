/// A handle to one directory in a [`Tree`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DirId(usize);

#[derive(Debug, PartialEq, Eq)]
pub enum MoveError {
    /// The root has no parent to leave.
    Root,
    /// The destination is the directory itself or somewhere inside it.
    IntoOwnSubtree,
}

/// Links are `DirId`s into `Tree::dirs`, not references: a `Dir` cannot
/// borrow from the `Vec` that owns it.
struct Dir {
    name: String,
    parent: Option<DirId>,
    children: Vec<DirId>,
}

/// An in-memory directory tree. The root's path is "/".
pub struct Tree {
    dirs: Vec<Dir>,
}

impl Default for Tree {
    fn default() -> Self {
        Self::new()
    }
}

impl Tree {
    pub fn new() -> Self {
        let root = Dir {
            name: String::new(),
            parent: None,
            children: Vec::new(),
        };
        Tree { dirs: vec![root] }
    }

    pub fn root(&self) -> DirId {
        DirId(0)
    }

    /// Creates `name` inside `parent` and returns the new directory's id.
    pub fn mkdir(&mut self, parent: DirId, name: &str) -> DirId {
        let id = DirId(self.dirs.len());
        self.dirs.push(Dir {
            name: name.to_string(),
            parent: Some(parent),
            children: Vec::new(),
        });
        self.dirs[parent.0].children.push(id);
        id
    }

    /// The directory's parent, or `None` for the root.
    pub fn parent(&self, id: DirId) -> Option<DirId> {
        self.dirs[id.0].parent
    }

    /// The absolute path, such as "/usr/local/bin" ("/" for the root).
    pub fn path(&self, id: DirId) -> String {
        let mut names = Vec::new();
        let mut cursor = id;
        while let Some(parent) = self.dirs[cursor.0].parent {
            names.push(self.dirs[cursor.0].name.as_str());
            cursor = parent;
        }
        names.reverse();
        format!("/{}", names.join("/"))
    }

    /// The names of the directories directly inside `id`, oldest first.
    pub fn list(&self, id: DirId) -> Vec<&str> {
        self.dirs[id.0]
            .children
            .iter()
            .map(|c| self.dirs[c.0].name.as_str())
            .collect()
    }

    /// Moves `id`, and everything under it, into `new_parent`.
    pub fn mv(&mut self, id: DirId, new_parent: DirId) -> Result<(), MoveError> {
        let Some(old_parent) = self.dirs[id.0].parent else {
            return Err(MoveError::Root);
        };
        // Indices let the tree express a cycle; this walk is what forbids one.
        let mut cursor = Some(new_parent);
        while let Some(dir) = cursor {
            if dir == id {
                return Err(MoveError::IntoOwnSubtree);
            }
            cursor = self.dirs[dir.0].parent;
        }
        self.dirs[old_parent.0].children.retain(|&c| c != id);
        self.dirs[new_parent.0].children.push(id);
        self.dirs[id.0].parent = Some(new_parent);
        Ok(())
    }
}
