pub struct Parser<'a> {
    input: &'a str,
    pos: usize,
}

impl<'a> Parser<'a> {
    pub fn new(input: &'a str) -> Parser<'a> {
        Parser { input, pos: 0 }
    }

    /// The next whitespace-separated word, borrowed from the input.
    pub fn next_word(&mut self) -> Option<&'a str> {
        let rest = self.input[self.pos..].trim_start();
        let start = self.input.len() - rest.len();
        let len = rest.find(char::is_whitespace).unwrap_or(rest.len());
        self.pos = start + len;
        (len > 0).then(|| &self.input[start..start + len])
    }
}

fn main() {
    let request = String::from("GET /orders HTTP/1.1");
    let mut parser = Parser::new(&request);
    let method = parser.next_word();
    let path = parser.next_word();
    println!("{method:?} {path:?}");
}
