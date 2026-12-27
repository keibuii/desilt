//! What a terminal shows, for the tests that run `clean` on one.

/// A terminal of a size, with all that ever scrolled out of it. Knows only what the list
/// uses.
pub struct Model {
    size: [usize; 2],
    /// The last ones are on the screen.
    pub rows: Vec<String>,
    cursor: usize,
}

impl Model {
    /// What it shows after everything in `written` was written to it.
    pub fn of(written: &str, size: [usize; 2]) -> Model {
        let rows = vec![String::new(); size[0]];
        let cursor = 0;
        let mut model = Model { size, rows, cursor };
        let mut parts = written.split("\x1b[");
        model.write(parts.next().unwrap_or_default());
        for part in parts {
            // The last one may not have arrived whole.
            let Some(end) = part.find(|c: char| c.is_ascii_alphabetic()) else {
                break;
            };
            model.obey(&part[end..=end], part[..end].parse().unwrap_or(1));
            model.write(&part[end + 1..]);
        }
        model
    }

    /// The cursor cannot leave the screen, so what scrolled out of it stays as it is.
    fn obey(&mut self, code: &str, count: usize) {
        let top = self.rows.len() - self.size[0];
        match code {
            "A" => self.cursor = self.cursor.saturating_sub(count).max(top),
            "B" => self.cursor = (self.cursor + count).min(self.rows.len() - 1),
            "K" => self.rows[self.cursor].clear(),
            _ => {}
        }
    }

    /// Every text of the list starts in the first column or goes on where the last one
    /// ended.
    fn write(&mut self, text: &str) {
        for c in text.chars().filter(|&c| c != '\r') {
            let is_full = self.rows[self.cursor].chars().count() == self.size[1];
            if c == '\n' || is_full {
                self.cursor += 1;
                let count = self.rows.len().max(self.cursor + 1);
                self.rows.resize(count, String::new());
            }
            if c != '\n' {
                self.rows[self.cursor].push(c);
            }
        }
    }

    /// The entries of the list between `question` and the cursor, each in one line. `None` when
    /// the question is not on the screen, or stands above it once more.
    pub fn entries(&self, question: &str) -> Option<Vec<String>> {
        let top = self.rows.len() - self.size[0];
        let at = self.rows.iter().position(|row| row.contains(question))?;
        if at < top {
            return None;
        }
        let mut entries: Vec<String> = Vec::new();
        // While the list is drawn again the cursor is above it.
        for row in self.rows.get(at + 1..self.cursor).unwrap_or_default() {
            let is_new = row.starts_with("> [") || row.starts_with("  [");
            match entries.last_mut() {
                Some(last) if !is_new => last.push_str(row.trim_start()),
                // The question may take several rows.
                None if !is_new => {}
                Some(_) | None => entries.push(row.clone()),
            }
        }
        Some(entries)
    }

    /// In how many rows it stands, on the screen or above.
    pub fn count(&self, part: &str) -> usize {
        self.rows.iter().filter(|row| row.contains(part)).count()
    }
}
