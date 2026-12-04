//! Industrial, IATA, Matrix and Datalogic 2 of 5.
//!
//! Digits use the Interleaved 2 of 5 patterns (wide:narrow 3:1); the optional
//! mod-10 check digit (`Options::check_digits`) is appended and, like the
//! reader's, the text contains it. Any digit count of at least one is accepted.
//!
//! * Industrial: only bars carry data, every space is narrow; start is bars
//!   wide-wide-narrow, stop wide-narrow-wide.
//! * IATA: as Industrial with a narrow-narrow start and a wide-narrow stop.
//! * Matrix: each digit is bar-space-bar-space-bar followed by a narrow space;
//!   start and stop are a 4-module bar and narrow elements (5 and 4).
//! * Datalogic: Matrix digits between the IATA start and stop.

use crate::itf::{self, width};
use crate::symbol::{Linear, SymbolKind};
use crate::{Encoded, Format, Options, Result};

pub(crate) fn encode(format: Format, data: &[u8], options: &Options) -> Result<Encoded> {
    let d = itf::with_check(
        data,
        options.check_digits(0, 1, format.name())? == 1,
        format.name(),
        false,
    )?;
    let matrix = matches!(format, Format::Matrix25 | Format::Datalogic25);
    let mut w: Vec<u8> = match format {
        Format::Industrial25 => vec![3, 1, 3, 1, 1, 1],
        Format::Iata25 | Format::Datalogic25 => vec![1, 1, 1, 1],
        _ => vec![4, 1, 1, 1, 1, 1],
    };
    for &x in &d {
        for i in 0..5 {
            w.push(width(x, i));
            // Matrix interleaves bar and space widths within a digit.
            if !matrix || i == 4 {
                w.push(1);
            }
        }
    }
    w.extend(match format {
        Format::Industrial25 => &[3, 1, 1, 1, 3][..],
        Format::Iata25 | Format::Datalogic25 => &[3, 1, 1],
        _ => &[4, 1, 1, 1, 1],
    });
    let text = d.iter().map(|&x| char::from(b'0' + x)).collect();
    Ok((
        SymbolKind::Linear(Linear::new(w, Linear::DEFAULT_HEIGHT)),
        text,
    ))
}
