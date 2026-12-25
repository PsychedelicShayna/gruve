use gruve_events::Problem;

/// Turns text into sound.
pub trait Voice: Send {
    /// The samples per second that it gives. It never changes.
    fn rate(&self) -> u32;

    /// Speaks one sentence into `sink`, as mono samples in as many parts as it likes.
    ///
    /// `sink` returns false once nobody wants to hear the rest. The voice then returns soon, and
    /// what it returns does not matter. A voice that has to wait longer asks with an empty part.
    fn say(&mut self, sentence: &str, sink: &mut dyn FnMut(&[f32]) -> bool) -> Result<(), Problem>;
}
