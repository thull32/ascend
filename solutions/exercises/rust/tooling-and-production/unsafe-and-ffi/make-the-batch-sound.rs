/// How many event ids a batch holds before it is flushed.
pub const CAPACITY: usize = 8;

/// Event ids waiting to be flushed, kept inline so that recording an event
/// never allocates.
pub struct EventBatch {
    ids: [u64; CAPACITY],
    // Invariant: len <= CAPACITY, and ids[..len] are the recorded ids. Private,
    // so only the methods below can change it, and each one keeps it.
    len: usize,
}

impl Default for EventBatch {
    fn default() -> Self {
        Self::new()
    }
}

impl EventBatch {
    pub fn new() -> Self {
        EventBatch {
            ids: [0; CAPACITY],
            len: 0,
        }
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Records `id`, or hands it back when the batch is full.
    pub fn push(&mut self, id: u64) -> Result<(), u64> {
        if self.len == CAPACITY {
            return Err(id);
        }
        // SAFETY: len <= CAPACITY is the invariant and len != CAPACITY was
        // checked above, so len < CAPACITY is in bounds.
        unsafe { *self.ids.get_unchecked_mut(self.len) = id };
        self.len += 1;
        Ok(())
    }

    /// The `i`th recorded id, or `None` past the end.
    pub fn get(&self, i: usize) -> Option<u64> {
        if i < self.len {
            // SAFETY: i < len <= CAPACITY, so i is in bounds of `ids`.
            Some(unsafe { *self.ids.get_unchecked(i) })
        } else {
            None
        }
    }

    /// Keeps the first `len` ids. Like `Vec::truncate`, a `len` at or above
    /// the current length changes nothing.
    pub fn truncate(&mut self, len: usize) {
        self.len = self.len.min(len);
    }

    pub fn clear(&mut self) {
        self.len = 0;
    }

    pub fn as_slice(&self) -> &[u64] {
        // SAFETY: len <= CAPACITY is the invariant, so the range is in bounds.
        unsafe { self.ids.get_unchecked(..self.len) }
    }
}
