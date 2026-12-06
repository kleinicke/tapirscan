//! Built-in bitmap font for the human-readable text: printable ASCII on a
//! grid 5 pixels wide, 7 high above the baseline and 2 below it for
//! descenders. Characters outside printable ASCII are drawn as a hollow box.

/// Glyph width in font pixels.
pub(crate) const WIDTH: usize = 5;
/// Rows above the baseline: the height of digits and capitals.
pub(crate) const ASCENT: usize = 7;
/// All rows of a glyph, descenders included.
pub(crate) const HEIGHT: usize = 9;
/// Distance from one character to the next in font pixels.
pub(crate) const ADVANCE: usize = 6;

type Glyph = [u8; HEIGHT];

const BOX: Glyph = [31, 17, 17, 17, 17, 17, 31, 0, 0];

/// Rows from the top, bit 4 the leftmost pixel; from the space to `~`.
#[rustfmt::skip]
const GLYPHS: [Glyph; 95] = [
    [0, 0, 0, 0, 0, 0, 0, 0, 0],            // space
    [4, 4, 4, 4, 4, 0, 4, 0, 0],            // !
    [10, 10, 10, 0, 0, 0, 0, 0, 0],         // "
    [10, 10, 31, 10, 31, 10, 10, 0, 0],     // #
    [4, 15, 20, 14, 5, 30, 4, 0, 0],        // $
    [24, 25, 2, 4, 8, 19, 3, 0, 0],         // %
    [12, 18, 20, 8, 21, 18, 13, 0, 0],      // &
    [4, 4, 8, 0, 0, 0, 0, 0, 0],            // '
    [2, 4, 8, 8, 8, 4, 2, 0, 0],            // (
    [8, 4, 2, 2, 2, 4, 8, 0, 0],            // )
    [0, 4, 21, 14, 21, 4, 0, 0, 0],         // *
    [0, 4, 4, 31, 4, 4, 0, 0, 0],           // +
    [0, 0, 0, 0, 0, 12, 4, 8, 0],           // ,
    [0, 0, 0, 31, 0, 0, 0, 0, 0],           // -
    [0, 0, 0, 0, 0, 12, 12, 0, 0],          // .
    [0, 1, 2, 4, 8, 16, 0, 0, 0],           // /
    [14, 17, 19, 21, 25, 17, 14, 0, 0],     // 0 (slashed, apart from O)
    [4, 12, 4, 4, 4, 4, 14, 0, 0],          // 1
    [14, 17, 1, 2, 4, 8, 31, 0, 0],         // 2
    [31, 2, 4, 2, 1, 17, 14, 0, 0],         // 3
    [2, 6, 10, 18, 31, 2, 2, 0, 0],         // 4
    [31, 16, 30, 1, 1, 17, 14, 0, 0],       // 5
    [6, 8, 16, 30, 17, 17, 14, 0, 0],       // 6
    [31, 1, 2, 4, 8, 8, 8, 0, 0],           // 7
    [14, 17, 17, 14, 17, 17, 14, 0, 0],     // 8
    [14, 17, 17, 15, 1, 2, 12, 0, 0],       // 9
    [0, 12, 12, 0, 12, 12, 0, 0, 0],        // :
    [0, 12, 12, 0, 12, 4, 8, 0, 0],         // ;
    [2, 4, 8, 16, 8, 4, 2, 0, 0],           // <
    [0, 0, 31, 0, 31, 0, 0, 0, 0],          // =
    [8, 4, 2, 1, 2, 4, 8, 0, 0],            // >
    [14, 17, 1, 2, 4, 0, 4, 0, 0],          // ?
    [14, 17, 1, 13, 21, 21, 14, 0, 0],      // @
    [14, 17, 17, 31, 17, 17, 17, 0, 0],     // A
    [30, 17, 17, 30, 17, 17, 30, 0, 0],     // B
    [14, 17, 16, 16, 16, 17, 14, 0, 0],     // C
    [28, 18, 17, 17, 17, 18, 28, 0, 0],     // D
    [31, 16, 16, 30, 16, 16, 31, 0, 0],     // E
    [31, 16, 16, 30, 16, 16, 16, 0, 0],     // F
    [14, 17, 16, 23, 17, 17, 15, 0, 0],     // G
    [17, 17, 17, 31, 17, 17, 17, 0, 0],     // H
    [14, 4, 4, 4, 4, 4, 14, 0, 0],          // I
    [7, 2, 2, 2, 2, 18, 12, 0, 0],          // J
    [17, 18, 20, 24, 20, 18, 17, 0, 0],     // K
    [16, 16, 16, 16, 16, 16, 31, 0, 0],     // L
    [17, 27, 21, 21, 17, 17, 17, 0, 0],     // M
    [17, 17, 25, 21, 19, 17, 17, 0, 0],     // N
    [14, 17, 17, 17, 17, 17, 14, 0, 0],     // O
    [30, 17, 17, 30, 16, 16, 16, 0, 0],     // P
    [14, 17, 17, 17, 21, 18, 13, 0, 0],     // Q
    [30, 17, 17, 30, 20, 18, 17, 0, 0],     // R
    [15, 16, 16, 14, 1, 1, 30, 0, 0],       // S
    [31, 4, 4, 4, 4, 4, 4, 0, 0],           // T
    [17, 17, 17, 17, 17, 17, 14, 0, 0],     // U
    [17, 17, 17, 17, 17, 10, 4, 0, 0],      // V
    [17, 17, 17, 21, 21, 21, 10, 0, 0],     // W
    [17, 17, 10, 4, 10, 17, 17, 0, 0],      // X
    [17, 17, 17, 10, 4, 4, 4, 0, 0],        // Y
    [31, 1, 2, 4, 8, 16, 31, 0, 0],         // Z
    [14, 8, 8, 8, 8, 8, 14, 0, 0],          // [
    [0, 16, 8, 4, 2, 1, 0, 0, 0],           // backslash
    [14, 2, 2, 2, 2, 2, 14, 0, 0],          // ]
    [4, 10, 17, 0, 0, 0, 0, 0, 0],          // ^
    [0, 0, 0, 0, 0, 0, 31, 0, 0],           // _
    [8, 4, 2, 0, 0, 0, 0, 0, 0],            // `
    [0, 0, 14, 1, 15, 17, 15, 0, 0],        // a
    [16, 16, 22, 25, 17, 17, 30, 0, 0],     // b
    [0, 0, 14, 16, 16, 17, 14, 0, 0],       // c
    [1, 1, 13, 19, 17, 17, 15, 0, 0],       // d
    [0, 0, 14, 17, 31, 16, 14, 0, 0],       // e
    [6, 9, 8, 28, 8, 8, 8, 0, 0],           // f
    [0, 0, 15, 17, 17, 17, 15, 1, 14],      // g
    [16, 16, 22, 25, 17, 17, 17, 0, 0],     // h
    [4, 0, 12, 4, 4, 4, 14, 0, 0],          // i
    [2, 0, 6, 2, 2, 2, 2, 18, 12],          // j
    [16, 16, 18, 20, 24, 20, 18, 0, 0],     // k
    [12, 4, 4, 4, 4, 4, 14, 0, 0],          // l
    [0, 0, 26, 21, 21, 21, 21, 0, 0],       // m
    [0, 0, 22, 25, 17, 17, 17, 0, 0],       // n
    [0, 0, 14, 17, 17, 17, 14, 0, 0],       // o
    [0, 0, 30, 17, 17, 17, 30, 16, 16],     // p
    [0, 0, 15, 17, 17, 17, 15, 1, 1],       // q
    [0, 0, 22, 25, 16, 16, 16, 0, 0],       // r
    [0, 0, 15, 16, 14, 1, 30, 0, 0],        // s
    [8, 8, 28, 8, 8, 9, 6, 0, 0],           // t
    [0, 0, 17, 17, 17, 19, 13, 0, 0],       // u
    [0, 0, 17, 17, 17, 10, 4, 0, 0],        // v
    [0, 0, 17, 17, 21, 21, 10, 0, 0],       // w
    [0, 0, 17, 10, 4, 10, 17, 0, 0],        // x
    [0, 0, 17, 17, 17, 17, 15, 1, 14],      // y
    [0, 0, 31, 2, 4, 8, 31, 0, 0],          // z
    [2, 4, 4, 8, 4, 4, 2, 0, 0],            // {
    [4, 4, 4, 4, 4, 4, 4, 0, 0],            // |
    [8, 4, 4, 2, 4, 4, 8, 0, 0],            // }
    [0, 0, 8, 21, 2, 0, 0, 0, 0],           // ~
];

fn glyph(c: char) -> &'static Glyph {
    u32::from(c)
        .checked_sub(32)
        .and_then(|i| GLYPHS.get(i as usize))
        .unwrap_or(&BOX)
}

/// The pixels of one line of text: rows of `ADVANCE` pixels per character
/// without the gap after the last one, 7 rows high, or 9 when a descender is
/// used. `None` for an empty line.
pub(crate) fn line(text: &str) -> Option<crate::BitMatrix> {
    let glyphs: Vec<_> = text.chars().map(glyph).collect();
    let width = (glyphs.len() * ADVANCE).checked_sub(ADVANCE - WIDTH)?;
    let descends = glyphs.iter().any(|g| g[ASCENT..].iter().any(|&r| r != 0));
    let height = if descends { HEIGHT } else { ASCENT };
    let mut out = crate::BitMatrix::new(width, height);
    for (i, g) in glyphs.iter().enumerate() {
        for (y, row) in g.iter().take(height).enumerate() {
            for x in 0..WIDTH {
                if row & (16 >> x) != 0 {
                    out.set(i * ADVANCE + x, y, true);
                }
            }
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glyphs_are_distinct_and_fit_five_pixels() {
        for (i, a) in GLYPHS.iter().enumerate() {
            assert!(a.iter().all(|&r| r < 32));
            assert!(
                GLYPHS[i + 1..].iter().all(|b| a != b),
                "glyph {i} appears twice"
            );
        }
    }

    #[test]
    fn lines_are_laid_out_on_the_advance() {
        assert!(line("").is_none());
        let m = line("1a").expect("two glyphs");
        assert_eq!((m.width, m.height), (11, 7));
        assert_eq!(line("g").expect("one glyph").height, 9);
        assert_eq!(line("ü"), line("\u{1}"));
    }
}
