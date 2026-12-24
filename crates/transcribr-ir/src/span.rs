use thiserror::Error;

/// Identifies one tie, slur, or tuplet bracket. Ties/slurs/tuplets are
/// stored as a start id and a matching stop id rather than independent
/// start/stop flags, so a start can never be emitted without a stop: the
/// only way to get a `SpanId` is from a `SpanRegistry`, and the registry
/// refuses to finish while any id is still open.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct SpanId(u32);

#[derive(Error, Debug, PartialEq, Eq)]
pub enum SpanError {
    #[error("span {0:?} closed twice, or closed without being opened")]
    NotOpen(SpanId),
    #[error("{0} span(s) opened but never closed: {1:?}")]
    UnclosedSpans(usize, Vec<SpanId>),
}

#[derive(Default)]
pub struct SpanRegistry {
    next: u32,
    open: Vec<SpanId>,
}

impl SpanRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn open(&mut self) -> SpanId {
        let id = SpanId(self.next);
        self.next += 1;
        self.open.push(id);
        id
    }

    pub fn close(&mut self, id: SpanId) -> Result<(), SpanError> {
        match self.open.iter().position(|open_id| *open_id == id) {
            Some(index) => {
                self.open.remove(index);
                Ok(())
            }
            None => Err(SpanError::NotOpen(id)),
        }
    }

    /// Consumes the registry. Errors if any span opened through it is
    /// still unclosed.
    pub fn finish(self) -> Result<(), SpanError> {
        if self.open.is_empty() {
            Ok(())
        } else {
            Err(SpanError::UnclosedSpans(self.open.len(), self.open))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn closing_an_open_span_succeeds() {
        let mut reg = SpanRegistry::new();
        let id = reg.open();
        assert!(reg.close(id).is_ok());
        assert!(reg.finish().is_ok());
    }

    #[test]
    fn unclosed_span_fails_finish() {
        let mut reg = SpanRegistry::new();
        let _id = reg.open();
        assert!(matches!(reg.finish(), Err(SpanError::UnclosedSpans(1, _))));
    }

    #[test]
    fn double_close_fails() {
        let mut reg = SpanRegistry::new();
        let id = reg.open();
        reg.close(id).unwrap();
        assert_eq!(reg.close(id), Err(SpanError::NotOpen(id)));
    }

    #[test]
    fn closing_unopened_id_fails() {
        let mut a = SpanRegistry::new();
        let mut b = SpanRegistry::new();
        let id_from_b = b.open();
        assert_eq!(a.close(id_from_b), Err(SpanError::NotOpen(id_from_b)));
    }
}
