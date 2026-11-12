//! `MaxiCode` (ISO/IEC 16023) encoder, modes 2-6.
//!
//! The module placement table and the character-set tables are the standard's
//! constants, as published in Zint's `backend/maxicode.h` (BSD-3-Clause,
//! Copyright (C) 2008-2024 Robin Stuart); the reader carries the same copy.

use crate::gf::Gf;
use crate::symbol::{BitMatrix, SymbolKind};
use crate::{Encoded, Error, Options, Result};

/// Orientation markers: modules outside the codeword grid that are always dark.
const MARKERS: [(usize, usize); 13] = [
    (0, 28),
    (0, 29),
    (9, 10),
    (9, 11),
    (10, 11),
    (15, 7),
    (16, 8),
    (16, 20),
    (17, 20),
    (22, 10),
    (23, 10),
    (22, 17),
    (23, 17),
];

/// Code sets A-E: code to byte, `-1` for the control codes.
const CHARS: [[i16; 64]; 5] = [
    [
        13, 65, 66, 67, 68, 69, 70, 71, 72, 73, 74, 75, 76, 77, 78, 79, 80, 81, 82, 83, 84, 85, 86,
        87, 88, 89, 90, -1, 28, 29, 30, -1, 32, -1, 34, 35, 36, 37, 38, 39, 40, 41, 42, 43, 44, 45,
        46, 47, 48, 49, 50, 51, 52, 53, 54, 55, 56, 57, 58, -1, -1, -1, -1, -1,
    ],
    [
        96, 97, 98, 99, 100, 101, 102, 103, 104, 105, 106, 107, 108, 109, 110, 111, 112, 113, 114,
        115, 116, 117, 118, 119, 120, 121, 122, -1, 28, 29, 30, -1, 123, -1, 125, 126, 127, 59, 60,
        61, 62, 63, 91, 92, 93, 94, 95, 32, 44, 46, 47, 58, 64, 33, 124, -1, -1, -1, -1, -1, -1,
        -1, -1, -1,
    ],
    [
        0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24,
        25, 26, -1, -1, -1, 27, -1, 28, 29, 30, 31, 159, 160, 162, 163, 164, 165, 166, 167, 169,
        173, 174, 182, 149, 150, 151, 152, 153, 154, 155, 156, 157, 158, -1, 32, -1, -1, -1, -1,
    ],
    [
        192, 193, 194, 195, 196, 197, 198, 199, 200, 201, 202, 203, 204, 205, 206, 207, 208, 209,
        210, 211, 212, 213, 214, 215, 216, 217, 218, -1, 28, 29, 30, -1, 219, 220, 221, 222, 223,
        170, 172, 177, 178, 179, 181, 185, 186, 188, 189, 190, 128, 129, 130, 131, 132, 133, 134,
        135, 136, 137, -1, 32, -1, -1, -1, -1,
    ],
    [
        224, 225, 226, 227, 228, 229, 230, 231, 232, 233, 234, 235, 236, 237, 238, 239, 240, 241,
        242, 243, 244, 245, 246, 247, 248, 249, 250, -1, 28, 29, 30, -1, 251, 252, 253, 254, 255,
        161, 168, 171, 175, 176, 180, 183, 184, 187, 191, 138, 139, 140, 141, 142, 143, 144, 145,
        146, 147, 148, -1, 32, -1, -1, -1, -1,
    ],
];
const GRID: [u16; 990] = [
    122, 121, 128, 127, 134, 133, 140, 139, 146, 145, 152, 151, 158, 157, 164, 163, 170, 169, 176,
    175, 182, 181, 188, 187, 194, 193, 200, 199, 0, 0, 124, 123, 130, 129, 136, 135, 142, 141, 148,
    147, 154, 153, 160, 159, 166, 165, 172, 171, 178, 177, 184, 183, 190, 189, 196, 195, 202, 201,
    817, 0, 126, 125, 132, 131, 138, 137, 144, 143, 150, 149, 156, 155, 162, 161, 168, 167, 174,
    173, 180, 179, 186, 185, 192, 191, 198, 197, 204, 203, 819, 818, 284, 283, 278, 277, 272, 271,
    266, 265, 260, 259, 254, 253, 248, 247, 242, 241, 236, 235, 230, 229, 224, 223, 218, 217, 212,
    211, 206, 205, 820, 0, 286, 285, 280, 279, 274, 273, 268, 267, 262, 261, 256, 255, 250, 249,
    244, 243, 238, 237, 232, 231, 226, 225, 220, 219, 214, 213, 208, 207, 822, 821, 288, 287, 282,
    281, 276, 275, 270, 269, 264, 263, 258, 257, 252, 251, 246, 245, 240, 239, 234, 233, 228, 227,
    222, 221, 216, 215, 210, 209, 823, 0, 290, 289, 296, 295, 302, 301, 308, 307, 314, 313, 320,
    319, 326, 325, 332, 331, 338, 337, 344, 343, 350, 349, 356, 355, 362, 361, 368, 367, 825, 824,
    292, 291, 298, 297, 304, 303, 310, 309, 316, 315, 322, 321, 328, 327, 334, 333, 340, 339, 346,
    345, 352, 351, 358, 357, 364, 363, 370, 369, 826, 0, 294, 293, 300, 299, 306, 305, 312, 311,
    318, 317, 324, 323, 330, 329, 336, 335, 342, 341, 348, 347, 354, 353, 360, 359, 366, 365, 372,
    371, 828, 827, 410, 409, 404, 403, 398, 397, 392, 391, 80, 79, 0, 0, 14, 13, 38, 37, 3, 0, 45,
    44, 110, 109, 386, 385, 380, 379, 374, 373, 829, 0, 412, 411, 406, 405, 400, 399, 394, 393, 82,
    81, 41, 0, 16, 15, 40, 39, 4, 0, 0, 46, 112, 111, 388, 387, 382, 381, 376, 375, 831, 830, 414,
    413, 408, 407, 402, 401, 396, 395, 84, 83, 42, 0, 0, 0, 0, 0, 6, 5, 48, 47, 114, 113, 390, 389,
    384, 383, 378, 377, 832, 0, 416, 415, 422, 421, 428, 427, 104, 103, 56, 55, 17, 0, 0, 0, 0, 0,
    0, 0, 21, 20, 86, 85, 434, 433, 440, 439, 446, 445, 834, 833, 418, 417, 424, 423, 430, 429,
    106, 105, 58, 57, 0, 0, 0, 0, 0, 0, 0, 0, 23, 22, 88, 87, 436, 435, 442, 441, 448, 447, 835, 0,
    420, 419, 426, 425, 432, 431, 108, 107, 60, 59, 0, 0, 0, 0, 0, 0, 0, 0, 0, 24, 90, 89, 438,
    437, 444, 443, 450, 449, 837, 836, 482, 481, 476, 475, 470, 469, 49, 0, 31, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 1, 54, 53, 464, 463, 458, 457, 452, 451, 838, 0, 484, 483, 478, 477, 472, 471, 50,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 466, 465, 460, 459, 454, 453, 840, 839, 486, 485,
    480, 479, 474, 473, 52, 51, 32, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 2, 0, 43, 468, 467, 462, 461,
    456, 455, 841, 0, 488, 487, 494, 493, 500, 499, 98, 97, 62, 61, 0, 0, 0, 0, 0, 0, 0, 0, 0, 27,
    92, 91, 506, 505, 512, 511, 518, 517, 843, 842, 490, 489, 496, 495, 502, 501, 100, 99, 64, 63,
    0, 0, 0, 0, 0, 0, 0, 0, 29, 28, 94, 93, 508, 507, 514, 513, 520, 519, 844, 0, 492, 491, 498,
    497, 504, 503, 102, 101, 66, 65, 18, 0, 0, 0, 0, 0, 0, 0, 19, 30, 96, 95, 510, 509, 516, 515,
    522, 521, 846, 845, 560, 559, 554, 553, 548, 547, 542, 541, 74, 73, 33, 0, 0, 0, 0, 0, 0, 11,
    68, 67, 116, 115, 536, 535, 530, 529, 524, 523, 847, 0, 562, 561, 556, 555, 550, 549, 544, 543,
    76, 75, 0, 0, 8, 7, 36, 35, 12, 0, 70, 69, 118, 117, 538, 537, 532, 531, 526, 525, 849, 848,
    564, 563, 558, 557, 552, 551, 546, 545, 78, 77, 0, 34, 10, 9, 26, 25, 0, 0, 72, 71, 120, 119,
    540, 539, 534, 533, 528, 527, 850, 0, 566, 565, 572, 571, 578, 577, 584, 583, 590, 589, 596,
    595, 602, 601, 608, 607, 614, 613, 620, 619, 626, 625, 632, 631, 638, 637, 644, 643, 852, 851,
    568, 567, 574, 573, 580, 579, 586, 585, 592, 591, 598, 597, 604, 603, 610, 609, 616, 615, 622,
    621, 628, 627, 634, 633, 640, 639, 646, 645, 853, 0, 570, 569, 576, 575, 582, 581, 588, 587,
    594, 593, 600, 599, 606, 605, 612, 611, 618, 617, 624, 623, 630, 629, 636, 635, 642, 641, 648,
    647, 855, 854, 728, 727, 722, 721, 716, 715, 710, 709, 704, 703, 698, 697, 692, 691, 686, 685,
    680, 679, 674, 673, 668, 667, 662, 661, 656, 655, 650, 649, 856, 0, 730, 729, 724, 723, 718,
    717, 712, 711, 706, 705, 700, 699, 694, 693, 688, 687, 682, 681, 676, 675, 670, 669, 664, 663,
    658, 657, 652, 651, 858, 857, 732, 731, 726, 725, 720, 719, 714, 713, 708, 707, 702, 701, 696,
    695, 690, 689, 684, 683, 678, 677, 672, 671, 666, 665, 660, 659, 654, 653, 859, 0, 734, 733,
    740, 739, 746, 745, 752, 751, 758, 757, 764, 763, 770, 769, 776, 775, 782, 781, 788, 787, 794,
    793, 800, 799, 806, 805, 812, 811, 861, 860, 736, 735, 742, 741, 748, 747, 754, 753, 760, 759,
    766, 765, 772, 771, 778, 777, 784, 783, 790, 789, 796, 795, 802, 801, 808, 807, 814, 813, 862,
    0, 738, 737, 744, 743, 750, 749, 756, 755, 762, 761, 768, 767, 774, 773, 780, 779, 786, 785,
    792, 791, 798, 797, 804, 803, 810, 809, 816, 815, 864, 863,
];

/// Codeword capacity of the secondary message per mode (data words, without the
/// primary message in modes 2/3).
const fn data_capacity(mode: u8) -> usize {
    match mode {
        2 | 3 => 84,
        5 => 68 + 9,
        _ => 84 + 9,
    }
}

const PAD: u8 = 33;
const NS: u8 = 31;
const ECI: u8 = 27;

/// Shortest-path state: arrival of a transition at (position, set).
#[derive(Clone)]
struct Node {
    cost: usize,
    prev_pos: usize,
    prev_set: usize,
    codes: Vec<u8>,
}

fn code_table() -> [[u8; 256]; 5] {
    let mut t = [[0xff; 256]; 5];
    for (set, row) in CHARS.iter().enumerate() {
        for (code, &v) in row.iter().enumerate() {
            if let Ok(b) = u8::try_from(v) {
                let slot = &mut t[set][usize::from(b)];
                if *slot == 0xff {
                    *slot = u8::try_from(code).unwrap_or(0xff);
                }
            }
        }
    }
    t
}

/// Codes that latch from set `from` to set `to` (both 0-4, different).
fn latch(from: usize, to: usize) -> Vec<u8> {
    match to {
        0 if from == 1 => vec![63],
        0 => vec![58],
        1 => vec![63],
        2 => vec![62, 62],
        3 => vec![60, 60],
        _ => vec![61, 61],
    }
}

/// Code that shifts to set `to` for one character, if one exists.
fn shift(from: usize, to: usize) -> Option<u8> {
    match to {
        0 | 1 if from <= 1 => Some(59),
        2 => Some(62),
        3 => Some(60),
        4 => Some(61),
        _ => None,
    }
}

fn relax(slot: &mut Option<Node>, node: Node) {
    if slot.as_ref().is_none_or(|n| node.cost < n.cost) {
        *slot = Some(node);
    }
}

/// Minimal codeword sequence for `data` (starting in set A).
// The loops index several parallel per-set tables with the set number.
#[allow(clippy::needless_range_loop)]
fn compress(data: &[u8]) -> (Vec<u8>, usize) {
    let table = code_table();
    let n = data.len();
    // Arrival nodes, and the cheapest way to be in a set after optional latching.
    let mut arrive: Vec<[Option<Node>; 5]> = vec![Default::default(); n + 1];
    let mut ready: Vec<[Option<(usize, usize)>; 5]> = vec![[None; 5]; n + 1];
    arrive[0][0] = Some(Node {
        cost: 0,
        prev_pos: usize::MAX,
        prev_set: 0,
        codes: Vec::new(),
    });
    for i in 0..=n {
        for t in 0..5 {
            for s in 0..5 {
                let Some(node) = &arrive[i][s] else { continue };
                let cost = node.cost + if s == t { 0 } else { latch(s, t).len() };
                if ready[i][t].is_none_or(|(c, _)| cost < c) {
                    ready[i][t] = Some((cost, s));
                }
            }
        }
        if i == n {
            break;
        }
        for s in 0..5 {
            let Some((c, _)) = ready[i][s] else { continue };
            let mut go = |len: usize, set: usize, codes: Vec<u8>| {
                let node = Node {
                    cost: c + codes.len(),
                    prev_pos: i,
                    prev_set: s,
                    codes,
                };
                relax(&mut arrive[i + len][set], node);
            };
            let code = table[s][usize::from(data[i])];
            if code != 0xff {
                go(1, s, vec![code]);
            }
            for t in (0..5).filter(|&t| t != s) {
                if let (Some(sh), code) = (shift(s, t), table[t][usize::from(data[i])])
                    && code != 0xff
                {
                    go(1, s, vec![sh, code]);
                }
            }
            if s == 1 {
                for (len, sh) in [(2usize, 56u8), (3, 57)] {
                    if i + len <= n {
                        let codes: Option<Vec<u8>> = data[i..i + len]
                            .iter()
                            .map(|&b| Some(table[0][usize::from(b)]).filter(|&c| c != 0xff))
                            .collect();
                        if let Some(mut codes) = codes {
                            codes.insert(0, sh);
                            go(len, s, codes);
                        }
                    }
                }
            }
            if i + 9 <= n && data[i..i + 9].iter().all(u8::is_ascii_digit) {
                let mut value = 0u32;
                for &d in &data[i..i + 9] {
                    value = value * 10 + u32::from(d - b'0');
                }
                let mut codes = vec![NS];
                codes.extend((0..5).rev().map(|k| ((value >> (6 * k)) & 63) as u8));
                go(9, s, codes);
            }
        }
    }
    // Cheapest final set; on ties prefer A or B (no padding latch needed).
    let mut end = 0;
    for s in 1..5 {
        if ready[n][s].map(|r| r.0) < ready[n][end].map(|r| r.0) {
            end = s;
        }
    }
    let (mut i, mut s) = (n, end);
    let mut segments: Vec<Vec<u8>> = Vec::new();
    while let Some((_, from)) = ready[i][s] {
        let mut seg = Vec::new();
        if from != s {
            seg.extend(latch(from, s));
        }
        let Some(node) = &arrive[i][from] else { break };
        segments.push(seg);
        if node.prev_pos == usize::MAX {
            break;
        }
        segments.push(node.codes.clone());
        (i, s) = (node.prev_pos, node.prev_set);
    }
    (segments.into_iter().rev().flatten().collect(), end)
}

/// Fill the unused codewords: pad characters, after a latch to set A when the
/// message ends in set C, D or E (where code 33 is a character).
fn pad(message: &mut Vec<u8>, capacity: usize, end: usize) {
    if message.len() < capacity && end >= 2 {
        message.push(58);
    }
    message.resize(capacity, PAD);
}

// The shifted values are masked to six bits first.
#[allow(clippy::cast_possible_truncation, clippy::decimal_bitwise_operands)]
fn eci_codes(eci: u32) -> Result<Vec<u8>> {
    let w = |v: u32, bits: u32| ((v >> bits) & 63) as u8;
    Ok(match eci {
        0..=31 => vec![ECI, eci as u8],
        32..=1023 => vec![ECI, 32 | w(eci, 6), w(eci, 0)],
        1024..=32767 => vec![ECI, 48 | w(eci, 12), w(eci, 6), w(eci, 0)],
        32768..=999_999 => vec![ECI, 56 | w(eci, 18), w(eci, 12), w(eci, 6), w(eci, 0)],
        _ => return Err(Error::InvalidOption("ECI must be 0-999999".into())),
    })
}

/// Primary message words 0-9 for modes 2 and 3 (word 0 holds the mode in its
/// low four bits).
// Every word is masked to six bits and the postcode length is at most nine.
#[allow(clippy::cast_possible_truncation)]
fn primary_words(mode: u8, primary: &str) -> Result<[u8; 10]> {
    let bad = || Error::InvalidOption("MaxiCode primary is `postcode country class`".into());
    let fields: Vec<&str> = primary
        .split([' ', ','])
        .filter(|f| !f.is_empty())
        .collect();
    let [postcode, country, class] = fields[..] else {
        return Err(bad());
    };
    let number = |s: &str| -> Result<u32> {
        if s.len() == 3 && s.bytes().all(|b| b.is_ascii_digit()) {
            s.parse().map_err(|_| bad())
        } else {
            Err(bad())
        }
    };
    let (country, class) = (number(country)?, number(class)?);
    let mut w = [0u32; 10];
    w[0] = u32::from(mode);
    if mode == 2 {
        let digits = postcode.bytes().all(|b| b.is_ascii_digit());
        if !digits || postcode.len() > 9 {
            return Err(Error::InvalidData("mode 2 postcode is 1-9 digits".into()));
        }
        let value: u32 = postcode.parse().map_err(|_| bad())?;
        let len = postcode.len() as u32;
        w[0] |= (value & 3) << 4;
        w[1] = (value >> 2) & 63;
        w[2] = (value >> 8) & 63;
        w[3] = (value >> 14) & 63;
        w[4] = (value >> 20) & 63;
        w[5] = ((value >> 26) & 15) | ((len & 3) << 4);
        w[6] = (len >> 2) & 15;
    } else {
        let table = code_table();
        if postcode.len() > 6 {
            return Err(Error::InvalidData(
                "mode 3 postcode has at most 6 characters".into(),
            ));
        }
        // The characters are stored last to first, space padded at the front.
        let mut sym = [32u32; 6];
        for (s, b) in sym.iter_mut().rev().zip(postcode.bytes()) {
            let code = table[0][usize::from(b)];
            if code == 0xff
                || b < 32
                || !(b.is_ascii_uppercase() || b.is_ascii_digit() || b == b' ')
            {
                return Err(Error::InvalidData(
                    "mode 3 postcode accepts A-Z, 0-9 and space".into(),
                ));
            }
            *s = u32::from(code);
        }
        for (i, &s) in sym.iter().enumerate() {
            w[i] |= (s & 3) << 4;
            w[i + 1] |= (s >> 2) & 15;
        }
    }
    w[6] |= (country & 3) << 4;
    w[7] = (country >> 2) & 63;
    w[8] = ((country >> 8) & 3) | ((class & 15) << 2);
    w[9] = (class >> 4) & 63;
    Ok(w.map(|v| v as u8))
}

pub(crate) fn encode(data: &[u8], o: &Options) -> Result<Encoded> {
    let mode = match (o.mode, &o.primary) {
        (Some(m @ (2 | 3)), Some(_)) | (Some(m @ 4..=6), _) => m,
        (Some(2 | 3), None) => {
            return Err(Error::InvalidOption(
                "MaxiCode modes 2 and 3 need a primary message".into(),
            ));
        }
        (Some(_), _) => return Err(Error::InvalidOption("MaxiCode mode is 2-6".into())),
        (None, Some(p)) => {
            let postcode = p.split([' ', ',']).find(|f| !f.is_empty()).unwrap_or("");
            if !postcode.is_empty()
                && postcode.len() <= 9
                && postcode.bytes().all(|b| b.is_ascii_digit())
            {
                2
            } else {
                3
            }
        }
        (None, None) => 4,
    };
    let mode = if o.reader_init && matches!(mode, 4 | 6) {
        6
    } else {
        mode
    };
    if o.reader_init && !matches!(mode, 4 | 6) {
        return Err(Error::InvalidOption(
            "reader initialization needs MaxiCode mode 4 or 6".into(),
        ));
    }
    if data.len() > 2000 {
        return Err(Error::DataTooLong);
    }

    let mut message: Vec<u8> = Vec::new();
    if let Some(crate::StructuredAppend {
        index,
        count: total,
        ..
    }) = o.structured_append
    {
        if !(2..=8).contains(&total) || index == 0 || index > total {
            return Err(Error::InvalidOption(
                "MaxiCode structured append is index 1-8 of 2-8".into(),
            ));
        }
        message.extend([PAD, ((index - 1) << 3) | (total - 1)]);
    }
    if let Some(eci) = o.eci {
        message.extend(eci_codes(eci)?);
    }
    let (codes, end) = compress(data);
    message.extend(codes);
    let capacity = data_capacity(mode);
    if message.len() > capacity {
        return Err(Error::DataTooLong);
    }
    pad(&mut message, capacity, end);

    let mut words = [0u8; 144];
    if mode <= 3 {
        let primary = o.primary.as_deref().unwrap_or("");
        words[..10].copy_from_slice(&primary_words(mode, primary)?);
        words[20..20 + message.len()].copy_from_slice(&message);
    } else {
        words[0] = mode;
        words[1..10].copy_from_slice(&message[..9]);
        words[20..20 + message.len() - 9].copy_from_slice(&message[9..]);
    }
    let field = Gf::new(6, 0x43);
    let check = field.encode_u8(&words[..10], 10, 1);
    words[10..20].copy_from_slice(&check);
    let ecc = if mode == 5 { 28 } else { 20 };
    for offset in 0..2 {
        let block: Vec<u8> = (20 + offset..124 + 20 - 2 * ecc)
            .step_by(2)
            .map(|i| words[i])
            .collect();
        let check = field.encode_u8(&block, ecc, 1);
        for (j, &c) in check.iter().enumerate() {
            words[144 - 2 * ecc + offset + 2 * j] = c;
        }
    }

    let mut m = BitMatrix::new(30, 33);
    for (i, &pos) in GRID.iter().enumerate() {
        if pos != 0 {
            let bit = usize::from(pos) - 1;
            m.modules[i] = (words[bit / 6] >> (5 - bit % 6)) & 1 == 1;
        }
    }
    for (row, col) in MARKERS {
        m.set(col, row, true);
    }
    Ok((
        SymbolKind::Hexagonal(m),
        String::from_utf8_lossy(data).into_owned(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_byte_is_encodable() {
        let data: Vec<u8> = (0..=255).collect();
        assert_ne!(compress(&data).0.len(), 0);
    }

    #[test]
    fn numeric_compaction() {
        // Nine digits take six codewords instead of nine.
        assert_eq!(compress(b"123456789").0.len(), 6);
        assert_eq!(compress(b"123456789").0[0], NS);
    }

    #[test]
    fn eci_forms() {
        assert_eq!(eci_codes(26).unwrap(), [ECI, 26]);
        assert_eq!(eci_codes(1023).unwrap(), [ECI, 0x20 | 15, 63]);
        assert_eq!(eci_codes(32767).unwrap(), [ECI, 0x30 | 7, 63, 63]);
        assert_eq!(eci_codes(999_999).unwrap().len(), 5);
        assert!(eci_codes(1_000_000).is_err());
    }

    #[test]
    fn primary_mode_nibble() {
        assert_eq!(primary_words(2, "123456789 840 001").unwrap()[0] & 15, 2);
        assert_eq!(primary_words(3, "B10500 016 001").unwrap()[0] & 15, 3);
        assert!(primary_words(3, "B1050056 016 001").is_err());
    }
}
