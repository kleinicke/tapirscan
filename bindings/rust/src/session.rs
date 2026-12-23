//! Preview acceptance workflow over decoded results. It owns no scanner,
//! camera, storage or UI; see `docs/SCAN_SESSIONS.md`.

use crate::{Barcode, Format};

/// Workflow of a [`ScanSession`].
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum ScanSessionMode {
    /// The first acceptance finishes the session.
    #[default]
    Single,
    /// The session is finished explicitly.
    List,
}

/// Accepted units of one format and text, not a count of physical objects.
#[derive(Clone, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub struct ScanEntry {
    /// Symbology of the accepted barcode.
    pub format: Format,
    /// Its exact decoded text.
    pub text: String,
    /// Units accepted, at least one.
    pub quantity: u64,
}

/// A single scan or a list of accepted barcodes.
///
/// The identity of a barcode is its format and exact text. A repeated identity
/// is ignored unless `repeat` is set, which adds one unit and should follow a
/// deliberate user action, never every camera frame.
///
/// ```no_run
/// use tapirscan::{ScanSession, ScanSessionMode};
///
/// # fn run(result: tapirscan::ScanResult) {
/// let mut session = ScanSession::new(ScanSessionMode::List);
/// if let Some(barcode) = result.barcodes.first() {
///     session.accept(barcode, false);
/// }
/// let entries = session.finish().to_vec();
/// # }
/// ```
#[derive(Clone, Debug, Default)]
pub struct ScanSession {
    mode: ScanSessionMode,
    finished: bool,
    entries: Vec<ScanEntry>,
    history: Vec<(Format, String)>,
}

impl ScanSession {
    /// An empty session.
    #[must_use]
    pub fn new(mode: ScanSessionMode) -> Self {
        Self {
            mode,
            ..Self::default()
        }
    }

    /// Workflow selected at construction.
    #[must_use]
    pub fn mode(&self) -> ScanSessionMode {
        self.mode
    }

    /// Whether the session is locked until [`reset`](Self::reset).
    #[must_use]
    pub fn finished(&self) -> bool {
        self.finished
    }

    /// Whether the latest accepted unit can be undone.
    #[must_use]
    pub fn can_undo(&self) -> bool {
        !self.finished && !self.history.is_empty()
    }

    /// Accepted entries in the order of their first acceptance.
    #[must_use]
    pub fn entries(&self) -> &[ScanEntry] {
        &self.entries
    }

    /// Accept one unit of a decoded barcode. Returns `false` for a duplicate
    /// without `repeat`, or a finished session.
    pub fn accept(&mut self, barcode: &Barcode, repeat: bool) -> bool {
        self.accept_text(barcode.format, &barcode.text, repeat)
    }

    /// [`accept`](Self::accept) for a format and text.
    pub fn accept_text(&mut self, format: Format, text: &str, repeat: bool) -> bool {
        if self.finished {
            return false;
        }
        match self.position(format, text) {
            Some(_) if !repeat => return false,
            Some(i) => self.entries[i].quantity += 1,
            None => self.entries.push(ScanEntry {
                format,
                text: text.to_owned(),
                quantity: 1,
            }),
        }
        self.history.push((format, text.to_owned()));
        self.finished = self.mode == ScanSessionMode::Single;
        true
    }

    /// Reverse the latest accepted unit; `false` when empty or finished.
    pub fn undo(&mut self) -> bool {
        if !self.can_undo() {
            return false;
        }
        let Some((format, text)) = self.history.pop() else {
            return false;
        };
        if let Some(i) = self.position(format, &text) {
            if self.entries[i].quantity == 1 {
                self.entries.remove(i);
            } else {
                self.entries[i].quantity -= 1;
            }
        }
        true
    }

    /// Lock acceptance and return the entries. Does not stop a camera.
    pub fn finish(&mut self) -> &[ScanEntry] {
        self.finished = true;
        &self.entries
    }

    /// Begin an empty session in the same mode.
    pub fn reset(&mut self) {
        *self = Self::new(self.mode);
    }

    fn position(&self, format: Format, text: &str) -> Option<usize> {
        self.entries
            .iter()
            .position(|e| e.format == format && e.text == text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const QR: Format = Format::QrCode;

    fn quantities(session: &ScanSession) -> Vec<(&str, u64)> {
        session
            .entries()
            .iter()
            .map(|e| (e.text.as_str(), e.quantity))
            .collect()
    }

    #[test]
    fn single_locks_on_the_first_acceptance() {
        let mut session = ScanSession::default();
        assert!(!session.undo());
        assert!(session.accept_text(QR, "", false));
        assert!(session.finished() && !session.can_undo());
        assert!(!session.accept_text(QR, "next", false));
        assert!(!session.accept_text(QR, "", true));
        session.reset();
        assert!(!session.finished() && session.entries().is_empty());
        assert_eq!(session.mode(), ScanSessionMode::Single);
    }

    #[test]
    fn list_keeps_exact_identities_quantities_and_history() {
        let mut session = ScanSession::new(ScanSessionMode::List);
        assert!(session.accept_text(QR, "a", false));
        assert!(!session.accept_text(QR, "a", false));
        assert!(session.accept_text(Format::Ean13, "a", false));
        assert!(session.accept_text(QR, "a", true));
        // A suppressed attempt does not enter the undo history.
        assert!(!session.accept_text(Format::Ean13, "a", false));
        assert_eq!(quantities(&session), [("a", 2), ("a", 1)]);
        assert!(session.undo());
        assert_eq!(quantities(&session), [("a", 1), ("a", 1)]);
        assert!(session.undo());
        assert_eq!(quantities(&session), [("a", 1)]);
        assert!(session.undo());
        assert!(!session.undo());
        for text in ["\u{e9}", "e\u{301}", " \u{e9}"] {
            assert!(session.accept_text(QR, text, false));
        }
        assert_eq!(session.finish().len(), 3);
        assert!(!session.undo() && !session.accept_text(QR, "new", false));
    }
}
