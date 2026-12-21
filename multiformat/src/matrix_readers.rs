//! Shared matrix-reader invocation. Callers own ordering, concurrency and finalization.
use crate::formats::{
    AZTEC, DATA_MATRIX, DOT_CODE, GS1_COMPOSITE, HAN_XIN, MAXI_CODE, MICRO_PDF417, MICRO_QR_CODE,
    PDF417, QR_CODE, RMQR_CODE,
};
use crate::{
    Detection, aztec_detect, binarization, dm_detect, dotcode_detect, han_xin_detect,
    maxicode_detect, pdf417, postal, qr_detect, regions,
};

/// What a stacked reader reports: its own format, the GS1 Composite
/// components it carries, or both.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stacked {
    pub plain: bool,
    pub composite: bool,
}

impl Stacked {
    const BOTH: Self = Self {
        plain: true,
        composite: true,
    };

    /// Whether a read of this reader is one that was asked for.
    fn keeps(self, read: &Detection) -> bool {
        if read.format == "GS1Composite" {
            self.composite
        } else {
            self.plain
        }
    }
}

/// One matrix reader. The QR reader reads QR Code, Micro QR or both; the
/// stacked readers read their format, GS1 Composite components or both.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reader {
    QrCode(qr_detect::Symbols),
    DataMatrix,
    Aztec,
    MaxiCode,
    Pdf417(Stacked),
    MicroPdf417(Stacked),
    RmQrCode,
    /// The postal formats of the mask, read by the shared four-state bar reader.
    Postal(u64),
    HanXin,
    DotCode,
}

impl Reader {
    /// This reader restricted to the formats of `mask`, or `None` when it reads none
    /// of them.
    #[must_use]
    pub const fn select(self, mask: u64) -> Option<Self> {
        let bit = match self {
            Self::QrCode(_) => {
                let symbols = qr_detect::Symbols {
                    qr: mask & QR_CODE != 0,
                    micro: mask & MICRO_QR_CODE != 0,
                };
                return if symbols.qr || symbols.micro {
                    Some(Self::QrCode(symbols))
                } else {
                    None
                };
            }
            Self::DataMatrix => DATA_MATRIX,
            Self::Aztec => AZTEC,
            Self::MaxiCode => MAXI_CODE,
            Self::Pdf417(_) | Self::MicroPdf417(_) => {
                let stacked = Stacked {
                    plain: mask
                        & if matches!(self, Self::Pdf417(_)) {
                            PDF417
                        } else {
                            MICRO_PDF417
                        }
                        != 0,
                    composite: mask & GS1_COMPOSITE != 0,
                };
                return match (stacked.plain || stacked.composite, self) {
                    (false, _) => None,
                    (true, Self::Pdf417(_)) => Some(Self::Pdf417(stacked)),
                    (true, _) => Some(Self::MicroPdf417(stacked)),
                };
            }
            Self::RmQrCode => RMQR_CODE,
            Self::HanXin => HAN_XIN,
            Self::DotCode => DOT_CODE,
            Self::Postal(_) => {
                let formats = mask & postal::MASK;
                return if formats == 0 {
                    None
                } else {
                    Some(Self::Postal(formats))
                };
            }
        };
        if mask & bit == 0 { None } else { Some(self) }
    }

    /// The reader's format name.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::QrCode(_) => "QRCode",
            Self::DataMatrix => "DataMatrix",
            Self::Aztec => "Aztec",
            Self::MaxiCode => "MaxiCode",
            Self::Pdf417(_) => "PDF417",
            Self::MicroPdf417(_) => "MicroPDF417",
            Self::RmQrCode => "RMQRCode",
            Self::Postal(_) => "Postal",
            Self::HanXin => "HanXin",
            Self::DotCode => "DotCode",
        }
    }
}

/// Fixed reader order, also used when merging concurrent reader results. Restrict
/// each entry to the selected formats with [`Reader::select`].
pub const ORDER: [Reader; 10] = [
    Reader::QrCode(qr_detect::Symbols {
        qr: true,
        micro: true,
    }),
    Reader::DataMatrix,
    Reader::Aztec,
    Reader::MaxiCode,
    Reader::Pdf417(Stacked::BOTH),
    Reader::MicroPdf417(Stacked::BOTH),
    Reader::RmQrCode,
    Reader::Postal(postal::MASK),
    Reader::HanXin,
    Reader::DotCode,
];

/// Run exactly one reader using the caller's region accumulator and threshold cache.
pub fn read(
    reader: Reader,
    image: &[u8],
    [width, height]: [usize; 2],
    effort: usize,
    mode: crate::DetectorMode,
    regions: &mut regions::Regions,
    binary_images: &mut binarization::Images<'_>,
) -> (Vec<Detection>, bool) {
    match reader {
        Reader::QrCode(symbols) => qr_detect::detect_group(
            image,
            width,
            height,
            regions,
            binary_images,
            qr_detect::Policy::for_mode(mode.scanner()),
            effort,
            symbols,
        ),
        Reader::DataMatrix => {
            dm_detect::detect(width, height, regions, binary_images, effort > 1, mode)
        }
        // Aztec's enlarged retry follows the compiled mode, not group effort.
        Reader::Aztec => aztec_detect::detect(
            width,
            height,
            regions,
            image,
            binary_images,
            aztec_detect::Policy::for_mode(mode.scanner()),
            mode.scanner(),
        ),
        Reader::MaxiCode => {
            maxicode_detect::detect(width, height, regions, binary_images, mode.scanner())
        }
        Reader::Pdf417(stacked) => {
            let (mut reads, limited) =
                pdf417::detect(image, width, height, regions, mode.scanner());
            reads.retain(|read| stacked.keeps(read));
            (reads, limited)
        }
        Reader::MicroPdf417(stacked) => {
            let (mut reads, limited) = crate::micro_pdf417_detect::detect(
                image,
                [width, height],
                binary_images,
                regions,
                stacked.composite,
            );
            reads.retain(|read| stacked.keeps(read));
            (reads, limited)
        }
        Reader::RmQrCode => qr_detect::rectangular::detect([width, height], binary_images, regions),
        Reader::Postal(formats) => postal::detect(
            image,
            [width, height],
            effort,
            mode.scanner(),
            formats,
            regions,
            binary_images,
        ),
        Reader::HanXin => han_xin_detect::detect(width, height, regions, binary_images),
        Reader::DotCode => {
            dotcode_detect::detect(width, height, regions, binary_images, mode.scanner())
        }
    }
}
