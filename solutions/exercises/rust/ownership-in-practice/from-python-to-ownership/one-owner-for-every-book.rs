#[derive(Debug, Clone, PartialEq)]
pub struct Book {
    pub id: u32,
    pub title: String,
    pub author: String,
    pub pages: u32,
    pub read: bool,
}

pub struct Shelf {
    books: Vec<Book>,
    next_id: u32,
}

impl Default for Shelf {
    fn default() -> Self {
        Shelf {
            books: Vec::new(),
            next_id: 1,
        }
    }
}

impl Shelf {
    /// The shelf keeps the title and author, so it takes them by value.
    pub fn add(&mut self, title: String, author: String, pages: u32) -> u32 {
        let id = self.next_id;
        self.next_id += 1;
        self.books.push(Book {
            id,
            title,
            author,
            pages,
            read: false,
        });
        id
    }

    fn find(&self, id: u32) -> Option<&Book> {
        self.books.iter().find(|book| book.id == id)
    }

    pub fn mark_read(&mut self, id: u32) -> bool {
        match self.books.iter_mut().find(|book| book.id == id) {
            Some(book) => {
                book.read = true;
                true
            }
            None => false,
        }
    }

    pub fn is_read(&self, id: u32) -> Option<bool> {
        self.find(id).map(|book| book.read)
    }

    pub fn by_author(&self, author: &str) -> Vec<&Book> {
        self.books
            .iter()
            .filter(|book| book.author == author)
            .collect()
    }

    pub fn unread_pages(&self) -> u32 {
        self.books
            .iter()
            .filter(|book| !book.read)
            .map(|book| book.pages)
            .sum()
    }
}

/// The book with the most pages; the first one if several tie.
pub fn longest(books: &[Book]) -> Option<&Book> {
    books
        .iter()
        .reduce(|best, book| if book.pages > best.pages { book } else { best })
}
