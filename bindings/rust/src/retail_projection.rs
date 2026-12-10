//! Source-channel projections used by bounded EAN-13 and UPC-A recovery.
use super::Image;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Plane {
    Brightest,
    Darkest,
}

impl Plane {
    /// Project each source pixel onto its brightest or darkest channel. Constant-gray RGB
    /// already went through the ordinary reader. Alpha and row padding carry no contrast.
    pub(crate) fn project(self, source: Image<'_>, out: &mut Vec<u8>) -> bool {
        debug_assert!(matches!(source.channels, 3 | 4));
        out.clear();
        out.reserve(source.width * source.height);
        let mut chromatic = false;
        for row in source.data.chunks(source.stride).take(source.height) {
            for pixel in row[..source.width * source.channels].chunks_exact(source.channels) {
                let (r, g, b) = (pixel[0], pixel[1], pixel[2]);
                chromatic |= r != g || r != b;
                out.push(if self == Self::Brightest {
                    r.max(g).max(b)
                } else {
                    r.min(g).min(b)
                });
            }
        }
        chromatic
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn projections_read_rgb_and_ignore_alpha_and_padding() {
        let bytes = [90, 12, 72, 0, 9, 9, 9, 3, 10, 50, 255];
        let image = Image {
            data: &bytes,
            width: 1,
            height: 2,
            channels: 4,
            stride: 7,
        };
        let mut pixels = Vec::new();
        assert!(Plane::Brightest.project(image, &mut pixels));
        assert_eq!(pixels, [90, 50]);
        assert!(Plane::Darkest.project(image, &mut pixels));
        assert_eq!(pixels, [12, 3]);
        assert!(!Plane::Brightest.project(
            Image {
                data: &[30, 30, 30],
                width: 1,
                height: 1,
                channels: 3,
                stride: 3
            },
            &mut pixels
        ));
        assert_eq!(pixels, [30]);
    }
}
