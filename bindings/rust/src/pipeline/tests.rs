use super::*;

#[test]
fn retail_gray_packing_preserves_padding_and_storage_reuse() {
    let mut storage = vec![7; 2];
    for (width, height) in [(12, 8), (3, 4), (12, 8)] {
        for padding in [0, 3, 7] {
            let stride = width + padding;
            let mut data = vec![37; stride * height];
            let mut expected = Vec::new();
            for y in 0..height {
                for x in 0..width {
                    let value = u8::try_from((x * 37 + y * 89) % 256).unwrap();
                    data[y * stride + x] = value;
                    expected.extend_from_slice(&[value, value, value, 255]);
                }
            }
            data.truncate((height - 1) * stride + width);
            retail_pixels(
                Image {
                    data: &data,
                    width,
                    height,
                    channels: 1,
                    stride,
                },
                &mut storage,
            );
            assert_eq!(storage, expected);
        }
    }
}
