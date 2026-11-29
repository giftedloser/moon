//! Turning a slice of a line into what gets drawn: tabs expanded to their
//! stops, with a map from source bytes to drawn bytes so cursors,
//! selections and clicks land on the right character.

use moon_text::movement::char_width;

/// One display row's text as drawn, and how it maps back to the source.
#[derive(Clone, Debug, Default)]
pub struct RowText {
    /// The drawn text (tabs replaced by spaces).
    pub display: String,
    /// For each source char boundary in the row: (source byte offset from
    /// the row start, display byte offset). Ends with the row's end.
    pub map: Vec<(usize, usize)>,
}

impl RowText {
    /// `text` is the row's source; `col0` the display column it starts at
    /// (rows after a wrap continue the line's tab stops).
    pub fn new(text: &str, col0: usize, tab: usize) -> Self {
        let mut display = String::with_capacity(text.len());
        let mut map = Vec::with_capacity(text.len() + 1);
        let mut col = col0;
        for (i, c) in text.char_indices() {
            map.push((i, display.len()));
            let w = char_width(c, col, tab);
            if c == '\t' {
                display.extend(std::iter::repeat_n(' ', w));
            } else if c.is_control() {
                // Control characters show as a middle dot.
                display.push('·');
            } else {
                display.push(c);
            }
            col += w;
        }
        map.push((text.len(), display.len()));
        Self { display, map }
    }

    /// Display offset for a source offset (rounded down to a char).
    pub fn to_display(&self, src: usize) -> usize {
        match self.map.binary_search_by_key(&src, |m| m.0) {
            Ok(i) => self.map[i].1,
            Err(i) => self.map[i.saturating_sub(1)].1,
        }
    }

    /// Source offset for a display offset (the char it falls in, or the
    /// nearer edge of a tab).
    pub fn to_source(&self, disp: usize) -> usize {
        match self.map.binary_search_by_key(&disp, |m| m.1) {
            Ok(i) => self.map[i].0,
            Err(i) => {
                let (lo, hi) = (
                    self.map[i.saturating_sub(1)],
                    self.map[i.min(self.map.len() - 1)],
                );
                if disp - lo.1 <= hi.1.saturating_sub(disp) {
                    lo.0
                } else {
                    hi.0
                }
            }
        }
    }
}

/// Display column where byte `at` of `line` starts.
pub fn column_at(line: &str, at: usize, tab: usize) -> usize {
    let mut col = 0;
    for c in line[..at.min(line.len())].chars() {
        col += char_width(c, col, tab);
    }
    col
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tabs_map_both_ways() {
        let r = RowText::new("a\tb", 0, 4);
        assert_eq!(r.display, "a   b");
        assert_eq!(r.to_display(1), 1);
        assert_eq!(r.to_display(2), 4);
        assert_eq!(r.to_source(4), 2);
        assert_eq!(r.to_source(2), 1);
        assert_eq!(r.to_source(3), 2);
        let r = RowText::new("é\tx", 0, 4);
        assert_eq!(r.display, "é   x");
        assert_eq!(r.to_display(3), "é   ".len());
    }
}
